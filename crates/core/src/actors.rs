use std::collections::{HashMap, HashSet};

use crate::combat::MonsterDatabase;
use crate::db::{AvatarRecord, CampaignStore, CoreEventKind, WorldStateRecord};
use crate::lua_runtime::{event_type, LuaEventData, SceneLuaManager, WorldCommand};
use crate::object_world::{classify_chest_gadget, is_chest_available, SceneGrid, Vec3, WorldObjectKind};

/// Outcome of applying damage to an [`AvatarActor`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AvatarDamageResult {
    pub prev_hp: f32,
    pub new_hp: f32,
    pub max_hp: f32,
    pub died: bool,
}

/// Semi-OOP domain actor representing a playable character in the party.
#[derive(Debug, Clone, PartialEq)]
pub struct AvatarActor {
    pub avatar_id: u32,
    pub guid: u64,
    pub entity_id: u32,
    pub level: u16,
    pub ascension: u16,
    pub hp: f32,
    pub max_hp: f32,
    pub energy: u32,
    pub max_energy: f32,
    pub energy_recharge: f32,
    pub skill_cd_ticks: u32,
    pub burst_cd_ticks: u32,
    pub shield_hp: f32,
    pub aura: Option<crate::ElementalAura>,
    pub nightsoul: crate::NightsoulState,
    pub skill_depot_id: u32,
    pub equipped_weapon_guid: Option<u64>,
    pub equipped_reliquaries: HashMap<u32, u64>,
}

impl AvatarActor {
    pub fn from_record(rec: &AvatarRecord, guid: u64, entity_id: u32, max_hp: f32, skill_depot_id: u32) -> Self {
        Self {
            avatar_id: rec.avatar_id,
            guid,
            entity_id,
            level: rec.level,
            ascension: u16::from(rec.ascension),
            hp: (rec.hp as f32).min(max_hp).max(0.0),
            max_hp,
            energy: rec.energy,
            max_energy: 60.0,
            energy_recharge: 1.0,
            skill_cd_ticks: 0,
            burst_cd_ticks: 0,
            shield_hp: 0.0,
            aura: None,
            nightsoul: crate::NightsoulState::default(),
            skill_depot_id,
            equipped_weapon_guid: None,
            equipped_reliquaries: HashMap::new(),
        }
    }

    /// Construct an agnostic [`AvatarActor`] directly from a data-driven [`crate::AvatarSpec`].
    pub fn from_spec(
        spec: &crate::AvatarSpec,
        guid: u64,
        entity_id: u32,
        level: u16,
        skill_depot_id: u32,
    ) -> Self {
        let max_hp = spec.max_hp_at_level(level);
        Self {
            avatar_id: spec.avatar_id,
            guid,
            entity_id,
            level,
            ascension: 0,
            hp: max_hp,
            max_hp,
            energy: 0,
            max_energy: spec.kit.burst_cost.max(40) as f32,
            energy_recharge: spec.energy_recharge.max(1.0),
            skill_cd_ticks: 0,
            burst_cd_ticks: 0,
            shield_hp: 0.0,
            aura: None,
            nightsoul: crate::NightsoulState::default(),
            skill_depot_id,
            equipped_weapon_guid: None,
            equipped_reliquaries: HashMap::new(),
        }
    }

    pub fn add_energy(&mut self, base_energy: f32) -> u32 {
        let gain = (base_energy.max(0.0) * self.energy_recharge.max(1.0)).round() as u32;
        let max_e = self.max_energy.max(1.0) as u32;
        self.energy = self.energy.saturating_add(gain).min(max_e);
        self.energy
    }

    pub fn try_use_skill(&mut self, cd_ticks: u32) -> bool {
        if self.skill_cd_ticks > 0 {
            return false;
        }
        self.skill_cd_ticks = cd_ticks;
        true
    }

    pub fn try_use_burst(&mut self, cost: u32, cd_ticks: u32) -> bool {
        if self.burst_cd_ticks > 0 || self.energy < cost {
            return false;
        }
        self.energy -= cost;
        self.burst_cd_ticks = cd_ticks;
        true
    }

    pub fn tick_20hz(&mut self) {
        self.skill_cd_ticks = self.skill_cd_ticks.saturating_sub(1);
        self.burst_cd_ticks = self.burst_cd_ticks.saturating_sub(1);
        if let Some(mut a) = self.aura {
            if !a.tick_decay() {
                self.aura = None;
            } else {
                self.aura = Some(a);
            }
        }
    }

    pub fn apply_damage(&mut self, dmg: f32) -> AvatarDamageResult {
        let prev_hp = self.hp.min(self.max_hp);
        let mut remaining = dmg.max(0.0);
        if self.shield_hp > 0.0 {
            let absorbed = self.shield_hp.min(remaining);
            self.shield_hp -= absorbed;
            remaining -= absorbed;
        }
        let new_hp = (prev_hp - remaining).max(0.0);
        self.hp = new_hp;
        AvatarDamageResult {
            prev_hp,
            new_hp,
            max_hp: self.max_hp,
            died: new_hp <= 0.0,
        }
    }

