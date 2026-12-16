use teyvat_core::{
    event_type, LuaEventData, SceneGrid, SpawnedWorldEntity, Vec3,
};

use crate::packet::{cmd_v7_2, PacketFrame};
use crate::v4_0::wire;
use crate::v7_2::{v72_monster_db, MonsterRuntimeState, V72Session, SCENE_3_GRID};

impl V72Session {
    /// Stream nearby monsters from [`SceneGrid`] via `WorldSession`, throttled by 8m movement,
    /// batched into a single `SCENE_ENTITY_APPEAR_NOTIFY` packet, and strictly deduplicated
    /// against prologue Lua entities (`133003429:1430`).
    pub(crate) fn stream_scene_grid_spawns_with_grid(
        &mut self,
        grid: &SceneGrid,
        pos: Vec3,
        now: u64,
    ) -> Vec<PacketFrame> {
        if self.scene_id != 3 || !self.scene_ready {
            return Vec::new();
        }
        if let Some(prev) = self.last_stream_pos {
            if prev.dist_sq_xz(pos) < 64.0 {
                return Vec::new();
            }
        }
        self.last_stream_pos = Some(pos);

        // Sync any already-spawned Lua entities so WorldSession never duplicates them.
        for &(group_id, config_id) in &self.spawned_lua_entities {
            let eid = self
                .lua_entity_ids
                .get(&(group_id, config_id))
                .copied()
                .unwrap_or(0);
            self.world_session.mark_spawned(group_id, config_id, eid);
        }
        // Always reserve prologue Hydro Slime (133003429:1430) for the prologue quest/Lua flow.
        self.world_session
            .mark_spawned(133003429, 1430, 0x0200_1430);

        let spawned = {
            let store_guard = self.store.as_ref().and_then(|s| s.lock().ok());
            self.world_session.stream_spawns_around(
                grid,
                pos,
                55.0,
                Self::now_unix_secs(),
                &self.opened_chests,
                v72_monster_db(),
                store_guard.as_deref(),
                self.profile.id,
            )
        };

        let mut batched_appear = Vec::with_capacity(2048);
        let mut count = 0usize;
        for item in spawned {
            let entity_frame = match item {
                SpawnedWorldEntity::Monster(m) => {
                    if self.monster_states.contains_key(&m.entity_id) {
                        continue;
                    }
                    // Skip quest/wave-gated monsters whose group's initial Lua suite does not spawn them
                    let _ = self.scene_lua.load_group(3, m.group_id);
                    if let Some(snap) = self.scene_lua.group_snapshot(m.group_id) {
                        if !snap.alive_monsters.contains(&m.config_id) {
                            continue;
                        }
                    }
                    self.monster_states.insert(
                        m.entity_id,
                        MonsterRuntimeState {
                            monster_id: m.monster_id,
                            group_id: m.group_id,
                            config_id: m.config_id,
                            level: m.level,
                            pos: m.pos,
                            born_pos: m.pos,
                            cur_hp: m.cur_hp,
                            max_hp: m.max_hp,
                            atk: m.atk,
                            physical_res: m.physical_res,
                            alive: true,
                            aggro: false,
                            last_attack_ms: 0,
                            auras: teyvat_core::AuraSet::default(),
                        },
                    );
                    Self::build_monster_appear_notify(
                        m.entity_id,
                        m.monster_id,
                        m.group_id,
                        m.config_id,
                        m.level,
                        (m.pos.x, m.pos.y, m.pos.z),
                        (m.max_hp, m.atk, m.def, m.physical_res),
                        now,
                    )
                }
                SpawnedWorldEntity::Gadget(g) => {
                    // Stream only gatherables/fruits (7050xxxx / 10xxxx); skip decorative ambient gadgets
                    if !matches!(g.gadget_id, 70500000..=70509999 | 100000..=109999) {
                        continue;
                    }
                    Self::build_world_gadget_appear_notify(
                        g.entity_id,
                        g.gadget_id,
                        g.group_id,
                        g.config_id,
                        (g.pos.x, g.pos.y, g.pos.z),
                        g.state,
                        now,
                    )
                }
            };
            // Append entity bytes (field 2) into batched SceneEntityAppearNotify
            for (f, b) in wire::read_bytes_fields(&entity_frame.body) {
                if f == 2 {
                    wire::push_bytes_field(&mut batched_appear, 2, &b);
                }
            }
            count += 1;
            if count >= 24 {
                break;
            }
        }
        if count == 0 {
            Vec::new()
        } else {
            wire::push_varint_field(&mut batched_appear, 9, 1); // VISION_MEET
            vec![PacketFrame::with_seq(
                cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY,
                7,
                now,
                batched_appear,
            )]
        }
    }

