use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::object_world::Vec3;
use crate::CoreError;

pub mod event_type {
    pub const EVENT_NONE: u32 = 0;
    pub const EVENT_ANY_MONSTER_DIE: u32 = 1;
    pub const EVENT_ANY_GADGET_DIE: u32 = 2;
    pub const EVENT_VARIABLE_CHANGE: u32 = 3;
    pub const EVENT_ENTER_REGION: u32 = 4;
    pub const EVENT_LEAVE_REGION: u32 = 5;
    pub const EVENT_GADGET_CREATE: u32 = 6;
    pub const EVENT_GADGET_STATE_CHANGE: u32 = 7;
    pub const EVENT_MONSTER_BATTLE: u32 = 8;
    pub const EVENT_ANY_MONSTER_LIVE: u32 = 9;
    pub const EVENT_TIME_AXIS_PASS: u32 = 10;
    pub const EVENT_SELECT_OPTION: u32 = 11;
    pub const EVENT_CLIENT_EXECUTE: u32 = 12;
    pub const EVENT_TIMER_EVENT: u32 = 13;
    pub const EVENT_CHALLENGE_SUCCESS: u32 = 14;
    pub const EVENT_CHALLENGE_FAIL: u32 = 15;
    pub const EVENT_SEAL_BATTLE_BEGIN: u32 = 16;
    pub const EVENT_SEAL_BATTLE_END: u32 = 17;
    pub const EVENT_GATHER: u32 = 18;
    pub const EVENT_QUEST_FINISH: u32 = 19;
    pub const EVENT_MONSTER_TIDE_OVER: u32 = 20;
    pub const EVENT_MONSTER_TIDE_DIE: u32 = 21;
    pub const EVENT_QUEST_START: u32 = 27;
    pub const EVENT_GROUP_LOAD: u32 = 34;
    pub const EVENT_GROUP_REFRESH: u32 = 35;
}

#[derive(Debug, Clone, PartialEq)]
pub enum WorldCommand {
    SpawnSuite { group_id: u32, suite_id: u32 },
    RemoveSuite { group_id: u32, suite_id: u32 },
    RefreshGroup { group_id: u32, suite_id: u32 },
    CreateGadget { group_id: u32, config_id: u32 },
    CreateMonster { group_id: u32, config_id: u32 },
    KillEntity { group_id: u32, config_id: u32 },
    SetGadgetState { group_id: u32, config_id: u32, state: u32 },
    SetWorktopOptions { group_id: u32, config_id: u32, options: Vec<u32> },
    DelWorktopOptions { group_id: u32, config_id: u32, options: Vec<u32> },
    AddQuestProgress { param: String, progress: u32 },
    CreateTimer { group_id: u32, alias: String, delay_secs: f32 },
    ShowReminder { reminder_id: u32 },
    Log { group_id: u32, msg: String },
}

#[derive(Debug, Clone, Default)]
pub struct LuaEventData {
    pub param1: i64,
    pub param2: i64,
    pub param3: i64,
    pub source_eid: u32,
    pub source_name: String,
}

#[derive(Debug, Clone)]
pub struct LuaMonsterDef {
    pub config_id: u32,
    pub monster_id: u32,
    pub pos: Vec3,
    pub level: u16,
}