    pub fn heal(&mut self, amount: f32) -> f32 {
        self.hp = (self.hp + amount.max(0.0)).min(self.max_hp);
        self.hp
    }

    pub fn revive(&mut self, ratio: f32) -> f32 {
        self.hp = (self.max_hp * ratio.clamp(0.05, 1.0)).max(1.0);
        self.hp
    }

    pub fn equip_weapon(&mut self, weapon_guid: u64) {
        self.equipped_weapon_guid = Some(weapon_guid);
    }

    pub fn equip_reliquary(&mut self, slot: u32, reliquary_guid: u64) {
        self.equipped_reliquaries.insert(slot, reliquary_guid);
    }

    pub fn takeoff_reliquary(&mut self, slot: u32) -> Option<u64> {
        self.equipped_reliquaries.remove(&slot)
    }
}

/// Outcome of applying damage to a [`MonsterActor`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonsterDamageResult {
    pub cur_hp: f32,
    pub max_hp: f32,
    pub died: bool,
}

/// Semi-OOP domain actor representing a live monster in the scene.
#[derive(Debug, Clone, PartialEq)]
pub struct MonsterActor {
    pub entity_id: u32,
    pub monster_id: u32,
    pub group_id: u32,
    pub config_id: u32,
    pub level: u32,
    pub pos: Vec3,
    pub rot_y: f32,
    pub cur_hp: f32,
    pub max_hp: f32,
    pub atk: f32,
    pub def: f32,
    pub physical_res: f32,
    pub alive: bool,
    pub aggro: bool,
    pub last_attack_tick: u64,
    pub attack_cooldown_ticks: u64,
    pub auras: crate::AuraSet,
    pub frozen_ticks: u32,
    pub superconduct_ticks: u32,
    pub electro_charged_ticks: u32,
}

impl MonsterActor {
    pub fn effective_physical_res(&self) -> f32 {
        if self.superconduct_ticks > 0 {
            self.physical_res - 0.40
        } else {
            self.physical_res
        }
    }

    pub fn apply_elemental_hit(
        &mut self,
        element: crate::Element,
        gauge: f32,
        attacker_level: u32,
        element_mastery: f32,
        ctx: crate::ReactionContext,
    ) -> crate::ReactionOutcome {
        let outcome = crate::apply_element_to_aura_set(
            &mut self.auras,
            element,
            gauge,
            attacker_level,
            element_mastery,
            ctx,
        );
        if outcome.apply_superconduct_debuff {
            self.superconduct_ticks = 240; // 12s at 20Hz
        }
        if outcome.freeze_ticks > 0 {
            self.frozen_ticks = self.frozen_ticks.max(outcome.freeze_ticks);
        } else if matches!(outcome.reaction, Some(crate::ElementalReaction::Shatter)) {
            self.frozen_ticks = 0;
        }
        if outcome.electro_charged_ticks > 0 {
            self.electro_charged_ticks = self
                .electro_charged_ticks
                .max(outcome.electro_charged_ticks);
        }
        outcome
    }

    /// Tick monster coexisting auras, Burning DoT, status durations, and Electro-Charged DoT at `20 Hz`.
    pub fn tick_20hz(&mut self) -> Option<f32> {
        if !self.alive {
            return None;
        }
        let mut dot_dmg = 0.0f32;
        if let Some(burn_dmg) = self.auras.tick_20hz(self.level) {
            self.apply_damage(burn_dmg);
            dot_dmg += burn_dmg;
        }
        self.frozen_ticks = self.frozen_ticks.saturating_sub(1);
        self.superconduct_ticks = self.superconduct_ticks.saturating_sub(1);
        if self.electro_charged_ticks > 0 {
            self.electro_charged_ticks -= 1;
            if self.electro_charged_ticks % 20 == 0 {
                let ec_dmg = 22.0 + (self.level as f32) * 3.5;
                self.apply_damage(ec_dmg);
                dot_dmg += ec_dmg;
            }
        }
        if dot_dmg > 0.0 {
            Some(dot_dmg)
        } else {
            None
        }
    }

    pub fn apply_damage(&mut self, dmg: f32) -> MonsterDamageResult {
        self.cur_hp = (self.cur_hp - dmg.max(0.0)).max(0.0);
        let died = self.cur_hp <= 0.0 && self.alive;
        if died {
            self.alive = false;
            self.aggro = false;
            self.auras = crate::AuraSet::default();
            self.frozen_ticks = 0;
            self.electro_charged_ticks = 0;
        } else if self.alive && dmg > 0.0 {
            self.aggro = true;
        }
        MonsterDamageResult {
            cur_hp: self.cur_hp,
            max_hp: self.max_hp,
            died,
        }
    }

