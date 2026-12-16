use std::path::Path;
use std::sync::Mutex;

use teyvat_core::{
    calculate_physical_damage, is_valid_player_hit_target, AvatarActor, AvatarDamageResult,
    AvatarRecord, CampaignStore, CoreEventKind, FixedTickClock, MonsterActor, MonsterDamageResult,
    MonsterDatabase, SceneLuaManager, Vec3, WorldCommand, WorldSession,
};

/// Visual command drained exclusively on Unity's Main Thread (`PlayerLoop` / `Update`).
#[derive(Debug, Clone, PartialEq)]
pub struct MainThreadVisualCommand {
    pub tick: u64,
    pub event: CoreEventKind,
}

/// Direct in-process bridge connecting client memory hooks to `teyvat-core` semi-OOP actors.
pub struct NativeWorldBridge {
    pub world: WorldSession,
    pub clock: FixedTickClock,
    pub monster_db: MonsterDatabase,
    pub scene_lua: SceneLuaManager,
    pub store: Option<CampaignStore>,
    pub campaign_id: i64,
    pub has_anemo: bool,
    pub avatar_level: u16,
    pub avatar_atk: f32,
    pub metadata_base: Option<usize>,
    pub il2cpp_section_range: Option<(usize, usize)>,
}

impl NativeWorldBridge {
    pub fn new(resources_dir: &Path, db_path: Option<&Path>) -> Self {
        let monster_db = MonsterDatabase::load_from_excel_dir(&resources_dir.join("ExcelBinOutput"))
            .unwrap_or_default();
        let scene_lua = SceneLuaManager::new(resources_dir);
        let (store, campaign_id) = match db_path.and_then(|p| CampaignStore::open(p).ok()) {
            Some(st) => {
                let cid = st
                    .list_campaigns()
                    .ok()
                    .and_then(|v| v.first().map(|c| c.id))
                    .unwrap_or(1);
                (Some(st), cid)
            }
            None => (None, 1),
        };
        let mut world = WorldSession::new();
        world.party.push(AvatarActor::from_record(
            &AvatarRecord {
                avatar_id: 10000007,
                level: 1,
                exp: 0,
                ascension: 0,
                hp: 912,
                energy: 0,
                constellation: 0,
                skill_levels_json: "{}".to_string(),
            },
            0x0100_0000_0000_0001,
            0x0800_0003,
            911.791,
            704,
        ));
        Self {
            world,
            clock: FixedTickClock::default(),
            monster_db,
            scene_lua,
            store,
            campaign_id,
            has_anemo: false,
            avatar_level: 1,
            avatar_atk: 41.0,
            metadata_base: None,
            il2cpp_section_range: None,
        }
    }

    /// Register or spawn a monster directly in `WorldSession` using data-driven `MonsterDatabase` stats.
    pub fn spawn_monster(
        &mut self,
        entity_id: u32,
        monster_id: u32,
        group_id: u32,
        config_id: u32,
        level: u32,
        pos: Vec3,
    ) -> MonsterActor {
        let stats = self.monster_db.stats_for(monster_id, level);
        let actor = MonsterActor {
            entity_id,
            monster_id,
            group_id,
            config_id,
            level,
            pos,
            rot_y: 0.0,
            cur_hp: stats.as_ref().map(|s| s.max_hp).unwrap_or(80.0),
            max_hp: stats.as_ref().map(|s| s.max_hp).unwrap_or(80.0),
            atk: stats.as_ref().map(|s| s.atk).unwrap_or(17.53),
            def: stats.as_ref().map(|s| s.def).unwrap_or(510.0),
            physical_res: stats.as_ref().map(|s| s.physical_res).unwrap_or(0.1),
            alive: true,
            aggro: false,
            last_attack_tick: 0,
            attack_cooldown_ticks: 50,
            auras: teyvat_core::AuraSet::default(),
            frozen_ticks: 0,
            superconduct_ticks: 0,
            electro_charged_ticks: 0,
        };
        self.world.mark_spawned(group_id, config_id, entity_id);
        self.world.monsters.insert(entity_id, actor.clone());
        actor
    }

    /// Direct hook handler for player melee hit against a monster entity.
    pub fn on_native_player_hit(
        &mut self,
        attacker_eid: u32,
        target_eid: u32,
        combo_idx: usize,
    ) -> Option<(MonsterDamageResult, Vec<WorldCommand>)> {
        let (alive, cur_hp, level, phys_res) = self
            .world
            .monsters
            .get(&target_eid)
            .map(|m| (m.alive, m.cur_hp, m.level, m.physical_res))?;
        if !is_valid_player_hit_target(
            attacker_eid,
            target_eid,
            alive,
            cur_hp,
            None,
            self.has_anemo,
        ) {
            return None;
        }
        let mv = self.monster_db.traveler_normal_mv(combo_idx);
        let dmg = calculate_physical_damage(
            self.avatar_atk,
            u32::from(self.avatar_level),
            mv,
            0.0,
            0.5,
            false,
            level,
            phys_res,
        );
        let res = self.world.monsters.get_mut(&target_eid)?.apply_damage(dmg);
        let lua_cmds = if res.died {
            self.world.on_monster_die(target_eid, &mut self.scene_lua)
        } else {
            Vec::new()
        };
        Some((res, lua_cmds))
    }

    /// Direct hook handler for fall impact damage on the active `AvatarActor`.
    pub fn on_native_fall_impact(&mut self, drop_height_m: f32) -> Option<AvatarDamageResult> {
        let factor = if drop_height_m >= 28.0 {
            1.0
        } else if drop_height_m >= 22.0 {
            0.66
        } else if drop_height_m >= 16.0 {
            0.35
        } else if drop_height_m >= 12.0 {
            0.18
        } else {
            return None;
        };
        let av = self.world.active_avatar_mut()?;
        let entity_id = av.entity_id;
        let dmg = av.max_hp * factor;
        let res = av.apply_damage(dmg);
        self.world.record_event(CoreEventKind::DamageApplied {
            attacker_id: entity_id,
            target_id: entity_id,
            damage: dmg,
            new_hp: res.new_hp,
        });
        Some(res)
    }

    /// Accumulate Unity `delta_secs`, step `teyvat-core` in deterministic `50 ms` ticks,
    /// persist events to SQLite WAL, and drain visual commands exclusively for the Main Thread.
    pub fn tick_from_unity_main_thread(&mut self, delta_secs: f32) -> Vec<MainThreadVisualCommand> {
        let ticks = self.clock.accumulate_and_step(delta_secs);
        for t in ticks {
            self.world.step_fixed_tick(t);
        }
        let drained = self.world.drain_events();
        if let Some(store) = &self.store {
            for (tick, ev) in &drained {
                let _ = store.append_event_log(self.campaign_id, *tick, ev);
            }
        }
        drained
            .into_iter()
            .map(|(tick, event)| MainThreadVisualCommand { tick, event })
            .collect()
    }
}

pub static GLOBAL_BRIDGE: Mutex<Option<NativeWorldBridge>> = Mutex::new(None);