#[derive(Debug, Clone)]
pub struct LuaGadgetDef {
    pub config_id: u32,
    pub gadget_id: u32,
    pub pos: Vec3,
    pub level: u16,
    pub state: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LuaRegionShape {
    None = 0,
    Sphere = 1,
    Cubic = 2,
    Cylinder = 3,
    Polygon = 4,
}

#[derive(Debug, Clone)]
pub struct LuaRegionDef {
    pub config_id: u32,
    pub shape: LuaRegionShape,
    pub radius: f32,
    pub size: Vec3,
    pub pos: Vec3,
}

impl LuaRegionDef {
    pub fn contains(&self, p: Vec3) -> bool {
        match self.shape {
            LuaRegionShape::Sphere => {
                let dx = p.x - self.pos.x;
                let dy = p.y - self.pos.y;
                let dz = p.z - self.pos.z;
                dx * dx + dy * dy + dz * dz <= self.radius * self.radius
            }
            LuaRegionShape::Cubic => {
                let hx = self.size.x * 0.5;
                let hy = self.size.y * 0.5;
                let hz = self.size.z * 0.5;
                (p.x - self.pos.x).abs() <= hx
                    && (p.y - self.pos.y).abs() <= hy
                    && (p.z - self.pos.z).abs() <= hz
            }
            LuaRegionShape::Cylinder => {
                let dx = p.x - self.pos.x;
                let dz = p.z - self.pos.z;
                let hy = self.size.y * 0.5;
                dx * dx + dz * dz <= self.radius * self.radius && (p.y - self.pos.y).abs() <= hy
            }
            LuaRegionShape::None | LuaRegionShape::Polygon => {
                p.dist_sq_xz(self.pos) <= self.radius * self.radius
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct LuaTriggerDef {
    pub config_id: u32,
    pub name: String,
    pub event: u32,
    pub source: String,
    pub condition: String,
    pub action: String,
}

#[derive(Debug, Clone, Default)]
pub struct LuaSuiteDef {
    pub suite_id: u32,
    pub monsters: Vec<u32>,
    pub gadgets: Vec<u32>,
    pub regions: Vec<u32>,
    pub triggers: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct PendingLuaTimer {
    group_id: u32,
    alias: String,
    due_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct GroupRuntimeSnapshot {
    pub group_id: u32,
    pub scene_id: u32,
    pub active_suites: Vec<u32>,
    pub variables: HashMap<String, i64>,
    pub gadget_states: HashMap<u32, u32>,
    pub alive_monsters: HashSet<u32>,
    pub inside_regions: HashSet<u32>,
    pub monsters: HashMap<u32, LuaMonsterDef>,
    pub gadgets: HashMap<u32, LuaGadgetDef>,
    pub regions: HashMap<u32, LuaRegionDef>,
    pub triggers: HashMap<String, LuaTriggerDef>,
    pub suites: HashMap<u32, LuaSuiteDef>,
}

#[derive(Debug, Default)]
pub(crate) struct LuaRuntimeState {
    groups: HashMap<u32, GroupRuntimeSnapshot>,
    commands: Vec<WorldCommand>,
    pending_var_changes: Vec<(u32, String, i64, i64)>,
    timers: Vec<PendingLuaTimer>,
    now_ms: u64,
}

impl LuaRuntimeState {
    fn activate_suite(&mut self, group_id: u32, suite_id: u32) {
        if let Some(grp) = self.groups.get_mut(&group_id) {
            if !grp.active_suites.contains(&suite_id) {
                grp.active_suites.push(suite_id);
            }
            if let Some(suite) = grp.suites.get(&suite_id).cloned() {
                for m_cid in suite.monsters {
                    grp.alive_monsters.insert(m_cid);
                }
                for g_cid in suite.gadgets {
                    if let Some(g) = grp.gadgets.get(&g_cid) {
                        grp.gadget_states.entry(g_cid).or_insert(g.state);
                    }
                }
            }
        }
    }

    fn remove_suite(&mut self, group_id: u32, suite_id: u32) {
        if let Some(grp) = self.groups.get_mut(&group_id) {
            grp.active_suites.retain(|&s| s != suite_id);
            if let Some(suite) = grp.suites.get(&suite_id).cloned() {
                for m_cid in suite.monsters {
                    grp.alive_monsters.remove(&m_cid);
                }
            }
        }
    }
}

pub struct SceneGroupInstance {
    pub group_id: u32,
    pub scene_id: u32,
    lua: Lua,
}

impl SceneGroupInstance {
    pub(crate) fn load_from_file(
        scene_id: u32,
        group_id: u32,
        path: &Path,
        shared: Arc<Mutex<LuaRuntimeState>>,
    ) -> Result<Self, CoreError> {
        let script = fs::read_to_string(path)?;
        Self::from_str(scene_id, group_id, &script, shared)
    }

    pub(crate) fn from_str(
        scene_id: u32,
        group_id: u32,
        script: &str,
        shared: Arc<Mutex<LuaRuntimeState>>,
    ) -> Result<Self, CoreError> {
        let lua = Lua::new();
        inject_lua_constants(&lua).map_err(lua_err)?;
        register_script_lib(&lua, group_id, shared.clone()).map_err(lua_err)?;

        lua.load(script).exec().map_err(lua_err)?;

        let globals = lua.globals();
        let mut snap = GroupRuntimeSnapshot {
            group_id,
            scene_id,
            ..Default::default()
        };

        if let Ok(tbl) = globals.get::<Table>("monsters") {
            for pair in tbl.pairs::<Value, Table>() {
                if let Ok((_, row)) = pair {
                    let config_id: u32 = row.get("config_id").unwrap_or(0);
                    let monster_id: u32 = row.get("monster_id").unwrap_or(0);
                    let level: u16 = row.get("level").unwrap_or(1);
                    let pos = read_vec3(&row, "pos");
                    if config_id != 0 {
                        snap.monsters.insert(
                            config_id,
                            LuaMonsterDef {
                                config_id,
                                monster_id,
                                pos,
                                level,
                            },
                        );
                    }
                }
            }
        }

        if let Ok(tbl) = globals.get::<Table>("gadgets") {
            for pair in tbl.pairs::<Value, Table>() {
                if let Ok((_, row)) = pair {
                    let config_id: u32 = row.get("config_id").unwrap_or(0);
                    let gadget_id: u32 = row.get("gadget_id").unwrap_or(0);
                    let level: u16 = row.get("level").unwrap_or(1);
                    let state: u32 = row.get("state").unwrap_or(0);
                    let pos = read_vec3(&row, "pos");
                    if config_id != 0 {
                        snap.gadget_states.insert(config_id, state);
                        snap.gadgets.insert(
                            config_id,
                            LuaGadgetDef {
                                config_id,
                                gadget_id,
                                pos,
                                level,
                                state,
                            },
                        );
                    }
                }
            }
        }

        if let Ok(tbl) = globals.get::<Table>("regions") {
            for pair in tbl.pairs::<Value, Table>() {
                if let Ok((_, row)) = pair {
                    let config_id: u32 = row.get("config_id").unwrap_or(0);
                    let shape_u32: u32 = row.get("shape").unwrap_or(1);
                    let shape = match shape_u32 {
                        2 => LuaRegionShape::Cubic,
                        3 => LuaRegionShape::Cylinder,
                        4 => LuaRegionShape::Polygon,
                        0 => LuaRegionShape::None,
                        _ => LuaRegionShape::Sphere,
                    };
                    let radius: f32 = row.get("radius").unwrap_or(0.0);
                    let pos = read_vec3(&row, "pos");
                    let size = read_vec3(&row, "size");
                    if config_id != 0 {
                        snap.regions.insert(
                            config_id,
                            LuaRegionDef {
                                config_id,
                                shape,
                                radius,
                                size,
                                pos,
                            },
                        );
                    }
                }
            }
        }

        if let Ok(tbl) = globals.get::<Table>("triggers") {
            for pair in tbl.pairs::<Value, Table>() {
                if let Ok((_, row)) = pair {
                    let name: String = row.get("name").unwrap_or_default();
                    if !name.is_empty() {
                        snap.triggers.insert(
                            name.clone(),
                            LuaTriggerDef {
                                config_id: row.get("config_id").unwrap_or(0),
                                name,
                                event: row.get("event").unwrap_or(0),
                                source: row.get("source").unwrap_or_default(),
                                condition: row.get("condition").unwrap_or_default(),
                                action: row.get("action").unwrap_or_default(),
                            },
                        );
                    }
                }
            }
        }

        if let Ok(tbl) = globals.get::<Table>("variables") {
            for pair in tbl.pairs::<Value, Table>() {
                if let Ok((_, row)) = pair {
                    let name: String = row.get("name").unwrap_or_default();
                    let val: i64 = row.get("value").unwrap_or(0);
                    if !name.is_empty() {
                        snap.variables.insert(name, val);
                    }
                }
            }
        }

        if let Ok(tbl) = globals.get::<Table>("suites") {
            for (idx, pair) in tbl.pairs::<u32, Table>().enumerate() {
                if let Ok((suite_idx, row)) = pair {
                    let suite_id = if suite_idx == 0 {
                        (idx as u32) + 1
                    } else {
                        suite_idx
                    };
                    let suite = LuaSuiteDef {
                        suite_id,
                        monsters: read_u32_vec(&row, "monsters"),
                        gadgets: read_u32_vec(&row, "gadgets"),
                        regions: read_u32_vec(&row, "regions"),
                        triggers: read_string_vec(&row, "triggers"),
                    };
                    snap.suites.insert(suite_id, suite);
                }
            }
        }

        let init_suite: u32 = globals
            .get::<Table>("init_config")
            .ok()
            .and_then(|t| t.get::<u32>("suite").ok())
            .unwrap_or(1);

        {
            let mut st = shared.lock().expect("lua state mutex poisoned");
            st.groups.insert(group_id, snap);
            if init_suite != 0 {
                st.activate_suite(group_id, init_suite);
            }
        }

        Ok(Self {
            group_id,
            scene_id,
            lua,
        })
    }

    fn eval_trigger(
        &self,
        trig: &LuaTriggerDef,
        evt_data: &LuaEventData,
    ) -> Result<(), CoreError> {
        let globals = self.lua.globals();
        let ctx = self.lua.create_table().map_err(lua_err)?;
        ctx.set("group_id", self.group_id).map_err(lua_err)?;
        ctx.set("scene_id", self.scene_id).map_err(lua_err)?;

        let evt = self.lua.create_table().map_err(lua_err)?;
        evt.set("param1", evt_data.param1).map_err(lua_err)?;
        evt.set("param2", evt_data.param2).map_err(lua_err)?;
        evt.set("param3", evt_data.param3).map_err(lua_err)?;
        evt.set("source_eid", evt_data.source_eid).map_err(lua_err)?;
        evt.set("source_name", evt_data.source_name.as_str())
            .map_err(lua_err)?;

        if !trig.condition.is_empty() {
            if let Ok(cond_fn) = globals.get::<Function>(trig.condition.as_str()) {
                let ok: bool = cond_fn
                    .call((ctx.clone(), evt.clone()))
                    .map_err(lua_err)?;
                if !ok {
                    return Ok(());
                }
            }
        }

        if !trig.action.is_empty() {
            if let Ok(act_fn) = globals.get::<Function>(trig.action.as_str()) {
                let _: Value = act_fn.call((ctx, evt)).map_err(lua_err)?;
            }
        }
        Ok(())
    }
}

pub struct SceneLuaManager {
    resources_dir: PathBuf,
    shared: Arc<Mutex<LuaRuntimeState>>,
    instances: HashMap<u32, SceneGroupInstance>,
}

impl SceneLuaManager {
    pub fn new(resources_dir: impl Into<PathBuf>) -> Self {
        Self {
            resources_dir: resources_dir.into(),
            shared: Arc::new(Mutex::new(LuaRuntimeState::default())),
            instances: HashMap::new(),
        }
    }

    pub fn load_group(&mut self, scene_id: u32, group_id: u32) -> Result<(), CoreError> {
        if self.instances.contains_key(&group_id) {
            return Ok(());
        }
        let path = self
            .resources_dir
            .join(format!("Scripts/Scene/{scene_id}/scene{scene_id}_group{group_id}.lua"));
        let inst = SceneGroupInstance::load_from_file(
            scene_id,
            group_id,
            &path,
            self.shared.clone(),
        )?;
        self.instances.insert(group_id, inst);
        Ok(())
    }

    pub fn load_group_from_str(
        &mut self,
        scene_id: u32,
        group_id: u32,
        script: &str,
    ) -> Result<(), CoreError> {
        let inst = SceneGroupInstance::from_str(scene_id, group_id, script, self.shared.clone())?;
        self.instances.insert(group_id, inst);
        Ok(())
    }

    pub fn group_snapshot(&self, group_id: u32) -> Option<GroupRuntimeSnapshot> {
        self.shared
            .lock()
            .ok()
            .and_then(|st| st.groups.get(&group_id).cloned())
    }

    pub fn tick_player_position(
        &mut self,
        scene_id: u32,
        player_pos: Vec3,
        now_ms: u64,
    ) -> Vec<WorldCommand> {
        let mut region_events: Vec<(u32, u32, u32)> = Vec::new();
        let mut due_timers: Vec<(u32, String)> = Vec::new();

        {
            let mut st = self.shared.lock().expect("lua state mutex poisoned");
            st.now_ms = now_ms;

            for (&gid, grp) in &mut st.groups {
                if grp.scene_id != scene_id {
                    continue;
                }
                let mut active_regions = HashSet::new();
                for &sid in &grp.active_suites {
                    if let Some(suite) = grp.suites.get(&sid) {
                        for &rid in &suite.regions {
                            active_regions.insert(rid);
                        }
                    }
                }
                for rid in active_regions {
                    if let Some(reg) = grp.regions.get(&rid) {
                        let inside = reg.contains(player_pos);
                        let was_inside = grp.inside_regions.contains(&rid);
                        if inside && !was_inside {
                            grp.inside_regions.insert(rid);
                            region_events.push((gid, event_type::EVENT_ENTER_REGION, rid));
                        } else if !inside && was_inside {
                            grp.inside_regions.remove(&rid);
                            region_events.push((gid, event_type::EVENT_LEAVE_REGION, rid));
                        }
                    }
                }
            }

            let mut remaining = Vec::new();
            for t in std::mem::take(&mut st.timers) {
                if now_ms >= t.due_ms {
                    due_timers.push((t.group_id, t.alias));
                } else {
                    remaining.push(t);
                }
            }
            st.timers = remaining;
        }

        let mut all_cmds = Vec::new();
        for (gid, ev_type, rid) in region_events {
            all_cmds.extend(self.dispatch_event(
                gid,
                ev_type,
                LuaEventData {
                    param1: i64::from(rid),
                    source_eid: rid,
                    ..Default::default()
                },
            ));
        }
        for (gid, alias) in due_timers {
            all_cmds.extend(self.dispatch_event(
                gid,
                event_type::EVENT_TIMER_EVENT,
                LuaEventData {
                    source_name: alias,
                    ..Default::default()
                },
            ));
        }
        all_cmds
    }

    pub fn notify_monster_die(&mut self, group_id: u32, config_id: u32) -> Vec<WorldCommand> {
        {
            let mut st = self.shared.lock().expect("lua state mutex poisoned");
            if let Some(grp) = st.groups.get_mut(&group_id) {
                grp.alive_monsters.remove(&config_id);
            }
        }
        self.dispatch_event(
            group_id,
            event_type::EVENT_ANY_MONSTER_DIE,
            LuaEventData {
                param1: i64::from(config_id),
                source_eid: config_id,
                ..Default::default()
            },
        )
    }

    pub fn dispatch_event(
        &mut self,
        group_id: u32,
        event_type_id: u32,
        evt_data: LuaEventData,
    ) -> Vec<WorldCommand> {
        let Some(inst) = self.instances.get(&group_id) else {
            return Vec::new();
        };

        let matching_triggers: Vec<LuaTriggerDef> = {
            let st = self.shared.lock().expect("lua state mutex poisoned");
            let Some(grp) = st.groups.get(&group_id) else {
                return Vec::new();
            };
            let mut active_names = HashSet::new();
            for &sid in &grp.active_suites {
                if let Some(suite) = grp.suites.get(&sid) {
                    for name in &suite.triggers {
                        active_names.insert(name.as_str());
                    }
                }
            }
            grp.triggers
                .values()
                .filter(|t| {
                    active_names.contains(t.name.as_str())
                        && t.event == event_type_id
                        && (t.source.is_empty() || t.source == evt_data.source_name)
                })
                .cloned()
                .collect()
        };

        for trig in &matching_triggers {
            let _ = inst.eval_trigger(trig, &evt_data);
        }

        let (cmds, var_changes) = {
            let mut st = self.shared.lock().expect("lua state mutex poisoned");
            (
                std::mem::take(&mut st.commands),
                std::mem::take(&mut st.pending_var_changes),
            )
        };

        let mut all_cmds = cmds;
        for (vgid, name, new_val, old_val) in var_changes {
            all_cmds.extend(self.dispatch_event(
                vgid,
                event_type::EVENT_VARIABLE_CHANGE,
                LuaEventData {
                    param1: new_val,
                    param2: old_val,
                    source_name: name,
                    ..Default::default()
                },
            ));
        }
        all_cmds
    }
}

fn lua_err(e: mlua::Error) -> CoreError {
    CoreError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        e.to_string(),
    ))
}

fn read_vec3(tbl: &Table, key: &str) -> Vec3 {
    tbl.get::<Table>(key)
        .map(|p| Vec3::new(p.get("x").unwrap_or(0.0), p.get("y").unwrap_or(0.0), p.get("z").unwrap_or(0.0)))
        .unwrap_or_default()
}

fn read_u32_vec(tbl: &Table, key: &str) -> Vec<u32> {
    let Ok(sub) = tbl.get::<Table>(key) else {
        return Vec::new();
    };
    sub.sequence_values::<u32>().flatten().collect()
}

fn read_string_vec(tbl: &Table, key: &str) -> Vec<String> {
    let Ok(sub) = tbl.get::<Table>(key) else {
        return Vec::new();
    };
    sub.sequence_values::<String>().flatten().collect()
}

fn resolve_ctx_group_id(ctx: &Value, default_gid: u32) -> u32 {
    if let Value::Table(t) = ctx {
        if let Ok(g) = t.get::<u32>("group_id") {
            if g != 0 {
                return g;
            }
        }
    }
    default_gid
}

fn inject_lua_constants(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();

    let gadget_state = lua.create_table()?;
    for (k, v) in [
        ("Default", 0u32),
        ("Gatherable", 1),
        ("ChestLocked", 101),
        ("ChestOpened", 102),
        ("ChestTrap", 103),
        ("ChestBramble", 104),
        ("ChestFrozen", 105),
        ("GearStart", 201),
        ("GearStop", 202),
        ("GearAction1", 203),
        ("GearAction2", 204),
        ("CrystalShell", 901),
    ] {
        gadget_state.set(k, v)?;
    }
    globals.set("GadgetState", gadget_state)?;

    let region_shape = lua.create_table()?;
    for (k, v) in [
        ("NONE", 0u32),
        ("SPHERE", 1),
        ("CUBIC", 2),
        ("CYLINDER", 3),
        ("POLYGON", 4),
    ] {
        region_shape.set(k, v)?;
    }
    globals.set("RegionShape", region_shape)?;

    let ev_type = lua.create_table()?;
    for (k, v) in [
        ("EVENT_NONE", event_type::EVENT_NONE),
        ("EVENT_ANY_MONSTER_DIE", event_type::EVENT_ANY_MONSTER_DIE),
        ("EVENT_ANY_GADGET_DIE", event_type::EVENT_ANY_GADGET_DIE),
        ("EVENT_VARIABLE_CHANGE", event_type::EVENT_VARIABLE_CHANGE),
        ("EVENT_ENTER_REGION", event_type::EVENT_ENTER_REGION),
        ("EVENT_LEAVE_REGION", event_type::EVENT_LEAVE_REGION),
        ("EVENT_GADGET_CREATE", event_type::EVENT_GADGET_CREATE),
        ("EVENT_GADGET_STATE_CHANGE", event_type::EVENT_GADGET_STATE_CHANGE),
        ("EVENT_MONSTER_BATTLE", event_type::EVENT_MONSTER_BATTLE),
        ("EVENT_ANY_MONSTER_LIVE", event_type::EVENT_ANY_MONSTER_LIVE),
        ("EVENT_TIME_AXIS_PASS", event_type::EVENT_TIME_AXIS_PASS),
        ("EVENT_SELECT_OPTION", event_type::EVENT_SELECT_OPTION),
        ("EVENT_CLIENT_EXECUTE", event_type::EVENT_CLIENT_EXECUTE),
        ("EVENT_TIMER_EVENT", event_type::EVENT_TIMER_EVENT),
        ("EVENT_CHALLENGE_SUCCESS", event_type::EVENT_CHALLENGE_SUCCESS),
        ("EVENT_CHALLENGE_FAIL", event_type::EVENT_CHALLENGE_FAIL),
        ("EVENT_SEAL_BATTLE_BEGIN", event_type::EVENT_SEAL_BATTLE_BEGIN),
        ("EVENT_SEAL_BATTLE_END", event_type::EVENT_SEAL_BATTLE_END),
        ("EVENT_GATHER", event_type::EVENT_GATHER),
        ("EVENT_QUEST_FINISH", event_type::EVENT_QUEST_FINISH),
        ("EVENT_MONSTER_TIDE_OVER", event_type::EVENT_MONSTER_TIDE_OVER),
        ("EVENT_MONSTER_TIDE_DIE", event_type::EVENT_MONSTER_TIDE_DIE),
        ("EVENT_QUEST_START", event_type::EVENT_QUEST_START),
        ("EVENT_GROUP_LOAD", event_type::EVENT_GROUP_LOAD),
        ("EVENT_GROUP_REFRESH", event_type::EVENT_GROUP_REFRESH),
    ] {
        ev_type.set(k, v)?;
    }
    globals.set("EventType", ev_type)?;

    let entity_type = lua.create_table()?;
    for (k, v) in [
        ("NONE", 0u32),
        ("AVATAR", 1),
        ("MONSTER", 2),
        ("NPC", 3),
        ("GADGET", 4),
        ("REGION", 5),
    ] {
        entity_type.set(k, v)?;
    }
    globals.set("EntityType", entity_type)?;

    Ok(())
}

fn register_script_lib(
    lua: &Lua,
    default_gid: u32,
    shared: Arc<Mutex<LuaRuntimeState>>,
) -> mlua::Result<()> {
    let lib = lua.create_table()?;

    // 1. PrintContextLog(context, msg)
    {
        let st = shared.clone();
        lib.set(
            "PrintContextLog",
            lua.create_function(move |_, (ctx, msg): (Value, String)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::Log { group_id: gid, msg });
                Ok(0i32)
            })?,
        )?;
    }

    // 2. GetGroupMonsterCount / GetGroupMonsterCountByGroupId
    {
        let st = shared.clone();
        lib.set(
            "GetGroupMonsterCount",
            lua.create_function(move |_, ctx: Value| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let count = st
                    .lock()
                    .expect("lua state mutex poisoned")
                    .groups
                    .get(&gid)
                    .map(|g| g.alive_monsters.len() as i64)
                    .unwrap_or(0);
                Ok(count)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "GetGroupMonsterCountByGroupId",
            lua.create_function(move |_, (_ctx, gid): (Value, u32)| {
                let count = st
                    .lock()
                    .expect("lua state mutex poisoned")
                    .groups
                    .get(&gid)
                    .map(|g| g.alive_monsters.len() as i64)
                    .unwrap_or(0);
                Ok(count)
            })?,
        )?;
    }

    // 3. GetGroupVariableValue / GetGroupVariableValueByGroup
    {
        let st = shared.clone();
        lib.set(
            "GetGroupVariableValue",
            lua.create_function(move |_, (ctx, name): (Value, String)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let val = st
                    .lock()
                    .expect("lua state mutex poisoned")
                    .groups
                    .get(&gid)
                    .and_then(|g| g.variables.get(&name).copied())
                    .unwrap_or(0);
                Ok(val)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "GetGroupVariableValueByGroup",
            lua.create_function(move |_, (_ctx, name, gid): (Value, String, u32)| {
                let val = st
                    .lock()
                    .expect("lua state mutex poisoned")
                    .groups
                    .get(&gid)
                    .and_then(|g| g.variables.get(&name).copied())
                    .unwrap_or(0);
                Ok(val)
            })?,
        )?;
    }

    // 4. SetGroupVariableValue / SetGroupVariableValueByGroup
    {
        let st = shared.clone();
        lib.set(
            "SetGroupVariableValue",
            lua.create_function(move |_, (ctx, name, val): (Value, String, i64)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    let old = grp.variables.insert(name.clone(), val).unwrap_or(0);
                    if old != val {
                        guard.pending_var_changes.push((gid, name, val, old));
                    }
                    return Ok(0i32);
                }
                Ok(-1i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "SetGroupVariableValueByGroup",
            lua.create_function(move |_, (_ctx, name, val, gid): (Value, String, i64, u32)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    let old = grp.variables.insert(name.clone(), val).unwrap_or(0);
                    if old != val {
                        guard.pending_var_changes.push((gid, name, val, old));
                    }
                    return Ok(0i32);
                }
                Ok(-1i32)
            })?,
        )?;
    }

    // 5. ChangeGroupVariableValue / ChangeGroupVariableValueByGroup
    {
        let st = shared.clone();
        lib.set(
            "ChangeGroupVariableValue",
            lua.create_function(move |_, (ctx, name, delta): (Value, String, i64)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    let old = grp.variables.get(&name).copied().unwrap_or(0);
                    let new_val = old + delta;
                    grp.variables.insert(name.clone(), new_val);
                    if old != new_val {
                        guard.pending_var_changes.push((gid, name, new_val, old));
                    }
                    return Ok(0i32);
                }
                Ok(-1i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "ChangeGroupVariableValueByGroup",
            lua.create_function(move |_, (_ctx, name, delta, gid): (Value, String, i64, u32)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    let old = grp.variables.get(&name).copied().unwrap_or(0);
                    let new_val = old + delta;
                    grp.variables.insert(name.clone(), new_val);
                    if old != new_val {
                        guard.pending_var_changes.push((gid, name, new_val, old));
                    }
                    return Ok(0i32);
                }
                Ok(-1i32)
            })?,
        )?;
    }

    // 6. SetGadgetStateByConfigId / SetGroupGadgetStateByConfigId / ChangeGroupGadget
    {
        let st = shared.clone();
        lib.set(
            "SetGadgetStateByConfigId",
            lua.create_function(move |_, (ctx, config_id, state): (Value, u32, u32)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    grp.gadget_states.insert(config_id, state);
                }
                guard.commands.push(WorldCommand::SetGadgetState {
                    group_id: gid,
                    config_id,
                    state,
                });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "SetGroupGadgetStateByConfigId",
            lua.create_function(move |_, (_ctx, gid, config_id, state): (Value, u32, u32, u32)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    grp.gadget_states.insert(config_id, state);
                }
                guard.commands.push(WorldCommand::SetGadgetState {
                    group_id: gid,
                    config_id,
                    state,
                });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "ChangeGroupGadget",
            lua.create_function(move |_, (ctx, args): (Value, Table)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let config_id: u32 = args.get("config_id").unwrap_or(0);
                let state: u32 = args.get("state").unwrap_or(0);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    grp.gadget_states.insert(config_id, state);
                }
                guard.commands.push(WorldCommand::SetGadgetState {
                    group_id: gid,
                    config_id,
                    state,
                });
                Ok(0i32)
            })?,
        )?;
    }