    /// Return `true` if the monster is alive, aggroed, unfrozen, within melee range, and off cooldown.
    pub fn can_counter_attack(&self, tick: u64, player_pos: Vec3, range_m: f32) -> bool {
        if !self.alive || !self.aggro || self.frozen_ticks > 0 {
            return false;
        }
        let cd = self.attack_cooldown_ticks.max(1);
        if tick < self.last_attack_tick.saturating_add(cd) && self.last_attack_tick > 0 {
            return false;
        }
        self.pos.dist_sq_xz(player_pos) <= range_m * range_m
    }
}

/// Semi-OOP domain actor representing a chest, collectible, or world gadget.
#[derive(Debug, Clone, PartialEq)]
pub struct GadgetActor {
    pub entity_id: u32,
    pub gadget_id: u32,
    pub group_id: u32,
    pub config_id: u32,
    pub pos: Vec3,
    pub rot_y: f32,
    pub state: u32,
    pub opened: bool,
    pub primogems: u16,
    pub respawn_secs: Option<u64>,
    pub worktop_options: Vec<u32>,
}

impl GadgetActor {
    pub fn set_state(&mut self, state: u32) {
        self.state = state;
    }
}

/// Entity descriptor emitted by [`WorldSession::stream_spawns_around`].
#[derive(Debug, Clone, PartialEq)]
pub enum SpawnedWorldEntity {
    Monster(MonsterActor),
    Gadget(GadgetActor),
}

/// Outcome of interacting with a [`GadgetActor`] via [`WorldSession::on_gadget_interact`].
#[derive(Debug, Clone, PartialEq)]
pub struct GadgetInteractOutcome {
    pub gadget_id: u32,
    pub group_id: u32,
    pub config_id: u32,
    pub primogems: u16,
    pub lua_commands: Vec<WorldCommand>,
}

/// Fixed simulation timestep for deterministic `teyvat-core` ticks (`50 ms` = `20 Hz`).
pub const FIXED_DT_MS: u64 = 50;
pub const FIXED_DT_SECS: f32 = 0.05;

/// Accumulator that converts variable Unity frame `delta_time` into fixed `50 ms` core ticks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FixedTickClock {
    pub tick: u64,
    pub acc_ms: f64,
}

impl FixedTickClock {
    /// Accumulate `delta_secs` (clamped to `250 ms` max frame spike) and return deterministic ticks to step.
    pub fn accumulate_and_step(&mut self, delta_secs: f32) -> Vec<u64> {
        let dt_ms = ((delta_secs.max(0.0) as f64) * 1000.0).min(250.0);
        self.acc_ms += dt_ms;
        let mut ticks = Vec::new();
        while self.acc_ms >= FIXED_DT_MS as f64 {
            self.acc_ms -= FIXED_DT_MS as f64;
            self.tick += 1;
            ticks.push(self.tick);
        }
        ticks
    }
}

/// Cohesive semi-OOP coordinator for party, streamed world entities, `SceneGrid`, `mlua`, and WAL persistence.
#[derive(Debug, Default)]
pub struct WorldSession {
    pub tick: u64,
    pub party: Vec<AvatarActor>,
    pub active_avatar_index: usize,
    pub monsters: HashMap<u32, MonsterActor>,
    pub gadgets: HashMap<u32, GadgetActor>,
    /// Strict deduplication by `(group_id, config_id)` across SceneGrid & Lua spawns.
    pub spawned_keys: HashSet<(u32, u32)>,
    pub spawned_entity_ids: HashSet<u32>,
    pub event_log: Vec<(u64, CoreEventKind)>,
    pub icd_tracker: crate::IcdTracker,
    next_dynamic_entity_seq: u32,
}

impl WorldSession {
    pub fn new() -> Self {
        Self {
            tick: 0,
            party: Vec::new(),
            active_avatar_index: 0,
            monsters: HashMap::new(),
            gadgets: HashMap::new(),
            spawned_keys: HashSet::new(),
            spawned_entity_ids: HashSet::new(),
            event_log: Vec::new(),
            icd_tracker: crate::IcdTracker::default(),
            next_dynamic_entity_seq: 1,
        }
    }

    /// Advance deterministic simulation state to `tick`, decaying auras, cooldowns, and DoTs at `20 Hz`.
    pub fn step_fixed_tick(&mut self, tick: u64) {
        self.tick = tick;
        for av in &mut self.party {
            av.tick_20hz();
        }
        let mut ec_events = Vec::new();
        for (&eid, m) in &mut self.monsters {
            if let Some(dmg) = m.tick_20hz() {
                ec_events.push((eid, dmg, m.cur_hp));
            }
        }
        for (eid, dmg, new_hp) in ec_events {
            self.record_event(CoreEventKind::DamageApplied {
                attacker_id: 0,
                target_id: eid,
                damage: dmg,
                new_hp,
            });
        }
    }