    pub(crate) fn stream_scene_grid_spawns(&mut self, pos: Vec3, now: u64) -> Vec<PacketFrame> {
        let Some(grid) = SCENE_3_GRID.get() else {
            return Vec::new();
        };
        self.stream_scene_grid_spawns_with_grid(grid, pos, now)
    }

    pub(crate) fn build_world_gadget_appear_notify(
        entity_id: u32,
        gadget_id: u32,
        group_id: u32,
        config_id: u32,
        pos_xyz: (f32, f32, f32),
        state: u32,
        now: u64,
    ) -> PacketFrame {
        let mut gadget = Vec::with_capacity(48);
        wire::push_varint_field(&mut gadget, 1, u64::from(gadget_id));
        wire::push_varint_field(&mut gadget, 2, u64::from(group_id));
        wire::push_varint_field(&mut gadget, 3, u64::from(config_id));
        wire::push_varint_field(&mut gadget, 7, u64::from(state));
        wire::push_varint_field(&mut gadget, 9, 1); // is_enable_interact

        let pos = wire::encode_vector(pos_xyz.0, pos_xyz.1, pos_xyz.2);
        let rot = wire::encode_vector(0.0, 0.0, 0.0);
        let speed = wire::encode_vector(0.0, 0.0, 0.0);
        let mut motion = Vec::with_capacity(64);
        wire::push_bytes_field(&mut motion, 1, &pos);
        wire::push_bytes_field(&mut motion, 2, &rot);
        wire::push_bytes_field(&mut motion, 3, &speed);

        let mut entity = Vec::with_capacity(140);
        wire::push_varint_field(&mut entity, 1, 4); // PROT_ENTITY_GADGET
        wire::push_varint_field(&mut entity, 2, u64::from(entity_id));
        wire::push_bytes_field(&mut entity, 4, &motion);
        wire::push_varint_field(&mut entity, 7, 1); // LIFE_ALIVE
        wire::push_bytes_field(&mut entity, 13, &gadget);

        let mut appear = Vec::with_capacity(160);
        wire::push_bytes_field(&mut appear, 2, &entity);
        wire::push_varint_field(&mut appear, 9, 1); // VISION_MEET
        PacketFrame::with_seq(cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY, 7, now, appear)
    }

    /// Handle `SELECT_WORKTOP_OPTION_REQ` (`gadget_entity_id = 15`, `option_id = 9`).
    pub(crate) fn handle_select_worktop_option_req(
        &mut self,
        body: &[u8],
        now: u64,
    ) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let gadget_entity_id = vars
            .iter()
            .find(|(f, _)| *f == 15)
            .map(|(_, v)| *v as u32)
            .unwrap_or(0);
        let option_id = vars
            .iter()
            .find(|(f, _)| *f == 9)
            .map(|(_, v)| *v as u32)
            .unwrap_or(0);