    // 7. GetGadgetStateByConfigId
    {
        let st = shared.clone();
        lib.set(
            "GetGadgetStateByConfigId",
            lua.create_function(move |_, (_ctx, gid, config_id): (Value, u32, u32)| {
                let state = st
                    .lock()
                    .expect("lua state mutex poisoned")
                    .groups
                    .get(&gid)
                    .and_then(|g| g.gadget_states.get(&config_id).copied())
                    .unwrap_or(0);
                Ok(state)
            })?,
        )?;
    }

    // 8-10. AddExtraGroupSuite / RemoveExtraGroupSuite / RefreshGroup
    {
        let st = shared.clone();
        lib.set(
            "AddExtraGroupSuite",
            lua.create_function(move |_, (_ctx, gid, suite_id): (Value, u32, u32)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                guard.activate_suite(gid, suite_id);
                guard.commands.push(WorldCommand::SpawnSuite {
                    group_id: gid,
                    suite_id,
                });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "RemoveExtraGroupSuite",
            lua.create_function(move |_, (_ctx, gid, suite_id): (Value, u32, u32)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                guard.remove_suite(gid, suite_id);
                guard.commands.push(WorldCommand::RemoveSuite {
                    group_id: gid,
                    suite_id,
                });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "RefreshGroup",
            lua.create_function(move |_, (ctx, args): (Value, Table)| {
                let gid: u32 = args
                    .get("group_id")
                    .unwrap_or_else(|_| resolve_ctx_group_id(&ctx, default_gid));
                let suite_id: u32 = args.get("suite").unwrap_or(1);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                guard.activate_suite(gid, suite_id);
                guard.commands.push(WorldCommand::RefreshGroup {
                    group_id: gid,
                    suite_id,
                });
                Ok(0i32)
            })?,
        )?;
    }

    // 11. CreateGadget / CreateMonster
    {
        let st = shared.clone();
        lib.set(
            "CreateGadget",
            lua.create_function(move |_, (ctx, args): (Value, Table)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let config_id: u32 = args.get("config_id").unwrap_or(0);
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::CreateGadget {
                        group_id: gid,
                        config_id,
                    });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "CreateMonster",
            lua.create_function(move |_, (ctx, args): (Value, Table)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let config_id: u32 = args.get("config_id").unwrap_or(0);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    grp.alive_monsters.insert(config_id);
                }
                guard.commands.push(WorldCommand::CreateMonster {
                    group_id: gid,
                    config_id,
                });
                Ok(0i32)
            })?,
        )?;
    }