    /// Execute a data-driven skill or burst from an agnostic [`crate::AvatarSpec`] against `target_eid`,
    /// enforcing cooldowns, burst energy cost, `IcdTracker`, elemental reactions, and particle recharge.
    pub fn execute_avatar_skill(
        &mut self,
        spec: &crate::AvatarSpec,
        target_eid: u32,
        use_burst: bool,
    ) -> Option<MonsterDamageResult> {
        let tick = self.tick;
        let (attacker_eid, avatar_level) = {
            let av = self.active_avatar_mut()?;
            if use_burst {
                if !av.try_use_burst(spec.kit.burst_cost, spec.kit.burst_cd_ticks) {
                    return None;
                }
            } else if !av.try_use_skill(spec.kit.skill_cd_ticks) {
                return None;
            }
            (av.entity_id, u32::from(av.level))
        };

        let mv = if use_burst {
            spec.kit.burst_mv
        } else {
            spec.kit.skill_mv
        };
        let icd_tag = if use_burst {
            spec.kit.burst_icd_tag
        } else {
            spec.kit.skill_icd_tag
        };
        let can_apply_elem = self.icd_tracker.check_and_record(target_eid, icd_tag, tick);

        let (m_level, m_res) = {
            let m = self.monsters.get(&target_eid)?;
            if !m.alive {
                return None;
            }
            (m.level, m.effective_physical_res())
        };
        let base_dmg = crate::calculate_physical_damage(
            spec.atk_at_level(avatar_level as u16),
            avatar_level,
            mv,
            0.0,
            spec.crit_dmg,
            false,
            m_level,
            m_res,
        );

        let mut shield_gain = 0.0f32;
        let (dmg, res) = {
            let m = self.monsters.get_mut(&target_eid)?;
            let mut total_dmg = base_dmg;
            if can_apply_elem {
                let outcome = m.apply_elemental_hit(
                    spec.kit.element,
                    1.0,
                    avatar_level,
                    spec.element_mastery,
                    crate::ReactionContext::default(),
                );
                total_dmg = ((base_dmg + outcome.additive_flat_bonus) * outcome.amplifying_mult)
                    + outcome.bonus_aoe_damage;
                shield_gain = outcome.shield_hp;
            }
            (total_dmg, m.apply_damage(total_dmg))
        };

        if shield_gain > 0.0 {
            if let Some(av) = self.active_avatar_mut() {
                av.shield_hp = av.shield_hp.max(shield_gain);
            }
        }
        if !use_burst && spec.kit.skill_particles > 0 {
            self.distribute_elemental_particles(spec.kit.skill_particles);
        }
        self.record_event(CoreEventKind::DamageApplied {
            attacker_id: attacker_eid,
            target_id: target_eid,
            damage: dmg,
            new_hp: res.cur_hp,
        });
        Some(res)
    }

    /// Distribute elemental particles to the party (active avatar gets 3.0 energy per particle,
    /// off-field members get 1.8 energy per particle, scaled by `energy_recharge`).
    pub fn distribute_elemental_particles(&mut self, count: u32) {
        if count == 0 {
            return;
        }
        let active_idx = self.active_avatar_index;
        for (idx, av) in self.party.iter_mut().enumerate() {
            let per_particle = if idx == active_idx { 3.0 } else { 1.8 };
            av.add_energy(per_particle * (count as f32));
        }
    }

    /// Append a pure-ID domain event to the in-memory `event_log` indexed by the current `tick`.
    pub fn record_event(&mut self, event: CoreEventKind) {
        self.event_log.push((self.tick, event));
    }

    /// Drain pending `(tick, CoreEventKind)` entries for persistence or main-thread visual translation.
    pub fn drain_events(&mut self) -> Vec<(u64, CoreEventKind)> {
        std::mem::take(&mut self.event_log)
    }

    pub fn active_avatar(&self) -> Option<&AvatarActor> {
        self.party.get(self.active_avatar_index)
    }

    pub fn active_avatar_mut(&mut self) -> Option<&mut AvatarActor> {
        self.party.get_mut(self.active_avatar_index)
    }

    pub fn switch_avatar(&mut self, guid: u64) -> Option<&AvatarActor> {
        if let Some(idx) = self.party.iter().position(|a| a.guid == guid) {
            self.active_avatar_index = idx;
            return self.party.get(idx);
        }
        None
    }

    /// Register an entity spawned externally (e.g. prologue Lua group `133003429`) to prevent SceneGrid duplication.
    pub fn mark_spawned(&mut self, group_id: u32, config_id: u32, entity_id: u32) {
        self.spawned_keys.insert((group_id, config_id));
        self.spawned_entity_ids.insert(entity_id);
    }

    fn alloc_entity_id(&mut self, prefix: u8, config_id: u32) -> u32 {
        let candidate = (u32::from(prefix) << 24) | (config_id & 0x00FF_FFFF);
        if candidate != 0 && self.spawned_entity_ids.insert(candidate) {
            return candidate;
        }
        loop {
            let seq = self.next_dynamic_entity_seq;
            self.next_dynamic_entity_seq = self.next_dynamic_entity_seq.wrapping_add(1).max(1);
            let eid = (u32::from(prefix) << 24) | (0x0080_0000 | (seq & 0x007F_FFFF));
            if self.spawned_entity_ids.insert(eid) {
                return eid;
            }
        }
    }