        let mut out = Vec::new();
        if let Some((group_id, config_id)) = self
            .world_session
            .gadgets
            .get(&gadget_entity_id)
            .map(|g| (g.group_id, g.config_id))
        {
            let cmds = self.scene_lua.dispatch_event(
                group_id,
                event_type::EVENT_SELECT_OPTION,
                LuaEventData {
                    param1: i64::from(config_id),
                    param2: i64::from(option_id),
                    param3: 0,
                    source_eid: config_id,
                    source_name: String::new(),
                },
            );
            if !cmds.is_empty() {
                out.extend(self.apply_lua_world_commands(cmds, now));
            }
        }

        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 2, u64::from(gadget_entity_id));
        wire::push_varint_field(&mut rsp, 13, 0); // retcode = 0
        wire::push_varint_field(&mut rsp, 15, u64::from(option_id));
        out.push(PacketFrame::with_seq(
            cmd_v7_2::SELECT_WORKTOP_OPTION_RSP,
            0,
            now,
            rsp,
        ));
        out
    }

    /// Clean `retcode = 0` ACK helper for UI/menu requests (`PLAYER_SET_PAUSE_REQ`, `GET_ALL_MAIL_REQ`, etc.).
    pub(crate) fn handle_simple_retcode_rsp(&self, rsp_cmd_id: u16, now: u64) -> Vec<PacketFrame> {
        vec![PacketFrame::with_seq(rsp_cmd_id, 0, now, Vec::new())]
    }

    /// Handle `SCENE_ENTITY_DROWN_REQ (1724)` (`entity_id` at field `4` in 7.2.0 live capture or `15`).
    pub(crate) fn handle_scene_entity_drown_req(
        &mut self,
        body: &[u8],
        now: u64,
    ) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let entity_id = vars
            .iter()
            .find(|(f, _)| *f == 4 || *f == 15)
            .map(|(_, v)| *v as u32)
            .unwrap_or(0);

        let mut out = Vec::new();
        if (entity_id >> 24) == 0x02 {
            let mut died_info = None;
            if let Some(m) = self.monster_states.get_mut(&entity_id) {
                if m.alive {
                    m.alive = false;
                    m.cur_hp = 0.0;
                    died_info = Some((m.group_id, m.config_id));
                }
            }
            if let Some((group_id, config_id)) = died_info {
                out.push(Self::build_life_state_change_notify(
                    entity_id,
                    entity_id,
                    2, // LIFE_DEAD
                    now,
                ));
                self.pending_monster_disappears
                    .push((entity_id, now + 1800));
                let cmds = self.scene_lua.notify_monster_die(group_id, config_id);
                if !cmds.is_empty() {
                    out.extend(self.apply_lua_world_commands(cmds, now));
                }
            }
        }

        let mut rsp = Vec::with_capacity(16);
        wire::push_varint_field(&mut rsp, 3, u64::from(entity_id));
        wire::push_varint_field(&mut rsp, 4, 0); // retcode = 0
        out.push(PacketFrame::with_seq(
            cmd_v7_2::SCENE_ENTITY_DROWN_RSP,
            0,
            now,
            rsp,
        ));
        out
    }

    /// Handle `GADGET_INTERACT_REQ (1891)` for streamed fruits, collectibles, and gatherable animals.
    pub(crate) fn handle_world_gather_interact(
        &mut self,
        entity_id: u32,
        now: u64,
    ) -> Option<Vec<PacketFrame>> {
        let now_unix = Self::now_unix_secs();
        let outcome = {
            let store_guard = self.store.as_ref().and_then(|s| s.lock().ok());
            self.world_session.on_gadget_interact(
                entity_id,
                &mut self.scene_lua,
                store_guard.as_deref(),
                self.profile.id,
                now_unix,
            )
        };
        if let Some(res) = outcome {
            let item_id = if teyvat_core::is_anemoculus_gadget(res.gadget_id) {
                107001
            } else if res.config_id >= 100_000 {
                res.config_id
            } else {
                v72_gather_table()
                    .item_for_gadget(res.gadget_id)
                    .unwrap_or(100002)
            };
            if let Some(store) = &self.store {
                if let Ok(guard) = store.lock() {
                    let existing = guard.list_inventory_items(self.profile.id).unwrap_or_default();
                    let cur = existing
                        .iter()
                        .find(|i| i.item_id == item_id)
                        .map(|i| i.count)
                        .unwrap_or(0);
                    let guid = existing
                        .iter()
                        .find(|i| i.item_id == item_id)
                        .map(|i| i.guid)
                        .unwrap_or_else(|| 30_000_000 + i64::from(item_id));
                    let _ = guard.upsert_inventory_item(
                        self.profile.id,
                        &teyvat_core::InventoryItemRecord {
                            guid,
                            item_id,
                            item_type: "MATERIAL".to_string(),
                            count: cur.saturating_add(1),
                            level: 1,
                            refinement: 1,
                            equipped_avatar_guid: None,
                            extra_json: "{}".to_string(),
                        },
                    );
                    let _ = guard.append_event_log(
                        self.profile.id,
                        now / 50,
                        &teyvat_core::CoreEventKind::ItemCollected { item_id, count: 1 },
                    );
                }
            }
            let mut out = Vec::new();
            let mut state_ntf = Vec::with_capacity(24);
            wire::push_varint_field(&mut state_ntf, 2, u64::from(entity_id));
            wire::push_varint_field(&mut state_ntf, 3, 102);
            wire::push_varint_field(&mut state_ntf, 7, 0);
            out.push(PacketFrame::with_seq(
                cmd_v7_2::GADGET_STATE_NOTIFY,
                7,
                now,
                state_ntf,
            ));
            let mut rsp = Vec::with_capacity(24);
            wire::push_varint_field(&mut rsp, 1, u64::from(res.gadget_id));
            wire::push_varint_field(&mut rsp, 4, u64::from(entity_id));
            out.push(PacketFrame::with_seq(
                cmd_v7_2::GADGET_INTERACT_RSP,
                7,
                now,
                rsp,
            ));
            out.push(Self::build_entity_disappear_notify(entity_id, now));
            if !res.lua_commands.is_empty() {
                out.extend(self.apply_lua_world_commands(res.lua_commands, now));
            }
            return Some(out);
        }
        None
    }
}

fn v72_gather_table() -> &'static teyvat_core::GatherTable {
    static TABLE: std::sync::OnceLock<teyvat_core::GatherTable> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        if let Ok(home) = std::env::var("HOME") {
            let ex = std::path::PathBuf::from(home)
                .join(".local/share/teyvat-chronicle/v7.2/resources/ExcelBinOutput");
            if let Ok(t) = teyvat_core::GatherTable::load_from_excel_dir(&ex) {
                return t;
            }
        }
        teyvat_core::GatherTable::default()
    })
}