    // 12. KillEntityByConfigId
    {
        let st = shared.clone();
        lib.set(
            "KillEntityByConfigId",
            lua.create_function(move |_, (ctx, args): (Value, Table)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let config_id: u32 = args.get("config_id").unwrap_or(0);
                let mut guard = st.lock().expect("lua state mutex poisoned");
                if let Some(grp) = guard.groups.get_mut(&gid) {
                    grp.alive_monsters.remove(&config_id);
                }
                guard.commands.push(WorldCommand::KillEntity {
                    group_id: gid,
                    config_id,
                });
                Ok(0i32)
            })?,
        )?;
    }

    // 13. SetWorktopOptionsByGroupId / DelWorktopOptionByGroupId
    {
        let st = shared.clone();
        lib.set(
            "SetWorktopOptionsByGroupId",
            lua.create_function(move |_, (_ctx, gid, config_id, opts): (Value, u32, u32, Table)| {
                let options: Vec<u32> = opts.sequence_values::<u32>().flatten().collect();
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::SetWorktopOptions {
                        group_id: gid,
                        config_id,
                        options,
                    });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "DelWorktopOptionByGroupId",
            lua.create_function(move |_, (_ctx, gid, config_id, opts): (Value, u32, u32, Table)| {
                let options: Vec<u32> = opts.sequence_values::<u32>().flatten().collect();
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::DelWorktopOptions {
                        group_id: gid,
                        config_id,
                        options,
                    });
                Ok(0i32)
            })?,
        )?;
    }