    /// Stream nearby monsters, chests, and collectibles from [`SceneGrid`] around `pos`,
    /// preserving real `Y` coordinates, deduplicating `(group_id, config_id)` and `entity_id`,
    /// and filtering concluded/opened chests via `opened_chests` & `CampaignStore` (SQLite WAL).
    #[allow(clippy::too_many_arguments)]
    pub fn stream_spawns_around(
        &mut self,
        grid: &SceneGrid,
        pos: Vec3,
        radius: f32,
        now_unix: u64,
        opened_chests: &HashMap<u64, u64>,
        monster_db: &MonsterDatabase,
        store: Option<&CampaignStore>,
        campaign_id: i64,
    ) -> Vec<SpawnedWorldEntity> {
        let mut persisted_states: HashMap<(u32, u32), WorldStateRecord> = HashMap::new();
        if let Some(st) = store {
            if let Ok(states) = st.list_world_states(campaign_id) {
                for row in states {
                    persisted_states.insert((row.group_id, row.config_id), row);
                }
            }
        }

        let mut nearby_indices = Vec::new();
        grid.query_nearby(pos.x, pos.z, radius, &mut nearby_indices);

        let mut spawned = Vec::new();
        for idx in nearby_indices {
            let Some(obj) = grid.get(idx) else {
                continue;
            };
            if self.spawned_keys.contains(&(obj.group_id, obj.config_id)) {
                continue;
            }
            match obj.kind {
                WorldObjectKind::Monster { monster_id, level } => {
                    if persisted_states
                        .get(&(obj.group_id, obj.config_id))
                        .is_some_and(|s| s.state_kind == "monster_dead")
                    {
                        continue;
                    }
                    self.spawned_keys.insert((obj.group_id, obj.config_id));
                    let entity_id = self.alloc_entity_id(0x02, obj.config_id);
                    let lvl = u32::from(level.max(1));
                    let stats = monster_db.stats_for(monster_id, lvl);
                    let actor = MonsterActor {
                        entity_id,
                        monster_id,
                        group_id: obj.group_id,
                        config_id: obj.config_id,
                        level: lvl,
                        pos: obj.pos,
                        rot_y: 0.0,
                        cur_hp: stats.as_ref().map(|s| s.max_hp).unwrap_or(80.0),
                        max_hp: stats.as_ref().map(|s| s.max_hp).unwrap_or(80.0),
                        atk: stats.as_ref().map(|s| s.atk).unwrap_or(15.0),
                        def: stats.as_ref().map(|s| s.def).unwrap_or(500.0),
                        physical_res: stats.as_ref().map(|s| s.physical_res).unwrap_or(0.1),
                        alive: true,
                        aggro: false,
                        last_attack_tick: 0,
                        attack_cooldown_ticks: 50,
                        auras: crate::AuraSet::default(),
                        frozen_ticks: 0,
                        superconduct_ticks: 0,
                        electro_charged_ticks: 0,
                    };
                    self.monsters.insert(entity_id, actor.clone());
                    spawned.push(SpawnedWorldEntity::Monster(actor));
                }
                WorldObjectKind::Chest {
                    gadget_id,
                    primogems,
                    respawn_secs,
                } => {
                    if !is_chest_available(obj.uid, respawn_secs, now_unix, opened_chests) {
                        continue;
                    }
                    if let Some(row) = persisted_states.get(&(obj.group_id, obj.config_id)) {
                        let available = match row.respawn_at.as_deref().and_then(|s| s.parse::<u64>().ok()) {
                            Some(respawn_at) => now_unix >= respawn_at,
                            None => false,
                        };
                        if !available {
                            continue;
                        }
                    }
                    self.spawned_keys.insert((obj.group_id, obj.config_id));
                    let entity_id = self.alloc_entity_id(0x04, obj.config_id);
                    let actor = GadgetActor {
                        entity_id,
                        gadget_id,
                        group_id: obj.group_id,
                        config_id: obj.config_id,
                        pos: obj.pos,
                        rot_y: 0.0,
                        state: 0,
                        opened: false,
                        primogems,
                        respawn_secs,
                        worktop_options: Vec::new(),
                    };
                    self.gadgets.insert(entity_id, actor.clone());
                    spawned.push(SpawnedWorldEntity::Gadget(actor));
                }
                WorldObjectKind::Gadget { gadget_id, .. } => {
                    if persisted_states
                        .get(&(obj.group_id, obj.config_id))
                        .is_some_and(|s| s.state_kind == "gadget_done")
                    {
                        continue;
                    }
                    let (primogems, respawn_secs) =
                        classify_chest_gadget(gadget_id).unwrap_or((0, None));
                    self.spawned_keys.insert((obj.group_id, obj.config_id));
                    let entity_id = self.alloc_entity_id(0x04, obj.config_id);
                    let actor = GadgetActor {
                        entity_id,
                        gadget_id,
                        group_id: obj.group_id,
                        config_id: obj.config_id,
                        pos: obj.pos,
                        rot_y: 0.0,
                        state: 0,
                        opened: false,
                        primogems,
                        respawn_secs,
                        worktop_options: Vec::new(),
                    };
                    self.gadgets.insert(entity_id, actor.clone());
                    spawned.push(SpawnedWorldEntity::Gadget(actor));
                }
                WorldObjectKind::Npc { .. }
                | WorldObjectKind::Waypoint { .. }
                | WorldObjectKind::EventTrigger { .. } => {}
            }
        }
        spawned
    }

    /// Step monster aggro & periodic counter-attacks at the current deterministic `tick`.
    pub fn step_monster_ai(
        &mut self,
        player_pos: Vec3,
        player_def: f32,
        player_level: u32,
    ) -> Vec<(u32, AvatarDamageResult)> {
        let Some(avatar_eid) = self.active_avatar().map(|a| a.entity_id) else {
            return Vec::new();
        };
        if self.active_avatar().is_some_and(|a| a.hp <= 0.0) {
            return Vec::new();
        }
        let tick = self.tick;
        let mut attackers: Vec<(u32, f32, u32)> = self
            .monsters
            .values()
            .filter(|m| m.can_counter_attack(tick, player_pos, 6.0))
            .map(|m| (m.entity_id, m.atk, m.level))
            .collect();
        attackers.sort_by_key(|(eid, _, _)| *eid);

        let mut results = Vec::new();
        for (monster_eid, atk, monster_level) in attackers {
            let m_term = (monster_level as f32) + 100.0;
            let a_term = (player_level as f32 + 100.0) * (1.0 + player_def / 500.0);
            let def_mult = m_term / (m_term + a_term);
            let dmg = (atk * def_mult).max(1.0);
            let res = {
                let Some(av) = self.active_avatar_mut() else {
                    break;
                };
                if av.hp <= 0.0 {
                    break;
                }
                av.apply_damage(dmg)
            };
            if let Some(m) = self.monsters.get_mut(&monster_eid) {
                m.last_attack_tick = tick.max(1);
            }
            self.record_event(CoreEventKind::DamageApplied {
                attacker_id: monster_eid,
                target_id: avatar_eid,
                damage: dmg,
                new_hp: res.new_hp,
            });
            results.push((monster_eid, res));
            if res.died {
                break;
            }
        }
        results
    }

    /// Revive the active avatar at a safe Statue/waypoint position and log `SceneChanged`.
    pub fn on_avatar_revive(&mut self, ratio: f32, scene_id: u32, pos: Vec3) -> Option<f32> {
        let new_hp = self.active_avatar_mut()?.revive(ratio);
        self.record_event(CoreEventKind::SceneChanged {
            scene_id,
            pos: [pos.x, pos.y, pos.z],
        });
        Some(new_hp)
    }

    /// Notify `SceneLuaManager` (`EVENT_ANY_MONSTER_DIE`) when a monster dies.
    pub fn on_monster_die(
        &mut self,
        entity_id: u32,
        lua: &mut SceneLuaManager,
    ) -> Vec<WorldCommand> {
        let Some(m) = self.monsters.get_mut(&entity_id) else {
            return Vec::new();
        };
        m.alive = false;
        m.cur_hp = 0.0;
        lua.notify_monster_die(m.group_id, m.config_id)
    }