    // 14. GetRegionEntityCount
    {
        let st = shared.clone();
        lib.set(
            "GetRegionEntityCount",
            lua.create_function(move |_, (ctx, args): (Value, Table)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                let region_eid: u32 = args.get("region_eid").unwrap_or(0);
                let entity_type: u32 = args.get("entity_type").unwrap_or(1);
                let guard = st.lock().expect("lua state mutex poisoned");
                let count = if entity_type == 1 {
                    guard
                        .groups
                        .get(&gid)
                        .map(|g| if g.inside_regions.contains(&region_eid) { 1 } else { 0 })
                        .unwrap_or(0)
                } else {
                    0
                };
                Ok(count)
            })?,
        )?;
    }

    // 15. CreateGroupTimerEvent / CancelGroupTimerEvent
    {
        let st = shared.clone();
        lib.set(
            "CreateGroupTimerEvent",
            lua.create_function(move |_, (_ctx, gid, alias, delay): (Value, u32, String, f32)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                let due_ms = guard.now_ms.saturating_add((delay.max(0.0) * 1000.0) as u64);
                guard.timers.push(PendingLuaTimer {
                    group_id: gid,
                    alias: alias.clone(),
                    due_ms,
                });
                guard.commands.push(WorldCommand::CreateTimer {
                    group_id: gid,
                    alias,
                    delay_secs: delay,
                });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "CancelGroupTimerEvent",
            lua.create_function(move |_, (_ctx, gid, alias): (Value, u32, String)| {
                let mut guard = st.lock().expect("lua state mutex poisoned");
                guard
                    .timers
                    .retain(|t| !(t.group_id == gid && t.alias == alias));
                Ok(0i32)
            })?,
        )?;
    }

    // 16. AddQuestProgress
    {
        let st = shared.clone();
        lib.set(
            "AddQuestProgress",
            lua.create_function(move |_, (_ctx, param): (Value, String)| {
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::AddQuestProgress { param, progress: 1 });
                Ok(0i32)
            })?,
        )?;
    }

    // 17. MarkPlayerAction
    {
        let st = shared.clone();
        lib.set(
            "MarkPlayerAction",
            lua.create_function(move |_, (ctx, p1, p2, p3): (Value, i64, i64, i64)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::Log {
                        group_id: gid,
                        msg: format!("MarkPlayerAction({p1}, {p2}, {p3})"),
                    });
                Ok(0i32)
            })?,
        )?;
    }

    // 18. ShowReminder
    {
        let st = shared.clone();
        lib.set(
            "ShowReminder",
            lua.create_function(move |_, (_ctx, reminder_id): (Value, u32)| {
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::ShowReminder { reminder_id });
                Ok(0i32)
            })?,
        )?;
    }

    // 19. UnlockForce / LockForce
    {
        let st = shared.clone();
        lib.set(
            "UnlockForce",
            lua.create_function(move |_, (ctx, force_id): (Value, u32)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::Log {
                        group_id: gid,
                        msg: format!("UnlockForce({force_id})"),
                    });
                Ok(0i32)
            })?,
        )?;
    }
    {
        let st = shared.clone();
        lib.set(
            "LockForce",
            lua.create_function(move |_, (ctx, force_id): (Value, u32)| {
                let gid = resolve_ctx_group_id(&ctx, default_gid);
                st.lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::Log {
                        group_id: gid,
                        msg: format!("LockForce({force_id})"),
                    });
                Ok(0i32)
            })?,
        )?;
    }

    // 20. Fallback __index metamethod for any unimplemented ScriptLib.* calls
    let mt = lua.create_table()?;
    let st_fallback = shared.clone();
    mt.set(
        "__index",
        lua.create_function(move |lua_inner, (_tbl, key): (Table, String)| {
            let st_fn = st_fallback.clone();
            lua_inner.create_function(move |_, args: MultiValue| {
                let _ = args;
                st_fn
                    .lock()
                    .expect("lua state mutex poisoned")
                    .commands
                    .push(WorldCommand::Log {
                        group_id: default_gid,
                        msg: format!("ScriptLib.{key} (stubbed no-op)"),
                    });
                Ok(0i32)
            })
        })?,
    )?;
    lib.set_metatable(Some(mt));

    lua.globals().set("ScriptLib", lib)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_resources_dir() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources")
    }

    #[test]
    fn test_lua_runtime_loads_group_133003429_and_triggers_slime_region() {
        let res_dir = local_resources_dir();
        if !res_dir.join("Scripts/Scene/3/scene3_group133003429.lua").is_file() {
            return;
        }
        let mut mgr = SceneLuaManager::new(&res_dir);
        mgr.load_group(3, 133003429).unwrap();

        // Activate suite 1 (which contains region 429001 and monster 1430)
        {
            let mut st = mgr.shared.lock().unwrap();
            st.activate_suite(133003429, 1);
        }

        // Player enters region 429001 at (2680.631, 197.245, -1637.909)
        let cmds = mgr.tick_player_position(3, Vec3::new(2680.6, 197.2, -1637.9), 1_000);
        // Should run cleanly without Lua errors; monster die creates timer event
        let _ = cmds;

        let die_cmds = mgr.notify_monster_die(133003429, 1430);
        assert!(die_cmds.iter().any(|c| matches!(
            c,
            WorldCommand::CreateTimer {
                group_id: 133003429,
                alias,
                ..
            } if alias == "camera"
        )));
    }

    #[test]
    fn test_lua_runtime_locked_chest_group_133003027() {
        let res_dir = local_resources_dir();
        if !res_dir.join("Scripts/Scene/3/scene3_group133003027.lua").is_file() {
            return;
        }
        let mut mgr = SceneLuaManager::new(&res_dir);
        mgr.load_group(3, 133003027).unwrap();

        // Enter region 156 at (2569.698, 211.362, -1248.441) -> spawns slimes 761 & 762 and locks chest 1353
        let enter_cmds = mgr.tick_player_position(3, Vec3::new(2569.7, 211.36, -1248.44), 1_000);
        assert!(enter_cmds.iter().any(|c| matches!(
            c,
            WorldCommand::CreateMonster {
                group_id: 133003027,
                config_id: 761
            }
        )));
        assert!(enter_cmds.iter().any(|c| matches!(
            c,
            WorldCommand::CreateMonster {
                group_id: 133003027,
                config_id: 762
            }
        )));

        // Kill first slime (761) -> 762 still alive, chest stays locked
        let k1 = mgr.notify_monster_die(133003027, 761);
        assert!(!k1.iter().any(|c| matches!(
            c,
            WorldCommand::SetGadgetState {
                group_id: 133003027,
                config_id: 1353,
                state: 0
            }
        )));

        // Kill second slime (762) -> GetGroupMonsterCount == 0 -> chest 1353 unlocked (state = 0)
        let k2 = mgr.notify_monster_die(133003027, 762);
        assert!(k2.iter().any(|c| matches!(
            c,
            WorldCommand::SetGadgetState {
                group_id: 133003027,
                config_id: 1353,
                state: 0
            }
        )));
    }
}