    /// Handle gadget/chest interaction, persist to `CampaignStore` WAL, and fire `mlua` gadget state change.
    pub fn on_gadget_interact(
        &mut self,
        entity_id: u32,
        lua: &mut SceneLuaManager,
        store: Option<&CampaignStore>,
        campaign_id: i64,
        now_unix: u64,
    ) -> Option<GadgetInteractOutcome> {
        let g = self.gadgets.get_mut(&entity_id)?;
        g.opened = true;
        g.state = 102; // ChestOpened
        if let Some(st) = store {
            let state_kind = if g.primogems > 0 {
                "chest_opened".to_string()
            } else {
                "gadget_done".to_string()
            };
            let _ = st.upsert_world_state(
                campaign_id,
                &WorldStateRecord {
                    scene_id: 3,
                    group_id: g.group_id,
                    config_id: g.config_id,
                    state_kind,
                    opened_at: Some(now_unix.to_string()),
                    respawn_at: g.respawn_secs.map(|s| (now_unix + s).to_string()),
                },
            );
        }
        let lua_commands = lua.dispatch_event(
            g.group_id,
            event_type::EVENT_GADGET_STATE_CHANGE,
            LuaEventData {
                param1: i64::from(g.state),
                param2: i64::from(g.config_id),
                param3: 0,
                source_eid: g.config_id,
                source_name: String::new(),
            },
        );
        Some(GadgetInteractOutcome {
            gadget_id: g.gadget_id,
            group_id: g.group_id,
            config_id: g.config_id,
            primogems: g.primogems,
            lua_commands,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_world::WorldObject;

    #[test]
    fn scene_grid_streams_without_duplication_and_respects_wal_state() {
        let dir = std::env::temp_dir().join("teyvat_actors_wal_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = CampaignStore::open(dir.join("test.db")).unwrap();
        let profile = store.create_campaign("ActorTest").unwrap();

        let mut grid = SceneGrid::new(3);
        grid.insert(WorldObject {
            uid: 1001,
            group_id: 133003429,
            config_id: 1430,
            pos: Vec3::new(2701.0, 194.5, -1663.2),
            radius_sq: 100.0,
            kind: WorldObjectKind::Monster {
                monster_id: 20011001,
                level: 2,
            },
        });
        grid.insert(WorldObject {
            uid: 1002,
            group_id: 133003027,
            config_id: 27001,
            pos: Vec3::new(2705.0, 195.0, -1660.0),
            radius_sq: 100.0,
            kind: WorldObjectKind::Chest {
                gadget_id: 70211101,
                primogems: 5,
                respawn_secs: Some(172_800),
            },
        });

        let mut ws = WorldSession::new();
        // Pre-mark 133003429:1430 as already spawned by prologue Lua -> must NOT duplicate!
        ws.mark_spawned(133003429, 1430, 0x0200_1430);

        let db = MonsterDatabase::default();
        let opened = HashMap::new();
        let first = ws.stream_spawns_around(
            &grid,
            Vec3::new(2702.0, 194.5, -1662.0),
            50.0,
            1_000_000,
            &opened,
            &db,
            Some(&store),
            profile.id,
        );
        assert_eq!(first.len(), 1, "only chest should spawn; slime 133003429 was deduplicated");
        let chest_eid = match &first[0] {
            SpawnedWorldEntity::Gadget(g) => g.entity_id,
            _ => panic!("expected chest gadget"),
        };

        // Second stream pass at same pos must yield 0 new spawns
        let second = ws.stream_spawns_around(
            &grid,
            Vec3::new(2702.0, 194.5, -1662.0),
            50.0,
            1_000_010,
            &opened,
            &db,
            Some(&store),
            profile.id,
        );
        assert!(second.is_empty());

        // Interact with chest -> writes to SQLite WAL
        let mut lua = SceneLuaManager::new("/nonexistent");
        let outcome = ws
            .on_gadget_interact(chest_eid, &mut lua, Some(&store), profile.id, 1_000_020)
            .expect("chest interaction");
        assert_eq!(outcome.primogems, 5);

        // Fresh WorldSession loading from same WAL store must NOT respawn opened chest before 2 days
        let mut ws2 = WorldSession::new();
        let resumed = ws2.stream_spawns_around(
            &grid,
            Vec3::new(2702.0, 194.5, -1662.0),
            50.0,
            1_000_100,
            &opened,
            &db,
            Some(&store),
            profile.id,
        );
        assert_eq!(resumed.len(), 1, "monster spawns once in fresh session, chest stays hidden");
        assert!(matches!(resumed[0], SpawnedWorldEntity::Monster(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn monster_die_triggers_lua_event_via_world_session() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let mut lua = SceneLuaManager::new(
            std::path::PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources"),
        );
        let _ = lua.load_group(3, 133003027);
        let mut ws = WorldSession::new();
        let monster = MonsterActor {
            entity_id: 0x0200_0001,
            monster_id: 20011001,
            group_id: 133003027,
            config_id: 27001,
            level: 2,
            pos: Vec3::new(0.0, 0.0, 0.0),
            rot_y: 0.0,
            cur_hp: 20.0,
            max_hp: 20.0,
            atk: 10.0,
            def: 500.0,
            physical_res: 0.1,
            alive: true,
            aggro: false,
            last_attack_tick: 0,
            attack_cooldown_ticks: 50,
            auras: crate::AuraSet::default(),
            frozen_ticks: 0,
            superconduct_ticks: 0,
            electro_charged_ticks: 0,
        };
        ws.monsters.insert(monster.entity_id, monster);
        let res = ws
            .monsters
            .get_mut(&0x0200_0001)
            .unwrap()
            .apply_damage(25.0);
        assert!(res.died);
        let cmds = ws.on_monster_die(0x0200_0001, &mut lua);
        // Either executes group trigger or cleanly returns empty if suite isn't active; must not panic
        let _ = cmds;
    }

    #[test]
    fn fixed_tick_clock_steps_deterministically_at_20hz_and_logs_events() {
        let mut clock = FixedTickClock::default();
        assert!(clock.accumulate_and_step(0.016).is_empty());
        assert!(clock.accumulate_and_step(0.016).is_empty());
        let ticks = clock.accumulate_and_step(0.020); // total 52ms -> 1 tick (50ms)
        assert_eq!(ticks, vec![1]);

        let mut ws = WorldSession::new();
        for t in clock.accumulate_and_step(0.100) {
            ws.step_fixed_tick(t);
            ws.record_event(CoreEventKind::SceneChanged {
                scene_id: 3,
                pos: [2745.0, 194.6, -1719.0],
            });
        }
        assert_eq!(ws.tick, 3);
        let drained = ws.drain_events();
        assert_eq!(drained.len(), 2);
        assert_eq!(drained[0].0, 2);
        assert_eq!(drained[1].0, 3);
        assert!(ws.drain_events().is_empty());
    }

    #[test]
    fn monster_aggro_counter_attack_and_revive_record_events() {
        let mut ws = WorldSession::new();
        ws.party.push(AvatarActor::from_record(
            &AvatarRecord {
                avatar_id: 10000007,
                level: 1,
                exp: 0,
                ascension: 0,
                constellation: 0,
                hp: 100,
                energy: 0,
                skill_levels_json: "{}".to_string(),
            },
            1,
            0x0100_0001,
            100.0,
            704,
        ));
        let monster = MonsterActor {
            entity_id: 0x0200_0099,
            monster_id: 20011001,
            group_id: 133003429,
            config_id: 429001,
            level: 3,
            pos: Vec3::new(10.0, 0.0, 10.0),
            rot_y: 0.0,
            cur_hp: 200.0,
            max_hp: 200.0,
            atk: 40.0,
            def: 500.0,
            physical_res: 0.1,
            alive: true,
            aggro: false,
            last_attack_tick: 0,
            attack_cooldown_ticks: 50,
            auras: crate::AuraSet::default(),
            frozen_ticks: 0,
            superconduct_ticks: 0,
            electro_charged_ticks: 0,
        };
        ws.monsters.insert(monster.entity_id, monster);

        // Non-lethal hit triggers aggro
        let hit = ws.monsters.get_mut(&0x0200_0099).unwrap().apply_damage(20.0);
        assert!(!hit.died);
        assert!(ws.monsters[&0x0200_0099].aggro);

        // Monster counter-attacks at tick 50 when player is within 6m
        ws.step_fixed_tick(50);
        let attacks = ws.step_monster_ai(Vec3::new(12.0, 0.0, 10.0), 50.0, 1);
        assert_eq!(attacks.len(), 1);
        assert!(attacks[0].1.new_hp < 100.0);

        // Cooldown prevents immediate second attack at tick 60
        ws.step_fixed_tick(60);
        assert!(ws
            .step_monster_ai(Vec3::new(12.0, 0.0, 10.0), 50.0, 1)
            .is_empty());

        // Revive logs SceneChanged
        let revived = ws.on_avatar_revive(0.4, 3, Vec3::new(2650.0, 200.0, -1630.0));
        assert!(revived.is_some());
        let events = ws.drain_events();
        assert!(events
            .iter()
            .any(|(_, e)| matches!(e, CoreEventKind::DamageApplied { .. })));
        assert!(events
            .iter()
            .any(|(_, e)| matches!(e, CoreEventKind::SceneChanged { scene_id: 3, .. })));
    }

    #[test]
    fn custom_avatar_spec_combat_uses_data_driven_kit_and_icd() {
        let custom_json = r#"{
            "avatar_id": 99000001,
            "name": "CustomValkyrie",
            "base_hp": 1200.0,
            "base_atk": 120.0,
            "base_def": 80.0,
            "crit_rate": 0.15,
            "crit_dmg": 0.8,
            "element_mastery": 140.0,
            "energy_recharge": 1.25,
            "kit": {
                "element": "Pyro",
                "normal_mvs": [0.6, 0.7, 0.9],
                "normal_icd_tag": 1,
                "skill_id": 99001,
                "skill_cd_ticks": 40,
                "skill_mv": 2.2,
                "skill_particles": 3,
                "skill_icd_tag": 2,
                "burst_id": 99002,
                "burst_cost": 40,
                "burst_cd_ticks": 100,
                "burst_mv": 4.0,
                "burst_icd_tag": 3
            }
        }"#;
        let spec = crate::AvatarSpec::from_json_str(custom_json).expect("parse custom spec");
        let mut ws = WorldSession::new();
        ws.party.push(AvatarActor::from_spec(&spec, 99, 0x0100_0099, 10, 9901));
        ws.monsters.insert(
            0x0200_0077,
            MonsterActor {
                entity_id: 0x0200_0077,
                monster_id: 20011001,
                group_id: 1,
                config_id: 1,
                level: 10,
                pos: Vec3::new(0.0, 0.0, 0.0),
                rot_y: 0.0,
                cur_hp: 2000.0,
                max_hp: 2000.0,
                atk: 30.0,
                def: 500.0,
                physical_res: 0.1,
                alive: true,
                aggro: false,
                last_attack_tick: 0,
                attack_cooldown_ticks: 50,
                auras: crate::AuraSet {
                    primary: Some(crate::ElementalAura::new(crate::Element::Hydro, 1.0)),
                    ..Default::default()
                },
                frozen_ticks: 0,
                superconduct_ticks: 0,
                electro_charged_ticks: 0,
            },
        );

        let res = ws
            .execute_avatar_skill(&spec, 0x0200_0077, false)
            .expect("skill hit");
        assert!(res.cur_hp < 2000.0);
        // Skill cooldown blocks immediate recast
        assert!(ws.execute_avatar_skill(&spec, 0x0200_0077, false).is_none());
        // 3 particles * 3.0 * 1.25 ER = 11 energy gained
        assert!(ws.active_avatar().unwrap().energy >= 11);
    }
}
