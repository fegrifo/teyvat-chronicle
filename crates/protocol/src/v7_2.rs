use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crypto::{exchange_token_seed_rsa, resolve_or_init_keys_dir};
use crate::packet::{cmd_v7_2, PacketFrame};
use crate::v4_0::wire;
use crate::{LiveWorldSnapshot, NearbyObjectSnapshot, LIVE_WORLD_STATE};
use teyvat_core::{
    calculate_physical_damage, is_valid_player_hit_target, load_scene_groups_from_dir,
    AvatarRecord, CampaignProfile, CampaignStore, GameRules, MonsterDatabase, ObjectWorld,
    PlayerRuntimeObject, QuestEventInput, QuestFinishEffect, QuestOrchestrator, QuestStageStatus,
    RealQuestEngine, SceneGrid, SceneLuaManager, TimelinePhase, Vec3, WorldCommand,
    WorldObjectKind,
};

pub(crate) const STARTER_AVATAR_ENTITY_ID: u32 = (0x01 << 27) | 3;
pub(crate) const STARTER_WEAPON_ENTITY_ID: u32 = (0x06 << 27) | 4;
const TEAM_ENTITY_ID: u32 = (0x09 << 27) | 2;
const MP_LEVEL_ENTITY_ID: u32 = (0x0B << 27) | 1;
pub(crate) const STARTER_AVATAR_GUID: u64 = 0x0100_0000_0000_0001;
pub(crate) const AMBER_AVATAR_ID: u32 = 10000021;
pub(crate) const AMBER_AVATAR_GUID: u64 = 0x0100_0000_0000_0021;
pub(crate) const AMBER_AVATAR_ENTITY_ID: u32 = (0x01 << 27) | 21;
const STARTER_WEAPON_GUID: u64 = 0x0200_0000_0000_0001;
const STARTER_BOW_GUID: u64 = 0x0200_0000_0000_1501;
const STARTER_WEAPON_ITEM_ID: u32 = 11101;
const STARTER_BOW_ITEM_ID: u32 = 15101;
const BEACH_CHEST_ENTITY_ID: u32 = (0x04 << 27) | 1001;
const BEACH_CHEST_GADGET_ID: u32 = 70211121;
const BEACH_CHEST_POS: (f32, f32, f32) = (2740.35, 194.51, -1720.01);
const FESTERING_DESIRE_ID: u32 = 11413;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WeaponKind {
    SwordOneHand,
    Claymore,
    Polearm,
    Bow,
    Catalyst,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OwnedEquipItem {
    pub guid: u64,
    pub item_id: u32,
    /// `6` = weapon, `1..=5` = artifact slot (4=flower, 2=plume, etc.).
    pub equip_slot: u32,
    pub weapon_kind: Option<WeaponKind>,
}

const V72_SAVE_MAGIC: &[u8; 4] = b"TCDS";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct V72WorldSaveDat {
    version: u16,
    uid: u64,
    player_name: String,
    chosen_avatar_id: Option<u32>,
    scene_id: u32,
    pos: [f32; 3],
    stamina: u32,
    unlocked_points: Vec<u32>,
    beach_chest_opened: bool,
    amber_unlocked: bool,
    equipped_weapon: (u64, u32),
    equipped_reliquaries: std::collections::HashMap<u32, (u64, u32)>,
    owned_equips: Vec<OwnedEquipItem>,
    quest_stages: Vec<teyvat_core::QuestEventTrigger>,
    #[serde(default)]
    unlocked_resonances: Vec<String>,
    #[serde(default = "default_avatar_level_one")]
    avatar_level: u16,
    #[serde(default)]
    avatar_exp: u32,
    #[serde(default)]
    has_glider: bool,
    #[serde(default)]
    opened_chests: std::collections::HashMap<u64, u64>,
    #[serde(default)]
    real_quest_states: std::collections::HashMap<u32, u8>,
}

fn default_avatar_level_one() -> u16 {
    1
}

fn resolve_v72_save_path(uid: u64) -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(
        PathBuf::from(home)
            .join(".local/share/teyvat-chronicle")
            .join(format!("v72_save_{uid}.dat")),
    )
}

fn ability_hash(s: &str) -> u32 {
    let mut h: i32 = 0;
    for b in s.bytes() {
        h = h.wrapping_mul(131).wrapping_add(i32::from(b));
    }
    h as u32
}

fn build_ability_control_block_from(names: &[&str]) -> Vec<u8> {
    let default_hash = ability_hash("Default");
    let mut block = Vec::with_capacity(names.len() * 20);
    for (idx, name) in names.iter().enumerate() {
        let mut embryo = Vec::with_capacity(20);
        wire::push_varint_field(&mut embryo, 1, (idx + 1) as u64);
        wire::push_fixed32_field(&mut embryo, 2, ability_hash(name));
        wire::push_fixed32_field(&mut embryo, 3, default_hash);
        wire::push_bytes_field(&mut block, 1, &embryo);
    }
    block
}

fn build_ability_control_block(avatar_id: u32) -> Vec<u8> {
    let mut names: Vec<&str> = vec![
        "Avatar_DefaultAbility_VisionReplaceDieInvincible",
        "Avatar_DefaultAbility_AvartarInShaderChange",
        "Avatar_SprintBS_Invincible",
        "Avatar_Freeze_Duration_Reducer",
        "Avatar_Attack_ReviveEnergy",
        "Avatar_Component_Initializer",
        "Avatar_FallAnthem_Achievement_Listener",
        "GrapplingHookSkill_Ability",
        "Avatar_PlayerBoy_DiveStamina_Reduction",
        "Ability_Avatar_Dive_SealEcho",
        "Absorb_SealEcho_Bullet_01",
        "Absorb_SealEcho_Bullet_02",
        "Ability_Avatar_Dive_CrabShield",
        "ActivityAbility_Absorb_Shoot",
        "SceneAbility_DiveVolume",
        "Avatar_PlayerGirl_DiveStamina_Reduction",
        "Ability_Avatar_Dive_Team",
        "Avatar_Absorb_TrackingMissile",
        "Avatar_Absorb_SwordFishSlash",
        "TeamAbility_Natsaurus_Transfer_Vehicle_Skill",
        "DynamicAbility_NightsoulBlessing",
        "TeamAbility_Natsaurus_Vehicle_State_Listener",
        "DynamicAbility_ArcLight_Predicate",
        "DynamicAbility_CommonArcLight_Invincible_V5_0",
    ];
    if avatar_id == 10000007 {
        names.extend_from_slice(&[
            "Avatar_PlayerGirl_NormalAttack_DamageHandler",
            "Avatar_Player_FlyingBomber",
            "Avatar_Player_CamCtrl",
            "Avatar_PlayerGirl_FallingAnthem",
            "Avatar_Girl_Sword_PlayerGirl_AniEvent_Camera",
            "Avatar_PlayerGirl_ExtraAttack_Wind",
            "Avatar_Player_UziExplode_Mix",
            "Avatar_Player_UziExplode",
            "Avatar_Player_UziExplode_Strike_01",
            "Avatar_Player_UziExplode_Strike_02",
            "Avatar_Player_WindBreathe",
            "Avatar_Player_WindBreathe_CameraController",
            "Avatar_Player_Wind_Arashi",
        ]);
    } else {
        names.extend_from_slice(&[
            "Avatar_PlayerBoy_NormalAttack_DamageHandler",
            "Avatar_Player_FlyingBomber",
            "Avatar_Player_CamCtrl",
            "Avatar_PlayerBoy_FallingAnthem",
            "Avatar_Boy_Sword_PlayerBoy_AniEvent_Camera",
            "Avatar_PlayerBoy_ExtraAttack_Wind",
            "Avatar_Player_UziExplode_Mix",
            "Avatar_Player_UziExplode",
            "Avatar_Player_UziExplode_Strike_01",
            "Avatar_Player_UziExplode_Strike_02",
            "Avatar_Player_WindBreathe",
            "Avatar_Player_WindBreathe_CameraController",
            "Avatar_Player_Wind_Arashi",
        ]);
    }
    build_ability_control_block_from(&names)
}

fn build_team_ability_control_block() -> Vec<u8> {
    build_ability_control_block_from(&[
        "Ability_Avatar_Dive_Team",
        "TeamAbility_MoonPhase",
        "TeamAbility_Natsaurus_Transfer_Vehicle_Skill",
        "TeamAbility_Natsaurus_Vehicle_State_Listener",
        "DynamicAbility_ArcLight_Predicate",
        "DynamicAbility_CommonArcLight_Invincible_V5_0",
        "DynamicAbility_ArcLight_Wathcer",
        "SceneObj_Area_Nt_Property_Prop_YouLieDragon_Collision_DynamicAbility",
        "TeamAbility_Natsaurus_Preload_Drillhead",
        "TeamAbility_Natsaurus_Preload_Hookwalker",
        "TeamAbility_Natsaurus_Preload_Mosasaurus",
        "TeamAbility_Natsaurus_Hookwalker_ElementalArt_TriggerBullet",
        "TeamAbility_Natsaurus_Hookwalker_ElementalArt_TriggerBullet_01",
    ])
}

fn build_open_state_update_notify(now: u64) -> PacketFrame {
    let mut open_state = Vec::with_capacity(128);
    // Only enable OpenStates with defaultState = true at login so Inventory/System tutorials
    // do not hijack the Prologue movement tutorial on the beach.
    for id in [3u32, 4, 5, 6, 7, 9, 10, 11, 12, 27, 29] {
        wire::push_map_u32_u32(&mut open_state, 15, id, 1);
    }
    PacketFrame::with_seq(cmd_v7_2::OPEN_STATE_UPDATE_NOTIFY, 2, now, open_state)
}

fn build_quest_list_notify(now: u64) -> PacketFrame {
    let sec = now / 1000;
    let mut quest = Vec::with_capacity(64);
    wire::push_varint_field(&mut quest, 1, 35104); // quest_id
    wire::push_varint_field(&mut quest, 2, 2); // QUEST_STATE_UNFINISHED
    wire::push_varint_field(&mut quest, 4, sec); // start_time
    wire::push_varint_field(&mut quest, 6, 351); // parent_quest_id
    wire::push_varint_field(&mut quest, 7, 35104); // quest_config_id
    wire::push_varint_field(&mut quest, 9, sec); // accept_time
    let mut body = Vec::with_capacity(72);
    wire::push_bytes_field(&mut body, 7, &quest);
    PacketFrame::with_seq(cmd_v7_2::QUEST_LIST_NOTIFY, 2, now, body)
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1_700_000_000_000)
}

/// Decoded `GetPlayerTokenReq` fields verified against 7.2.0 `GetPlayerTokenReq.proto`.
#[derive(Debug, Clone, Default)]
pub struct TokenReq72 {
    pub account_token: String,
    pub account_uid: String,
    pub client_rand_key: String,
    pub key_id: u32,
}

impl TokenReq72 {
    pub fn decode(data: &[u8]) -> Self {
        let mut out = Self::default();
        for (field, bytes) in wire::read_bytes_fields(data) {
            match field {
                2 => out.account_token = String::from_utf8_lossy(&bytes).into_owned(),
                9 => out.account_uid = String::from_utf8_lossy(&bytes).into_owned(),
                623 => out.client_rand_key = String::from_utf8_lossy(&bytes).into_owned(),
                _ => {}
            }
        }
        for (field, val) in wire::read_varint_fields(data) {
            if field == 1184 {
                out.key_id = val as u32;
            }
        }
        out
    }
}

/// Stateful 7.2.0 game session backed by `CampaignStore` (SQLite WAL, zero Miliastra).
#[derive(Debug, Clone)]
pub struct MonsterRuntimeState {
    pub monster_id: u32,
    pub group_id: u32,
    pub config_id: u32,
    pub level: u32,
    pub pos: Vec3,
    pub born_pos: Vec3,
    pub cur_hp: f32,
    pub max_hp: f32,
    pub atk: f32,
    pub physical_res: f32,
    pub alive: bool,
    pub aggro: bool,
    pub last_attack_ms: u64,
    pub auras: teyvat_core::AuraSet,
}

pub struct V72Session {
    pub profile: CampaignProfile,
    pub store: Option<Arc<Mutex<CampaignStore>>>,
    pub keys_dir: Option<PathBuf>,
    pub server_seed: u64,
    pub scene_id: u32,
    pub enter_scene_token: u32,
    pub authenticated: bool,
    pub logged_in: bool,
    pub scene_ready: bool,
    pub chosen_avatar_id: Option<u32>,
    pub unlocked_points: Vec<u32>,
    pub unlocked_resonances: Vec<String>,
    pub avatar_level: u16,
    pub avatar_exp: u32,
    pub has_glider: bool,
    pub beach_chest_opened: bool,
    pub opened_chests: std::collections::HashMap<u64, u64>,
    pub pending_chest_disappear_at: Option<u64>,
    pub spawned_world_chests: std::collections::HashSet<u64>,
    pub world_chest_entities: std::collections::HashMap<u32, (u64, u32, u16, Option<u64>)>,
    pub next_world_chest_entity_id: u32,
    pub pending_world_chest_disappears: Vec<(u32, u64)>,
    pub amber_unlocked: bool,
    pub in_locked_dialogue: bool,
    pub equipped_weapon: (u64, u32),
    pub equipped_reliquaries: std::collections::HashMap<u32, (u64, u32)>,
    pub owned_equips: Vec<OwnedEquipItem>,
    pub object_world: ObjectWorld,
    pub world_session: teyvat_core::WorldSession,
    pub last_stream_pos: Option<Vec3>,
    pub last_safe_pos: Option<Vec3>,
    pub air_peak_y: Option<f32>,
    pub scene_lua: SceneLuaManager,
    pub spawned_lua_entities: std::collections::HashSet<(u32, u32)>,
    pub lua_entity_ids: std::collections::HashMap<(u32, u32), u32>,
    pub monster_states: std::collections::HashMap<u32, MonsterRuntimeState>,
    pub focused_monster_entity_id: Option<u32>,
    pub hit_combo_index: usize,
    pub last_skill_id: Option<u32>,
    pub pending_monster_disappears: Vec<(u32, u64)>,
    pub cached_landing_speed: f32,
    pub cached_landing_time_ms: u64,
    pub monitor_landing_event: bool,
    pub quest_orchestrator: QuestOrchestrator,
    pub real_quest_engine: RealQuestEngine,
    pub save_path: Option<PathBuf>,
    pub recent_rx: Vec<u16>,
    pub combat_telemetry: Vec<String>,
}

pub(crate) static SCENE_3_GRID: std::sync::OnceLock<SceneGrid> = std::sync::OnceLock::new();
static SCENE_3_LOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MONSTER_DB: std::sync::OnceLock<MonsterDatabase> = std::sync::OnceLock::new();

pub(crate) fn v72_monster_db() -> &'static MonsterDatabase {
    MONSTER_DB.get_or_init(|| {
        if let Ok(home) = std::env::var("HOME") {
            let excel_dir =
                PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources/ExcelBinOutput");
            if excel_dir.is_dir() {
                if let Ok(db) = MonsterDatabase::load_from_excel_dir(&excel_dir) {
                    return db;
                }
            }
        }
        MonsterDatabase::default()
    })
}

fn ensure_scene3_grid_async() {
    if SCENE_3_GRID.get().is_some() {
        return;
    }
    if SCENE_3_LOADING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        if let Ok(home) = std::env::var("HOME") {
            let res_dir = PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources");
            let spawns_json = res_dir.join("Spawns/Spawns.json");
            let gadgets_json = res_dir.join("Spawns/GadgetSpawns.json");
            if spawns_json.is_file() || gadgets_json.is_file() {
                if let Ok(grid) = SceneGrid::from_spawn_json_files(3, &spawns_json, &gadgets_json) {
                    if !grid.is_empty() {
                        let _ = SCENE_3_GRID.set(grid);
                        return;
                    }
                }
            }
            let scripts_dir = res_dir.join("Scripts/Scene/3");
            if scripts_dir.is_dir() {
                if let Ok(groups) = load_scene_groups_from_dir(&scripts_dir, &[], None) {
                    let _ = SCENE_3_GRID.set(SceneGrid::from_groups(3, &groups));
                }
            }
        }
    });
}

fn init_v72_scene_lua() -> SceneLuaManager {
    let res_dir = std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".local/share/teyvat-chronicle/v7.2/resources"))
        .unwrap_or_else(|_| PathBuf::from("resources"));
    let mut mgr = SceneLuaManager::new(res_dir);
    let _ = mgr.load_group(3, 133003429);
    mgr
}

fn init_v72_object_world(uid: u32, player_name: &str, scene_id: u32) -> ObjectWorld {
    let player = PlayerRuntimeObject {
        uid,
        player_name: player_name.to_string(),
        scene_id,
        ..PlayerRuntimeObject::default()
    };
    let mut world = ObjectWorld::new(player);
    if scene_id == 3 {
        if let Some(grid) = SCENE_3_GRID.get() {
            world.insert_scene(grid.clone());
        } else {
            ensure_scene3_grid_async();
        }
    }
    world
}

fn extract_union_move_info(body: &[u8]) -> Option<(Vec3, f32, u32)> {
    let mut last_move = None;
    for (tag, union_cmd_bytes) in wire::read_bytes_fields(body) {
        if tag != 12 {
            continue;
        }
        let msg_id = wire::read_varint_fields(&union_cmd_bytes)
            .into_iter()
            .find(|(f, _)| *f == 2)
            .map(|(_, v)| v as u16);
        if msg_id != Some(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY) {
            continue;
        }
        for (utag, combat_notify_bytes) in wire::read_bytes_fields(&union_cmd_bytes) {
            if utag != 14 {
                continue;
            }
            for (ctag, invoke_bytes) in wire::read_bytes_fields(&combat_notify_bytes) {
                if ctag != 14 {
                    continue;
                }
                let arg_type = wire::read_varint_fields(&invoke_bytes)
                    .into_iter()
                    .find(|(f, _)| *f == 6)
                    .map(|(_, v)| v);
                if !matches!(arg_type, Some(7 | 8)) {
                    continue;
                }
                for (itag, move_bytes) in wire::read_bytes_fields(&invoke_bytes) {
                    if itag != 8 {
                        continue;
                    }
                    for (mtag, motion_bytes) in wire::read_bytes_fields(&move_bytes) {
                        if mtag != 2 {
                            continue;
                        }
                        let motion_state = wire::read_varint_fields(&motion_bytes)
                            .into_iter()
                            .find(|(f, _)| *f == 4)
                            .map(|(_, v)| v as u32)
                            .unwrap_or(0);
                        let speed_y = wire::read_bytes_fields(&motion_bytes)
                            .into_iter()
                            .find(|(f, _)| *f == 3)
                            .and_then(|(_, sb)| {
                                wire::read_f32_fields(&sb)
                                    .into_iter()
                                    .find(|(f, _)| *f == 2)
                                    .map(|(_, v)| v)
                            })
                            .unwrap_or(0.0);
                        for (ptag, pos_bytes) in wire::read_bytes_fields(&motion_bytes) {
                            if ptag != 1 {
                                continue;
                            }
                            let mut x = 0.0;
                            let mut y = 0.0;
                            let mut z = 0.0;
                            let mut has_coord = false;
                            for (f, val) in wire::read_f32_fields(&pos_bytes) {
                                match f {
                                    1 => {
                                        x = val;
                                        has_coord = true;
                                    }
                                    2 => {
                                        y = val;
                                        has_coord = true;
                                    }
                                    3 => {
                                        z = val;
                                        has_coord = true;
                                    }
                                    _ => {}
                                }
                            }
                            if has_coord {
                                last_move = Some((Vec3::new(x, y, z), speed_y, motion_state));
                            }
                        }
                    }
                }
            }
        }
    }
    last_move
}

fn format_hex_prefix(bytes: &[u8], max_bytes: usize) -> String {
    bytes
        .iter()
        .take(max_bytes)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_union_being_hit_events(body: &[u8]) -> Vec<(u32, u32, f32)> {
    let mut hits = Vec::new();
    for (tag, union_cmd_bytes) in wire::read_bytes_fields(body) {
        if tag != 12 {
            continue;
        }
        let msg_id = wire::read_varint_fields(&union_cmd_bytes)
            .into_iter()
            .find(|(f, _)| *f == 2)
            .map(|(_, v)| v as u16);
        if msg_id != Some(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY) {
            continue;
        }
        for (utag, combat_notify_bytes) in wire::read_bytes_fields(&union_cmd_bytes) {
            if utag != 14 {
                continue;
            }
            for (ctag, invoke_bytes) in wire::read_bytes_fields(&combat_notify_bytes) {
                if ctag != 14 {
                    continue;
                }
                let arg_type = wire::read_varint_fields(&invoke_bytes)
                    .into_iter()
                    .find(|(f, _)| *f == 6)
                    .map(|(_, v)| v);
                if arg_type != Some(1) {
                    continue;
                }
                let Some((_, combat_data)) = wire::read_bytes_fields(&invoke_bytes)
                    .into_iter()
                    .find(|(f, _)| *f == 8)
                else {
                    continue;
                };
                // EvtBeingHitInfo.attack_result = 12
                let Some((_, atk_res)) = wire::read_bytes_fields(&combat_data)
                    .into_iter()
                    .find(|(f, _)| *f == 12)
                else {
                    continue;
                };
                let mut attacker_id = 0u32;
                let mut defense_id = 0u32;
                for (f, v) in wire::read_varint_fields(&atk_res) {
                    match f {
                        1 => attacker_id = v as u32,
                        4 => defense_id = v as u32,
                        _ => {}
                    }
                }
                let damage = wire::read_f32_fields(&atk_res)
                    .into_iter()
                    .find(|(f, _)| *f == 14)
                    .map(|(_, v)| v)
                    .unwrap_or(0.0);
                if attacker_id != 0 && defense_id != 0 {
                    hits.push((attacker_id, defense_id, damage));
                }
            }
        }
    }
    hits
}

fn collect_union_combat_forward_echoes(body: &[u8]) -> Option<PacketFrame> {
    let mut forwarded = Vec::new();
    for (tag, union_cmd_bytes) in wire::read_bytes_fields(body) {
        if tag != 12 {
            continue;
        }
        let msg_id = wire::read_varint_fields(&union_cmd_bytes)
            .into_iter()
            .find(|(f, _)| *f == 2)
            .map(|(_, v)| v as u16);
        if msg_id != Some(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY) {
            continue;
        }
        for (utag, combat_notify_bytes) in wire::read_bytes_fields(&union_cmd_bytes) {
            if utag != 14 {
                continue;
            }
            for (ctag, invoke_bytes) in wire::read_bytes_fields(&combat_notify_bytes) {
                if ctag != 14 {
                    continue;
                }
                let forward_type = wire::read_varint_fields(&invoke_bytes)
                    .into_iter()
                    .find(|(f, _)| *f == 15)
                    .map(|(_, v)| v)
                    .unwrap_or(0);
                // ForwardType_FORWARD_TO_ALL (1) | ForwardType_FORWARD_TO_HOST (4)
                if matches!(forward_type, 1 | 4) {
                    wire::push_bytes_field(&mut forwarded, 14, &invoke_bytes);
                }
            }
        }
    }
    if forwarded.is_empty() {
        None
    } else {
        Some(PacketFrame::with_seq(
            cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY,
            0,
            0,
            forwarded,
        ))
    }
}

fn inspect_union_combat_events(body: &[u8]) -> Vec<String> {
    let mut events = Vec::new();
    for (tag, union_cmd_bytes) in wire::read_bytes_fields(body) {
        if tag != 12 {
            continue;
        }
        let msg_id = wire::read_varint_fields(&union_cmd_bytes)
            .into_iter()
            .find(|(f, _)| *f == 2)
            .map(|(_, v)| v as u16);
        if msg_id != Some(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY) {
            continue;
        }
        for (utag, combat_notify_bytes) in wire::read_bytes_fields(&union_cmd_bytes) {
            if utag != 14 {
                continue;
            }
            for (ctag, invoke_bytes) in wire::read_bytes_fields(&combat_notify_bytes) {
                if ctag != 14 {
                    continue;
                }
                let arg_type = wire::read_varint_fields(&invoke_bytes)
                    .into_iter()
                    .find(|(f, _)| *f == 6)
                    .map(|(_, v)| v)
                    .unwrap_or(0);
                if matches!(arg_type, 7 | 8) {
                    continue;
                }
                let combat_data = wire::read_bytes_fields(&invoke_bytes)
                    .into_iter()
                    .find(|(f, _)| *f == 8)
                    .map(|(_, b)| b)
                    .unwrap_or_default();
                let top_varints: Vec<String> = wire::read_varint_fields(&combat_data)
                    .into_iter()
                    .take(8)
                    .map(|(f, v)| format!("f{f}={v}"))
                    .collect();
                let entry = format!(
                    "CombatInvoke arg_type={arg_type} len={} top=[{}] hex={}",
                    combat_data.len(),
                    top_varints.join(","),
                    format_hex_prefix(&combat_data, 64)
                );
                events.push(entry);
            }
        }
    }
    events
}

impl Default for V72Session {
    fn default() -> Self {
        Self::new(CampaignProfile {
            id: 1,
            uid: 100_000_001,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        })
    }
}

fn default_owned_equips() -> Vec<OwnedEquipItem> {
    vec![
        OwnedEquipItem {
            guid: STARTER_WEAPON_GUID,
            item_id: STARTER_WEAPON_ITEM_ID,
            equip_slot: 6,
            weapon_kind: Some(WeaponKind::SwordOneHand),
        },
        OwnedEquipItem {
            guid: STARTER_BOW_GUID,
            item_id: STARTER_BOW_ITEM_ID,
            equip_slot: 6,
            weapon_kind: Some(WeaponKind::Bow),
        },
    ]
}

fn v72_scene_points() -> &'static teyvat_core::ScenePointRegistry {
    static REG: std::sync::OnceLock<teyvat_core::ScenePointRegistry> = std::sync::OnceLock::new();
    REG.get_or_init(|| {
        if let Ok(home) = std::env::var("HOME") {
            let bdir = PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources/BinOutput");
            if let Ok(reg) = teyvat_core::ScenePointRegistry::load_from_bin_output_dir(&bdir, 3) {
                return reg;
            }
        }
        teyvat_core::ScenePointRegistry::default()
    })
}

fn init_v72_real_quest_engine() -> RealQuestEngine {
    if let Ok(home) = std::env::var("HOME") {
        let qdir = PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources/BinOutput/Quest");
        if qdir.is_dir() {
            if let Ok(engine) = teyvat_core::load_mondstadt_prologue_engine(&qdir) {
                return engine;
            }
        }
    }
    RealQuestEngine::default()
}

impl V72Session {
    pub fn new(profile: CampaignProfile) -> Self {
        let object_world = init_v72_object_world(profile.uid as u32, &profile.player_name, 3);
        let quest_orchestrator = QuestOrchestrator::prologue_act1_default();
        let real_quest_engine = init_v72_real_quest_engine();
        Self {
            profile,
            store: None,
            keys_dir: resolve_or_init_keys_dir(),
            server_seed: 0x0123_4567_89AB_CDEF,
            scene_id: 3,
            enter_scene_token: 1001,
            authenticated: false,
            logged_in: false,
            scene_ready: false,
            chosen_avatar_id: None,
            unlocked_points: Vec::new(),
            unlocked_resonances: Vec::new(),
            avatar_level: 1,
            avatar_exp: 0,
            has_glider: false,
            beach_chest_opened: false,
            opened_chests: std::collections::HashMap::new(),
            pending_chest_disappear_at: None,
            spawned_world_chests: std::collections::HashSet::new(),
            world_chest_entities: std::collections::HashMap::new(),
            next_world_chest_entity_id: 0x0401_0001,
            pending_world_chest_disappears: Vec::new(),
            amber_unlocked: false,
            in_locked_dialogue: false,
            equipped_weapon: (STARTER_WEAPON_GUID, STARTER_WEAPON_ITEM_ID),
            equipped_reliquaries: std::collections::HashMap::new(),
            owned_equips: default_owned_equips(),
            object_world,
            world_session: teyvat_core::WorldSession::new(),
            last_stream_pos: None,
            last_safe_pos: None,
            air_peak_y: None,
            scene_lua: init_v72_scene_lua(),
            spawned_lua_entities: std::collections::HashSet::new(),
            lua_entity_ids: std::collections::HashMap::new(),
            monster_states: std::collections::HashMap::new(),
            focused_monster_entity_id: None,
            hit_combo_index: 0,
            last_skill_id: None,
            pending_monster_disappears: Vec::new(),
            cached_landing_speed: 0.0,
            cached_landing_time_ms: 0,
            monitor_landing_event: false,
            quest_orchestrator,
            real_quest_engine,
            save_path: None,
            recent_rx: Vec::new(),
            combat_telemetry: Vec::new(),
        }
    }

    pub fn with_store(profile: CampaignProfile, store: Arc<Mutex<CampaignStore>>) -> Self {
        let save_path = resolve_v72_save_path(profile.uid);
        let object_world = init_v72_object_world(profile.uid as u32, &profile.player_name, 3);
        let quest_orchestrator = QuestOrchestrator::prologue_act1_default();
        let real_quest_engine = init_v72_real_quest_engine();
        let mut session = Self {
            profile,
            store: Some(store),
            keys_dir: resolve_or_init_keys_dir(),
            server_seed: 0x0123_4567_89AB_CDEF,
            scene_id: 3,
            enter_scene_token: 1001,
            authenticated: false,
            logged_in: false,
            scene_ready: false,
            chosen_avatar_id: None,
            unlocked_points: Vec::new(),
            unlocked_resonances: Vec::new(),
            avatar_level: 1,
            avatar_exp: 0,
            has_glider: false,
            beach_chest_opened: false,
            opened_chests: std::collections::HashMap::new(),
            pending_chest_disappear_at: None,
            spawned_world_chests: std::collections::HashSet::new(),
            world_chest_entities: std::collections::HashMap::new(),
            next_world_chest_entity_id: 0x0401_0001,
            pending_world_chest_disappears: Vec::new(),
            amber_unlocked: false,
            in_locked_dialogue: false,
            equipped_weapon: (STARTER_WEAPON_GUID, STARTER_WEAPON_ITEM_ID),
            equipped_reliquaries: std::collections::HashMap::new(),
            owned_equips: default_owned_equips(),
            object_world,
            world_session: teyvat_core::WorldSession::new(),
            last_stream_pos: None,
            last_safe_pos: None,
            air_peak_y: None,
            scene_lua: init_v72_scene_lua(),
            spawned_lua_entities: std::collections::HashSet::new(),
            lua_entity_ids: std::collections::HashMap::new(),
            monster_states: std::collections::HashMap::new(),
            focused_monster_entity_id: None,
            hit_combo_index: 0,
            last_skill_id: None,
            pending_monster_disappears: Vec::new(),
            cached_landing_speed: 0.0,
            cached_landing_time_ms: 0,
            monitor_landing_event: false,
            quest_orchestrator,
            real_quest_engine,
            save_path,
            recent_rx: Vec::new(),
            combat_telemetry: Vec::new(),
        };
        session.load_world_dat();
        session
    }

    pub fn save_world_dat(&self) {
        let Some(path) = self.save_path.as_ref() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let p = self.object_world.player.pos;
        let dat = V72WorldSaveDat {
            version: 1,
            uid: self.profile.uid,
            player_name: self.profile.player_name.clone(),
            chosen_avatar_id: self.chosen_avatar_id,
            scene_id: self.scene_id,
            pos: [p.x, p.y, p.z],
            stamina: self.object_world.player.stamina,
            unlocked_points: self.unlocked_points.clone(),
            beach_chest_opened: self.beach_chest_opened,
            amber_unlocked: self.amber_unlocked,
            equipped_weapon: self.equipped_weapon,
            equipped_reliquaries: self.equipped_reliquaries.clone(),
            owned_equips: self.owned_equips.clone(),
            quest_stages: self.quest_orchestrator.stages.clone(),
            unlocked_resonances: self.unlocked_resonances.clone(),
            avatar_level: self.avatar_level,
            avatar_exp: self.avatar_exp,
            has_glider: self.has_glider,
            opened_chests: self.opened_chests.clone(),
            real_quest_states: self.real_quest_engine.export_states(),
        };
        let Ok(json) = serde_json::to_vec_pretty(&dat) else {
            return;
        };
        let mut bytes = Vec::with_capacity(6 + json.len());
        bytes.extend_from_slice(V72_SAVE_MAGIC);
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&json);
        let tmp = path.with_extension("dat.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    pub fn load_world_dat(&mut self) {
        if std::env::var("TEYVAT_RESET_CAMPAIGN").as_deref() == Ok("1") {
            return;
        }
        let Some(path) = self.save_path.as_ref() else {
            return;
        };
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        if bytes.len() < 6 || &bytes[..4] != V72_SAVE_MAGIC {
            return;
        }
        let Ok(dat) = serde_json::from_slice::<V72WorldSaveDat>(&bytes[6..]) else {
            return;
        };
        self.profile.player_name = dat.player_name;
        self.chosen_avatar_id = dat.chosen_avatar_id;
        self.scene_id = dat.scene_id;
        self.object_world.player.scene_id = dat.scene_id;
        self.object_world.player.pos = Vec3::new(dat.pos[0], dat.pos[1], dat.pos[2]);
        self.object_world.player.stamina = dat.stamina;
        if !dat.unlocked_points.is_empty() {
            self.unlocked_points = dat.unlocked_points;
        }
        self.beach_chest_opened = dat.beach_chest_opened;
        self.amber_unlocked = dat.amber_unlocked;
        self.equipped_weapon = dat.equipped_weapon;
        self.equipped_reliquaries = dat.equipped_reliquaries;
        if !dat.owned_equips.is_empty() {
            self.owned_equips = dat.owned_equips;
        }
        if !dat.quest_stages.is_empty() {
            self.quest_orchestrator.stages = dat.quest_stages;
        }
        self.unlocked_resonances = dat.unlocked_resonances;
        self.avatar_level = dat.avatar_level.max(1);
        self.avatar_exp = dat.avatar_exp;
        self.has_glider = dat.has_glider;
        self.opened_chests = dat.opened_chests;
        if !dat.real_quest_states.is_empty() {
            self.real_quest_engine.restore_states(&dat.real_quest_states);
        }
    }

    pub(crate) fn now_unix_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    fn ensure_object_world_scene3(&mut self) {
        if self.scene_id == 3 && !self.object_world.scenes.contains_key(&3) {
            if let Some(grid) = SCENE_3_GRID.get() {
                self.object_world.insert_scene(grid.clone());
            } else {
                ensure_scene3_grid_async();
            }
        }
    }

    fn build_gadget_appear_notify(
        entity_id: u32,
        gadget_id: u32,
        group_id: u32,
        config_id: u32,
        pos_xyz: (f32, f32, f32),
        opened: bool,
        now: u64,
    ) -> PacketFrame {
        let mut gadget = Vec::with_capacity(48);
        wire::push_varint_field(&mut gadget, 1, u64::from(gadget_id));
        wire::push_varint_field(&mut gadget, 2, u64::from(group_id));
        wire::push_varint_field(&mut gadget, 3, u64::from(config_id));
        wire::push_varint_field(&mut gadget, 6, if opened { 102 } else { 0 });
        wire::push_varint_field(&mut gadget, 9, 1); // authority_peer_id
        wire::push_varint_field(&mut gadget, 10, if opened { 0 } else { 1 });

        let pos = wire::encode_vector(pos_xyz.0, pos_xyz.1, pos_xyz.2);
        let rot = wire::encode_vector(0.0, 180.0, 0.0);
        let speed = wire::encode_vector(0.0, 0.0, 0.0);
        let mut motion = Vec::with_capacity(64);
        wire::push_bytes_field(&mut motion, 1, &pos);
        wire::push_bytes_field(&mut motion, 2, &rot);
        wire::push_bytes_field(&mut motion, 3, &speed);

        let mut ai_info = Vec::with_capacity(8);
        wire::push_varint_field(&mut ai_info, 8, 1); // is_ai_open = true

        let mut authority = Vec::with_capacity(48);
        wire::push_bytes_field(&mut authority, 1, &[]);
        wire::push_bytes_field(&mut authority, 2, &[]);
        wire::push_bytes_field(&mut authority, 3, &ai_info);
        wire::push_bytes_field(&mut authority, 4, &pos);

        let mut prop_val = Vec::with_capacity(16);
        wire::push_varint_field(&mut prop_val, 1, 4001); // PROP_LEVEL
        wire::push_varint_field(&mut prop_val, 2, 1);
        wire::push_varint_field(&mut prop_val, 4, 1);
        let mut prop_pair = Vec::with_capacity(24);
        wire::push_varint_field(&mut prop_pair, 1, 4001);
        wire::push_bytes_field(&mut prop_pair, 2, &prop_val);

        let mut entity = Vec::with_capacity(160);
        wire::push_varint_field(&mut entity, 1, 4); // PROT_ENTITY_GADGET
        wire::push_varint_field(&mut entity, 2, u64::from(entity_id));
        wire::push_bytes_field(&mut entity, 4, &motion);
        wire::push_bytes_field(&mut entity, 5, &prop_pair);
        wire::push_varint_field(&mut entity, 7, 1); // LIFE_ALIVE
        wire::push_bytes_field(&mut entity, 9, &[]); // animator_para_list
        wire::push_bytes_field(&mut entity, 13, &gadget);
        wire::push_bytes_field(&mut entity, 19, &[]); // entity_client_data
        wire::push_bytes_field(&mut entity, 21, &authority);

        let mut appear = Vec::with_capacity(180);
        wire::push_bytes_field(&mut appear, 2, &entity);
        wire::push_varint_field(&mut appear, 9, 1); // VISION_MEET
        PacketFrame::with_seq(cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY, 6, now, appear)
    }

    fn sync_nearby_world_chests_at(&mut self, wall_unix: u64, now: u64) -> Vec<PacketFrame> {
        self.ensure_object_world_scene3();
        let nearby = self.object_world.nearby_snapshot(80.0, 24);
        let mut out = Vec::new();
        for obj in nearby {
            if let teyvat_core::WorldObjectKind::Chest {
                gadget_id,
                primogems,
                respawn_secs,
            } = obj.kind
            {
                if !teyvat_core::is_chest_available(
                    obj.uid,
                    respawn_secs,
                    wall_unix,
                    &self.opened_chests,
                ) {
                    continue;
                }
                if self.spawned_world_chests.insert(obj.uid) {
                    let entity_id = self.next_world_chest_entity_id;
                    self.next_world_chest_entity_id = self.next_world_chest_entity_id.wrapping_add(1);
                    self.world_chest_entities
                        .insert(entity_id, (obj.uid, gadget_id, primogems, respawn_secs));
                    out.push(Self::build_gadget_appear_notify(
                        entity_id,
                        gadget_id,
                        obj.group_id,
                        obj.config_id,
                        (obj.pos.x, obj.pos.y, obj.pos.z),
                        false,
                        now,
                    ));
                }
            }
        }
        out
    }

    fn encode_reliquary_store_item(item_id: u32, guid: u64, main_prop_id: u32) -> Vec<u8> {
        let mut rel = Vec::with_capacity(24);
        wire::push_varint_field(&mut rel, 1, 1); // level = 1
        wire::push_varint_field(&mut rel, 4, u64::from(main_prop_id));

        let mut equip = Vec::with_capacity(32);
        wire::push_bytes_field(&mut equip, 1, &rel);

        let mut item = Vec::with_capacity(48);
        wire::push_varint_field(&mut item, 1, u64::from(item_id));
        wire::push_varint_field(&mut item, 2, guid);
        wire::push_bytes_field(&mut item, 6, &equip);
        item
    }

    fn encode_material_store_item(item_id: u32, guid: u64, count: u32) -> Vec<u8> {
        let mut mat = Vec::with_capacity(16);
        wire::push_varint_field(&mut mat, 1, u64::from(count));

        let mut item = Vec::with_capacity(32);
        wire::push_varint_field(&mut item, 1, u64::from(item_id));
        wire::push_varint_field(&mut item, 2, guid);
        wire::push_bytes_field(&mut item, 5, &mat);
        item
    }

    fn encode_item_hint(item_id: u32, count: u32, guid: u64) -> Vec<u8> {
        let mut hint = Vec::with_capacity(24);
        wire::push_varint_field(&mut hint, 1, u64::from(item_id));
        wire::push_varint_field(&mut hint, 2, u64::from(count));
        wire::push_varint_field(&mut hint, 3, 1); // is_new = true
        wire::push_varint_field(&mut hint, 4, guid);
        hint
    }

    fn handle_beach_chest_interact(
        &mut self,
        gadget_entity_id: u32,
        gadget_id: u32,
        op_type: u64,
        now: u64,
    ) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        if let Some((chest_uid, _cfg_gadget_id, primogems, _respawn_secs)) =
            self.world_chest_entities.remove(&gadget_entity_id)
        {
            self.opened_chests.insert(chest_uid, Self::now_unix_secs());

            let mut state_ntf = Vec::with_capacity(24);
            wire::push_varint_field(&mut state_ntf, 2, u64::from(gadget_entity_id));
            wire::push_varint_field(&mut state_ntf, 3, 102); // chest opened state
            wire::push_varint_field(&mut state_ntf, 7, 0); // is_enable_interact = false
            out.push(PacketFrame::with_seq(
                cmd_v7_2::GADGET_STATE_NOTIFY,
                7,
                now,
                state_ntf,
            ));

            let gems = u32::from(primogems.max(5));
            let guid = 0x0400_0000_0000_0201;
            let mut store_change = Vec::with_capacity(64);
            wire::push_varint_field(&mut store_change, 8, 1);
            let encoded = Self::encode_material_store_item(201, guid, gems);
            wire::push_bytes_field(&mut store_change, 1, &encoded);

            let mut hint_ntf = Vec::with_capacity(64);
            wire::push_varint_field(&mut hint_ntf, 5, 2); // reason = open chest
            let pos = wire::encode_vector(
                self.object_world.player.pos.x,
                self.object_world.player.pos.y,
                self.object_world.player.pos.z,
            );
            wire::push_bytes_field(&mut hint_ntf, 11, &pos);
            let hint = Self::encode_item_hint(201, gems, guid);
            wire::push_bytes_field(&mut hint_ntf, 9, &hint);

            out.push(PacketFrame::with_seq(
                cmd_v7_2::STORE_ITEM_CHANGE_NOTIFY,
                7,
                now,
                store_change,
            ));
            out.push(PacketFrame::with_seq(
                cmd_v7_2::ITEM_ADD_HINT_NOTIFY,
                7,
                now,
                hint_ntf,
            ));
            self.pending_world_chest_disappears
                .push((gadget_entity_id, now + 3_000));
            self.save_world_dat();
        } else if gadget_entity_id == BEACH_CHEST_ENTITY_ID && !self.beach_chest_opened {
            self.beach_chest_opened = true;
            self.owned_equips.push(OwnedEquipItem {
                guid: 0x0200_0000_0000_1413,
                item_id: FESTERING_DESIRE_ID,
                equip_slot: 6,
                weapon_kind: Some(WeaponKind::SwordOneHand),
            });
            self.owned_equips.push(OwnedEquipItem {
                guid: 0x0300_0000_0000_5144,
                item_id: 51440,
                equip_slot: 4,
                weapon_kind: None,
            });
            self.owned_equips.push(OwnedEquipItem {
                guid: 0x0300_0000_0000_5142,
                item_id: 51420,
                equip_slot: 2,
                weapon_kind: None,
            });

            let mut state_ntf = Vec::with_capacity(24);
            wire::push_varint_field(&mut state_ntf, 2, u64::from(BEACH_CHEST_ENTITY_ID));
            wire::push_varint_field(&mut state_ntf, 3, 102); // chest opened state
            wire::push_varint_field(&mut state_ntf, 7, 0); // is_enable_interact = false
            out.push(PacketFrame::with_seq(
                cmd_v7_2::GADGET_STATE_NOTIFY,
                7,
                now,
                state_ntf,
            ));

            let loot_items: Vec<(u32, u32, u64, Vec<u8>)> = vec![
                (
                    FESTERING_DESIRE_ID,
                    1,
                    0x0200_0000_0000_1413,
                    wire::encode_weapon_store_item(
                        FESTERING_DESIRE_ID,
                        0x0200_0000_0000_1413,
                        1,
                        0,
                    ),
                ),
                (
                    51440,
                    1,
                    0x0300_0000_0000_5144,
                    Self::encode_reliquary_store_item(51440, 0x0300_0000_0000_5144, 14001),
                ),
                (
                    51420,
                    1,
                    0x0300_0000_0000_5142,
                    Self::encode_reliquary_store_item(51420, 0x0300_0000_0000_5142, 12001),
                ),
                (
                    104003,
                    10,
                    0x0400_0000_0010_4003,
                    Self::encode_material_store_item(104003, 0x0400_0000_0010_4003, 10),
                ),
                (
                    101003,
                    10,
                    0x0400_0000_0010_1003,
                    Self::encode_material_store_item(101003, 0x0400_0000_0010_1003, 10),
                ),
                (
                    101002,
                    10,
                    0x0400_0000_0010_1002,
                    Self::encode_material_store_item(101002, 0x0400_0000_0010_1002, 10),
                ),
            ];

            let mut store_change = Vec::with_capacity(256);
            wire::push_varint_field(&mut store_change, 8, 1); // STORE_PACK
            let mut hint_ntf = Vec::with_capacity(256);
            wire::push_varint_field(&mut hint_ntf, 5, 2); // reason = open chest
            let pos = wire::encode_vector(BEACH_CHEST_POS.0, BEACH_CHEST_POS.1, BEACH_CHEST_POS.2);
            wire::push_bytes_field(&mut hint_ntf, 11, &pos);

            for (item_id, count, guid, encoded_item) in loot_items {
                wire::push_bytes_field(&mut store_change, 1, &encoded_item);
                let hint = Self::encode_item_hint(item_id, count, guid);
                wire::push_bytes_field(&mut hint_ntf, 9, &hint);
            }

            out.push(PacketFrame::with_seq(
                cmd_v7_2::STORE_ITEM_CHANGE_NOTIFY,
                7,
                now,
                store_change,
            ));
            out.push(PacketFrame::with_seq(
                cmd_v7_2::ITEM_ADD_HINT_NOTIFY,
                7,
                now,
                hint_ntf,
            ));
            self.pending_chest_disappear_at = Some(now + 3);
            self.save_world_dat();
        }

        let mut rsp = Vec::with_capacity(32);
        wire::push_varint_field(&mut rsp, 2, u64::from(gadget_id));
        wire::push_varint_field(&mut rsp, 3, op_type);
        wire::push_varint_field(&mut rsp, 8, u64::from(gadget_entity_id));
        wire::push_varint_field(&mut rsp, 12, 3); // INTERACT_OPEN_CHEST
        wire::push_varint_field(&mut rsp, 14, 0); // retcode = 0
        out.push(PacketFrame::with_seq(
            cmd_v7_2::GADGET_INTERACT_RSP,
            7,
            now,
            rsp,
        ));
        out
    }

    fn traveler_base_stats(ascension: u32, level: u32) -> (f32, f32, f32, f32) {
        const TABLE: &[(u32, u32, f32, f32, f32, f32)] = &[
            (0, 1, 911.791, 17.808, 57.225, 0.0),
            (0, 20, 2342.0, 46.0, 147.0, 0.0),
            (1, 20, 3024.0, 59.0, 190.0, 0.0),
            (1, 40, 4529.0, 88.0, 284.0, 0.0),
            (2, 40, 5013.0, 98.0, 315.0, 0.06),
            (2, 50, 5766.0, 113.0, 362.0, 0.06),
            (3, 50, 6411.0, 125.0, 405.0, 0.12),
            (3, 60, 7164.0, 140.0, 450.0, 0.12),
            (4, 60, 7648.0, 149.0, 480.0, 0.12),
            (4, 70, 8401.0, 164.0, 527.0, 0.12),
            (5, 70, 8885.0, 174.0, 558.0, 0.18),
            (5, 80, 9638.0, 188.0, 605.0, 0.18),
            (6, 80, 10122.0, 198.0, 635.0, 0.24),
            (6, 90, 10875.0, 212.0, 683.0, 0.24),
        ];
        if let Some(&(_, _, hp, atk, def, pct)) = TABLE
            .iter()
            .find(|&&(a, l, ..)| a == ascension && l == level)
        {
            return (hp, atk, def, pct);
        }
        // Linear interpolation between the two breakpoints of `ascension`
        let pair: Vec<_> = TABLE.iter().filter(|&&(a, ..)| a == ascension).collect();
        if pair.len() == 2 {
            let (l0, hp0, atk0, def0, pct) =
                (pair[0].1, pair[0].2, pair[0].3, pair[0].4, pair[0].5);
            let (l1, hp1, atk1, def1) = (pair[1].1, pair[1].2, pair[1].3, pair[1].4);
            let t = ((level.clamp(l0, l1) - l0) as f32) / ((l1 - l0).max(1) as f32);
            return (
                hp0 + (hp1 - hp0) * t,
                atk0 + (atk1 - atk0) * t,
                def0 + (def1 - def0) * t,
                pct,
            );
        }
        (911.791, 17.808, 57.225, 0.0)
    }

    pub(crate) fn compute_active_avatar_stats(&self) -> [(u32, f32); 14] {
        let av = self.active_avatar();
        let (base_hp, char_base_atk, base_def, asc_atk_pct) =
            Self::traveler_base_stats(u32::from(av.ascension), u32::from(av.level.max(1)));

        let (wp_atk, wp_er) = match self.equipped_weapon.1 {
            11413 => (42.0f32, 0.10f32), // Festering Desire
            11101 | 15101 => (23.0f32, 0.0f32),
            _ => (23.0f32, 0.0f32),
        };
        let mut hp_flat = 0.0f32;
        let mut atk_flat = 0.0f32;
        for &(_, rel_id) in self.equipped_reliquaries.values() {
            match rel_id {
                51440 => hp_flat += 717.0,  // 4-star Flower
                51420 => atk_flat += 47.0, // 4-star Plume
                _ => {}
            }
        }

        let mut hp_pct = 0.0f32;
        let mut atk_pct = asc_atk_pct;
        let mut def_pct = 0.0f32;
        let mut crit_rate = 0.05f32;
        let mut crit_dmg = 0.50f32;
        let mut er = 1.0 + wp_er;
        let mut em = 0.0f32;
        for elem in &self.unlocked_resonances {
            match elem.as_str() {
                "Anemo" => crit_rate += 0.10,
                "Geo" => def_pct += 0.20,
                "Electro" => er += 0.20,
                "Dendro" => em += 60.0,
                "Hydro" => hp_pct += 0.20,
                "Pyro" => atk_pct += 0.20,
                "Cryo" => crit_dmg += 0.20,
                _ => {}
            }
        }

        let base_atk = char_base_atk + wp_atk;
        let cur_hp = base_hp * (1.0 + hp_pct) + hp_flat;
        let cur_atk = base_atk * (1.0 + atk_pct) + atk_flat;
        let _cur_def = base_def * (1.0 + def_pct);

        [
            (1, base_hp),      // FIGHT_PROP_BASE_HP
            (2, hp_flat),      // FIGHT_PROP_HP
            (4, base_atk),     // FIGHT_PROP_BASE_ATTACK
            (5, atk_flat),     // FIGHT_PROP_ATTACK
            (6, atk_pct),      // FIGHT_PROP_ATTACK_PERCENT
            (7, base_def),     // FIGHT_PROP_BASE_DEFENSE
            (11, -0.12),       // FIGHT_PROP_SPEED_PERCENT
            (20, crit_rate),   // FIGHT_PROP_CRITICAL
            (22, crit_dmg),    // FIGHT_PROP_CRITICAL_HURT
            (23, er),          // FIGHT_PROP_CHARGE_EFFICIENCY
            (1010, cur_hp),    // FIGHT_PROP_CUR_HP
            (2000, cur_hp),    // FIGHT_PROP_MAX_HP
            (2001, cur_atk),   // FIGHT_PROP_CUR_ATTACK
            (28, em),          // FIGHT_PROP_ELEMENT_MASTERY
        ]
    }

    pub(crate) fn build_fight_prop_update_notify(&self, avatar_guid: u64, now: u64) -> PacketFrame {
        let stats = self.compute_active_avatar_stats();
        let mut body = Vec::with_capacity(160);
        wire::push_varint_field(&mut body, 6, avatar_guid);
        for (k, v) in stats {
            wire::push_map_u32_f32(&mut body, 14, k, v);
        }
        wire::push_map_u32_f32(&mut body, 14, 2002, stats[5].1); // CUR_DEFENSE
        PacketFrame::with_seq(cmd_v7_2::AVATAR_FIGHT_PROP_UPDATE_NOTIFY, 7, now, body)
    }

    pub(crate) fn build_entity_disappear_notify(entity_id: u32, now: u64) -> PacketFrame {
        let mut packed = Vec::with_capacity(8);
        wire::push_varint(&mut packed, u64::from(entity_id));
        let mut body = Vec::with_capacity(16);
        wire::push_bytes_field(&mut body, 1, &packed); // repeated uint32 entity_list (packed)
        wire::push_varint_field(&mut body, 4, 6); // VISION_DIE
        PacketFrame::with_seq(
            cmd_v7_2::SCENE_ENTITY_DISAPPEAR_NOTIFY,
            7,
            now,
            body,
        )
    }

    fn maybe_chest_disappear_notify(&mut self, now: u64) -> Option<PacketFrame> {
        let due = self.pending_chest_disappear_at?;
        if now < due {
            return None;
        }
        self.pending_chest_disappear_at = None;
        Some(Self::build_entity_disappear_notify(BEACH_CHEST_ENTITY_ID, now))
    }

    fn drain_world_chest_disappears(&mut self, now: u64) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        let mut remaining = Vec::new();
        for (entity_id, due) in std::mem::take(&mut self.pending_world_chest_disappears) {
            if now >= due {
                out.push(Self::build_entity_disappear_notify(entity_id, now));
            } else {
                remaining.push((entity_id, due));
            }
        }
        self.pending_world_chest_disappears = remaining;
        out
    }

    fn handle_avatar_upgrade(&mut self, body: &[u8], now: u64) -> Vec<PacketFrame> {
        let mut avatar_guid = STARTER_AVATAR_GUID;
        for (f, val) in wire::read_varint_fields(body) {
            if f == 2 {
                avatar_guid = val;
            }
        }
        let mut gained_exp = 0u32;
        for (f, item_bytes) in wire::read_bytes_fields(body) {
            if f != 8 {
                continue;
            }
            let mut item_id = 0u32;
            let mut count = 0u32;
            for (pf, pval) in wire::read_varint_fields(&item_bytes) {
                match pf {
                    1 => item_id = pval as u32,
                    2 => count = pval as u32,
                    _ => {}
                }
            }
            let per_item: u32 = match item_id {
                104001 => 1_000,
                104002 => 5_000,
                104003 => 20_000,
                _ => 1_000,
            };
            gained_exp = gained_exp.saturating_add(per_item.saturating_mul(count));
        }

        let old_level = self.avatar_level.max(1);
        let levels_up = (gained_exp / 1_000).max(if gained_exp > 0 { 1 } else { 0 }) as u16;
        let new_level = (old_level + levels_up).min(20);
        self.avatar_level = new_level;
        self.avatar_exp = self.avatar_exp.saturating_add(gained_exp);
        self.save_world_dat();

        let mut prop_ntf = Vec::with_capacity(48);
        wire::push_prop_map_entry(&mut prop_ntf, 3, 1001, i64::from(self.avatar_exp));
        wire::push_prop_map_entry(&mut prop_ntf, 3, 4001, i64::from(new_level));
        wire::push_varint_field(&mut prop_ntf, 5, avatar_guid);

        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 3, avatar_guid);
        wire::push_varint_field(&mut rsp, 5, u64::from(old_level));
        wire::push_varint_field(&mut rsp, 12, u64::from(new_level));
        wire::push_varint_field(&mut rsp, 14, 0);

        vec![
            PacketFrame::with_seq(cmd_v7_2::AVATAR_PROP_NOTIFY, 7, now, prop_ntf),
            self.build_fight_prop_update_notify(avatar_guid, now),
            PacketFrame::with_seq(cmd_v7_2::AVATAR_UPGRADE_RSP, 7, now, rsp),
        ]
    }

    fn avatar_weapon_kind(avatar_id: u32) -> WeaponKind {
        match avatar_id {
            10000005 | 10000007 | 10000003 => WeaponKind::SwordOneHand,
            10000021 => WeaponKind::Bow,
            10000006 => WeaponKind::Catalyst,
            10000016 => WeaponKind::Claymore,
            10000023 => WeaponKind::Polearm,
            _ => WeaponKind::SwordOneHand,
        }
    }

    fn apply_stamina_step(&mut self, motion_state: u32, now: u64) -> Option<PacketFrame> {
        let max_stamina = self.object_world.player.max_stamina;
        let prev = self.object_world.player.stamina;
        let next = match motion_state {
            // DASH (6), DANGER_DASH (33)
            6 | 33 => prev.saturating_sub(250),
            // CLIMB (7), CLIMB_JUMP (8), STANDBY_TO_CLIMB (9)
            7..=9 => prev.saturating_sub(180),
            // SWIM_MOVE (14), SWIM_DASH (16), SWIM_JUMP (17)
            14 | 16 | 17 => prev.saturating_sub(180),
            // FLY (13), POWERED_FLY (23)
            13 | 23 => prev.saturating_sub(120),
            // STANDBY (2..=5), DANGER_STANDBY..RUN (29..=32) — do not recover while swimming (15)
            2..=5 | 29..=32 => prev.saturating_add(300).min(max_stamina),
            _ => prev,
        };
        if next == prev {
            return None;
        }
        self.object_world.player.stamina = next;
        let mut body = Vec::with_capacity(24);
        wire::push_prop_map_entry(&mut body, 8, 10011, i64::from(next)); // PROP_CUR_PERSIST_STAMINA
        Some(PacketFrame::with_seq(
            cmd_v7_2::PLAYER_PROP_NOTIFY,
            7,
            now,
            body,
        ))
    }

    fn handle_wear_equip(
        &mut self,
        avatar_guid: u64,
        equip_guid: u64,
        now: u64,
    ) -> Vec<PacketFrame> {
        let Some(item) = self
            .owned_equips
            .iter()
            .find(|i| i.guid == equip_guid)
            .cloned()
        else {
            let mut rsp = Vec::with_capacity(24);
            wire::push_varint_field(&mut rsp, 5, equip_guid);
            wire::push_varint_field(&mut rsp, 6, (-1i64) as u64);
            wire::push_varint_field(&mut rsp, 9, avatar_guid);
            return vec![PacketFrame::with_seq(cmd_v7_2::WEAR_EQUIP_RSP, 7, now, rsp)];
        };

        let expected_kind = Self::avatar_weapon_kind(self.active_avatar().avatar_id);
        if let Some(kind) = item.weapon_kind {
            if kind != expected_kind {
                let mut rsp = Vec::with_capacity(24);
                wire::push_varint_field(&mut rsp, 5, equip_guid);
                wire::push_varint_field(&mut rsp, 6, (-1i64) as u64);
                wire::push_varint_field(&mut rsp, 9, avatar_guid);
                return vec![PacketFrame::with_seq(cmd_v7_2::WEAR_EQUIP_RSP, 7, now, rsp)];
            }
            self.equipped_weapon = (item.guid, item.item_id);
        } else {
            self.equipped_reliquaries
                .insert(item.equip_slot, (item.guid, item.item_id));
        }

        let mut change = Vec::with_capacity(64);
        wire::push_varint_field(&mut change, 9, u64::from(item.item_id));
        wire::push_varint_field(&mut change, 10, avatar_guid);
        wire::push_varint_field(&mut change, 11, item.guid);
        wire::push_varint_field(&mut change, 12, u64::from(item.equip_slot));
        if item.weapon_kind.is_some() {
            let mut w = Vec::with_capacity(32);
            wire::push_varint_field(&mut w, 1, u64::from(STARTER_WEAPON_ENTITY_ID));
            wire::push_varint_field(&mut w, 2, 50_000_000 + u64::from(item.item_id));
            wire::push_varint_field(&mut w, 3, u64::from(item.item_id));
            wire::push_varint_field(&mut w, 4, item.guid);
            wire::push_varint_field(&mut w, 5, 1);
            wire::push_bytes_field(&mut change, 15, &w);
        } else {
            let mut r = Vec::with_capacity(24);
            wire::push_varint_field(&mut r, 1, u64::from(item.item_id));
            wire::push_varint_field(&mut r, 2, item.guid);
            wire::push_varint_field(&mut r, 3, 1);
            wire::push_bytes_field(&mut change, 8, &r);
        }

        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 5, item.guid);
        wire::push_varint_field(&mut rsp, 6, 0);
        wire::push_varint_field(&mut rsp, 9, avatar_guid);
        self.save_world_dat();

        vec![
            PacketFrame::with_seq(cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY, 7, now, change),
            self.build_fight_prop_update_notify(avatar_guid, now),
            PacketFrame::with_seq(cmd_v7_2::WEAR_EQUIP_RSP, 7, now, rsp),
        ]
    }

    fn handle_takeoff_equip(&mut self, avatar_guid: u64, slot: u32, now: u64) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        if slot != 6 && self.equipped_reliquaries.remove(&slot).is_some() {
            let mut change = Vec::with_capacity(32);
            wire::push_varint_field(&mut change, 10, avatar_guid);
            wire::push_varint_field(&mut change, 12, u64::from(slot));
            out.push(PacketFrame::with_seq(
                cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY,
                7,
                now,
                change,
            ));
        }
        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 2, avatar_guid);
        wire::push_varint_field(&mut rsp, 8, u64::from(slot));
        wire::push_varint_field(&mut rsp, 12, 0);
        out.push(self.build_fight_prop_update_notify(avatar_guid, now));
        out.push(PacketFrame::with_seq(
            cmd_v7_2::TAKEOFF_EQUIP_RSP,
            7,
            now,
            rsp,
        ));
        self.save_world_dat();
        out
    }

    fn record_telemetry_line(&mut self, line: String) {
        eprintln!("[telemetry] {line}");
        self.combat_telemetry.push(line);
        if self.combat_telemetry.len() > 24 {
            self.combat_telemetry.remove(0);
        }
    }

    fn record_unhandled_rx(&mut self, cmd_id: u16, body: &[u8]) {
        let hex = format_hex_prefix(body, 48);
        let name = crate::v7_2_opcodes::cmd_name(cmd_id).unwrap_or("Unknown");
        self.record_telemetry_line(format!(
            "Unhandled cmd_id={cmd_id} ({name}) len={} hex={hex}",
            body.len()
        ));
        if self.recent_rx.last().copied() != Some(cmd_id) {
            self.recent_rx.push(cmd_id);
            if self.recent_rx.len() > 16 {
                self.recent_rx.remove(0);
            }
        }
        self.publish_live_state();
    }

    pub(crate) fn apply_lua_world_commands(&mut self, cmds: Vec<WorldCommand>, now: u64) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        for cmd in cmds {
            match cmd {
                WorldCommand::SpawnSuite { group_id, suite_id }
                | WorldCommand::RefreshGroup { group_id, suite_id } => {
                    if let Some(snap) = self.scene_lua.group_snapshot(group_id) {
                        if let Some(suite) = snap.suites.get(&suite_id) {
                            for &m_cid in &suite.monsters {
                                if self.spawned_lua_entities.insert((group_id, m_cid)) {
                                    if let Some(m) = snap.monsters.get(&m_cid) {
                                        let eid = 0x0200_0000 | (m_cid & 0x00FF_FFFF);
                                        self.lua_entity_ids.insert((group_id, m_cid), eid);
                                        out.push(self.spawn_monster_entity(
                                            eid,
                                            m.monster_id,
                                            group_id,
                                            m.config_id,
                                            u32::from(m.level.max(1)),
                                            (m.pos.x, m.pos.y, m.pos.z),
                                            now,
                                        ));
                                    }
                                }
                            }
                            for &g_cid in &suite.gadgets {
                                if self.spawned_lua_entities.insert((group_id, g_cid)) {
                                    if let Some(g) = snap.gadgets.get(&g_cid) {
                                        let eid = 0x0402_0000 | (g_cid & 0xFFFF);
                                        self.lua_entity_ids.insert((group_id, g_cid), eid);
                                        let opened = snap.gadget_states.get(&g_cid).copied().unwrap_or(g.state) == 102;
                                        out.push(Self::build_gadget_appear_notify(
                                            eid,
                                            g.gadget_id,
                                            group_id,
                                            g.config_id,
                                            (g.pos.x, g.pos.y, g.pos.z),
                                            opened,
                                            now,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                WorldCommand::CreateMonster { group_id, config_id } => {
                    if self.spawned_lua_entities.insert((group_id, config_id)) {
                        if let Some(snap) = self.scene_lua.group_snapshot(group_id) {
                            if let Some(m) = snap.monsters.get(&config_id) {
                                let eid = 0x0200_0000 | (config_id & 0x00FF_FFFF);
                                self.lua_entity_ids.insert((group_id, config_id), eid);
                                out.push(self.spawn_monster_entity(
                                    eid,
                                    m.monster_id,
                                    group_id,
                                    m.config_id,
                                    u32::from(m.level.max(1)),
                                    (m.pos.x, m.pos.y, m.pos.z),
                                    now,
                                ));
                            }
                        }
                    }
                }
                WorldCommand::CreateGadget { group_id, config_id } => {
                    if self.spawned_lua_entities.insert((group_id, config_id)) {
                        if let Some(snap) = self.scene_lua.group_snapshot(group_id) {
                            if let Some(g) = snap.gadgets.get(&config_id) {
                                let eid = 0x0402_0000 | (config_id & 0xFFFF);
                                self.lua_entity_ids.insert((group_id, config_id), eid);
                                out.push(Self::build_gadget_appear_notify(
                                    eid,
                                    g.gadget_id,
                                    group_id,
                                    g.config_id,
                                    (g.pos.x, g.pos.y, g.pos.z),
                                    false,
                                    now,
                                ));
                            }
                        }
                    }
                }
                WorldCommand::SetGadgetState { group_id, config_id, state } => {
                    if let Some(&eid) = self.lua_entity_ids.get(&(group_id, config_id)) {
                        let mut state_ntf = Vec::with_capacity(24);
                        wire::push_varint_field(&mut state_ntf, 2, u64::from(eid));
                        wire::push_varint_field(&mut state_ntf, 3, u64::from(state));
                        wire::push_varint_field(&mut state_ntf, 7, if state == 101 || state == 102 { 0 } else { 1 });
                        out.push(PacketFrame::with_seq(
                            cmd_v7_2::GADGET_STATE_NOTIFY,
                            7,
                            now,
                            state_ntf,
                        ));
                    }
                }
                WorldCommand::KillEntity { group_id, config_id } => {
                    if let Some(eid) = self.lua_entity_ids.remove(&(group_id, config_id)) {
                        self.spawned_lua_entities.remove(&(group_id, config_id));
                        out.push(Self::build_entity_disappear_notify(eid, now));
                    }
                }
                WorldCommand::AddQuestProgress { param, .. } => {
                    out.extend(self.dispatch_real_quest_event(QuestEventInput::LuaNotify(param), now));
                }
                WorldCommand::Log { group_id, msg } => {
                    eprintln!("[lua group={group_id}] {msg}");
                }
                _ => {}
            }
        }
        out
    }

    fn publish_live_state(&mut self) {
        if !self.object_world.scenes.contains_key(&3) {
            if let Some(grid) = SCENE_3_GRID.get() {
                self.object_world.insert_scene(grid.clone());
            }
        }
        let uid = self.object_world.player.uid;
        let scene_id = self.object_world.player.scene_id;
        let p = self.object_world.player.pos;
        let nearby = self
            .object_world
            .nearby_snapshot(80.0, 12)
            .into_iter()
            .map(|obj| {
                let kind = match obj.kind {
                    WorldObjectKind::Monster { monster_id, .. } => format!("Monster:{monster_id}"),
                    WorldObjectKind::Gadget { gadget_id, .. } => format!("Gadget:{gadget_id}"),
                    WorldObjectKind::Chest {
                        gadget_id,
                        primogems,
                        ..
                    } => format!("Chest:{gadget_id}({primogems}g)"),
                    WorldObjectKind::Npc { npc_id } => format!("Npc:{npc_id}"),
                    WorldObjectKind::Waypoint { point_id } => format!("Waypoint:{point_id}"),
                    WorldObjectKind::EventTrigger {
                        trigger_id,
                        quest_id,
                    } => format!("Event:{trigger_id}#{quest_id}"),
                };
                NearbyObjectSnapshot {
                    id: obj.uid.to_string(),
                    kind,
                    config_id: obj.config_id,
                    group_id: obj.group_id,
                    pos: [obj.pos.x, obj.pos.y, obj.pos.z],
                    triggered: self.object_world.player.fired_triggers.contains(&obj.uid),
                }
            })
            .collect();
        let active_quest = if !self.real_quest_engine.subs.is_empty() {
            let active_subs: Vec<String> = self
                .real_quest_engine
                .subs
                .iter()
                .filter(|s| s.state == QuestStageStatus::Active)
                .map(|s| format!("{}", s.sub_id))
                .collect();
            if active_subs.is_empty() {
                None
            } else {
                Some(format!("RealQuest active=[{}]", active_subs.join(", ")))
            }
        } else {
            self.quest_orchestrator
                .active_stage()
                .map(|s| format!("[{}] {}", s.quest_id, s.title))
        };
        if let Ok(mut guard) = LIVE_WORLD_STATE.lock() {
            *guard = Some(LiveWorldSnapshot {
                uid,
                scene_id,
                pos: [p.x, p.y, p.z],
                nearby,
                recent_rx: self.recent_rx.clone(),
                combat_telemetry: self.combat_telemetry.clone(),
                active_quest,
                in_locked_dialogue: self.in_locked_dialogue,
            });
        }
    }

    fn encode_quest_pb(main_id: u32, sub_id: u32, state: QuestStageStatus, now_sec: u64) -> Vec<u8> {
        let state_num = match state {
            QuestStageStatus::Pending => 1u64,   // UNSTARTED
            QuestStageStatus::Active => 2u64,    // UNFINISHED
            QuestStageStatus::Completed => 3u64, // FINISHED
        };
        let mut q = Vec::with_capacity(48);
        wire::push_varint_field(&mut q, 1, u64::from(sub_id));
        wire::push_varint_field(&mut q, 2, state_num);
        wire::push_varint_field(&mut q, 4, now_sec); // start_time
        wire::push_varint_field(&mut q, 6, u64::from(main_id));
        wire::push_varint_field(&mut q, 7, u64::from(sub_id)); // quest_config_id
        wire::push_varint_field(&mut q, 9, now_sec); // accept_time
        q
    }

    fn build_quest_list_notify_from_orchestrator(&self, now: u64) -> PacketFrame {
        let sec = now / 1000;
        let mut body = Vec::with_capacity(256);
        if !self.real_quest_engine.subs.is_empty() {
            for sub in &self.real_quest_engine.subs {
                if sub.state == QuestStageStatus::Pending {
                    continue;
                }
                let q = Self::encode_quest_pb(sub.main_id, sub.sub_id, sub.state, sec);
                wire::push_bytes_field(&mut body, 7, &q);
            }
        } else {
            for stage in &self.quest_orchestrator.stages {
                if stage.parent_quest_id >= 900 || stage.status == QuestStageStatus::Pending {
                    continue;
                }
                let q = Self::encode_quest_pb(
                    stage.parent_quest_id,
                    stage.quest_id,
                    stage.status,
                    sec,
                );
                wire::push_bytes_field(&mut body, 7, &q);
            }
        }
        PacketFrame::with_seq(cmd_v7_2::QUEST_LIST_NOTIFY, 2, now, body)
    }

    fn build_quest_list_update_notify_from_orchestrator(&self, now: u64) -> PacketFrame {
        let sec = now / 1000;
        let mut body = Vec::with_capacity(256);
        if !self.real_quest_engine.subs.is_empty() {
            for sub in &self.real_quest_engine.subs {
                if sub.state == QuestStageStatus::Pending {
                    continue;
                }
                let q = Self::encode_quest_pb(sub.main_id, sub.sub_id, sub.state, sec);
                wire::push_bytes_field(&mut body, 3, &q);
            }
        } else {
            for stage in &self.quest_orchestrator.stages {
                if stage.parent_quest_id >= 900 || stage.status == QuestStageStatus::Pending {
                    continue;
                }
                let q = Self::encode_quest_pb(
                    stage.parent_quest_id,
                    stage.quest_id,
                    stage.status,
                    sec,
                );
                wire::push_bytes_field(&mut body, 3, &q);
            }
        }
        PacketFrame::with_seq(cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY, 7, now, body)
    }

    fn spawn_monster_entity(
        &mut self,
        entity_id: u32,
        monster_id: u32,
        group_id: u32,
        config_id: u32,
        level: u32,
        pos_xyz: (f32, f32, f32),
        now: u64,
    ) -> PacketFrame {
        let stats = v72_monster_db().stats_for(monster_id, level);
        let (max_hp, atk, def, phys_res) = match &stats {
            Some(s) => (s.max_hp, s.atk, s.def, s.physical_res),
            None => (80.0, 15.0, 500.0, 0.1),
        };
        self.monster_states.insert(
            entity_id,
            MonsterRuntimeState {
                monster_id,
                group_id,
                config_id,
                level: level.max(1),
                pos: Vec3::new(pos_xyz.0, pos_xyz.1, pos_xyz.2),
                born_pos: Vec3::new(pos_xyz.0, pos_xyz.1, pos_xyz.2),
                cur_hp: max_hp,
                max_hp,
                atk,
                physical_res: phys_res,
                alive: true,
                aggro: false,
                last_attack_ms: 0,
                auras: teyvat_core::AuraSet::default(),
            },
        );
        Self::build_monster_appear_notify(
            entity_id,
            monster_id,
            group_id,
            config_id,
            level.max(1),
            pos_xyz,
            (max_hp, atk, def, phys_res),
            now,
        )
    }

    fn handle_monster_hit(
        &mut self,
        target_eid: u32,
        attacker_eid: u32,
        client_damage: f32,
        now: u64,
    ) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        if target_eid == attacker_eid
            || target_eid == STARTER_AVATAR_ENTITY_ID
            || target_eid == AMBER_AVATAR_ENTITY_ID
        {
            return out;
        }
        let has_anemo = self.unlocked_resonances.iter().any(|r| r == "Anemo");
        let Some((group_id, config_id, level, physical_res, alive, cur_hp_now)) = self
            .monster_states
            .get(&target_eid)
            .map(|m| (m.group_id, m.config_id, m.level, m.physical_res, m.alive, m.cur_hp))
        else {
            return out;
        };
        if !is_valid_player_hit_target(
            attacker_eid,
            target_eid,
            alive,
            cur_hp_now,
            self.last_skill_id,
            has_anemo,
        ) {
            return out;
        }
        let stats = self.compute_active_avatar_stats();
        let cur_atk = stats
            .iter()
            .find(|(k, _)| *k == 2001)
            .map(|(_, v)| *v)
            .unwrap_or(41.0); // CUR_ATTACK (2001)
        let crit_dmg = stats
            .iter()
            .find(|(k, _)| *k == 22)
            .map(|(_, v)| *v)
            .unwrap_or(0.5); // CRITICAL_HURT (22)
        let mv = v72_monster_db().traveler_normal_mv(self.hit_combo_index);
        self.hit_combo_index = (self.hit_combo_index + 1) % 5;
        let base_dmg = calculate_physical_damage(
            cur_atk,
            u32::from(self.avatar_level),
            mv,
            0.0,
            crit_dmg,
            false,
            level,
            physical_res,
        );
        let em = stats
            .iter()
            .find(|(k, _)| *k == 28)
            .map(|(_, v)| *v)
            .unwrap_or(0.0);
        let elemental_hit = if has_anemo && matches!(self.last_skill_id, Some(10067 | 10068)) {
            Some(teyvat_core::Element::Anemo)
        } else {
            None
        };

        let mut died = false;
        let mut reaction_dmg = 0.0f32;
        let mut amp_mult = 1.0f32;
        let mut flat_bonus = 0.0f32;
        let (cur_hp, max_hp, monster_id, hit_pos, prev_elem, next_elem) = {
            let m = self.monster_states.get_mut(&target_eid).expect("monster exists");
            let prev_elem = m.auras.primary.map(|a| a.element);
            if let Some(el) = elemental_hit {
                let outcome = teyvat_core::apply_element_to_aura_set(
                    &mut m.auras,
                    el,
                    1.0,
                    u32::from(self.avatar_level),
                    em,
                    teyvat_core::ReactionContext::default(),
                );
                amp_mult = outcome.amplifying_mult;
                flat_bonus = outcome.additive_flat_bonus;
                reaction_dmg = outcome.bonus_aoe_damage;
            }
            let total_dmg = ((base_dmg + flat_bonus) * amp_mult) + reaction_dmg;
            m.cur_hp = (m.cur_hp - total_dmg).max(0.0);
            if m.cur_hp <= 0.0 && m.alive {
                m.alive = false;
                m.aggro = false;
                m.auras = teyvat_core::AuraSet::default();
                died = true;
            } else if m.alive {
                m.aggro = true;
                if m.last_attack_ms == 0 {
                    m.last_attack_ms = now.saturating_sub(1500);
                }
            }
            let next_elem = m.auras.primary.map(|a| a.element);
            (m.cur_hp, m.max_hp, m.monster_id, m.pos, prev_elem, next_elem)
        };
        // Propagate group aggro to nearby camp allies in the same group_id (<= 15m)
        if !died && group_id != 0 {
            for (eid, ally) in self.monster_states.iter_mut() {
                if *eid != target_eid
                    && ally.alive
                    && ally.group_id == group_id
                    && ally.pos.dist_sq_xz(hit_pos) <= 15.0 * 15.0
                {
                    ally.aggro = true;
                    if ally.last_attack_ms == 0 {
                        ally.last_attack_ms = now.saturating_sub(1500);
                    }
                }
            }
        }
        let dmg = ((base_dmg + flat_bonus) * amp_mult) + reaction_dmg;
        if let Some(store) = &self.store {
            if let Ok(guard) = store.lock() {
                let _ = guard.append_event_log(
                    self.profile.id,
                    now / 50,
                    &teyvat_core::CoreEventKind::DamageApplied {
                        attacker_id: attacker_eid,
                        target_id: target_eid,
                        damage: dmg,
                        new_hp: cur_hp,
                    },
                );
                if died {
                    let loot = teyvat_core::loot_for_monster(monster_id, level);
                    let _ = teyvat_core::grant_monster_loot(&guard, self.profile.id, &loot, now / 50);
                }
            }
        }
        self.record_telemetry_line(format!(
            "Hit target=0x{target_eid:08x} attacker=0x{attacker_eid:08x} dmg={dmg:.1} client_dmg={client_damage:.1} hp={cur_hp:.1}/{max_hp:.1}"
        ));
        self.publish_live_state();

        // Sync monster HP bar to client (EntityFightPropUpdateNotify + EntityFightPropChangeReasonNotify)
        out.push(Self::build_entity_fight_prop_update_notify(
            target_eid, cur_hp, now,
        ));
        out.push(Self::build_entity_fight_prop_change_reason_notify(
            target_eid, -dmg, 1, now, // CHANGE_HP_SUB_AVATAR
        ));
        if reaction_dmg > 0.0 {
            out.push(Self::build_entity_fight_prop_change_reason_notify(
                target_eid,
                -reaction_dmg,
                1,
                now,
            ));
        }
        if prev_elem != next_elem {
            if let Some(old_el) = prev_elem {
                out.push(Self::build_server_buff_change_notify(
                    target_eid,
                    Self::element_buff_id(old_el),
                    false,
                    now,
                ));
            }
            if let Some(new_el) = next_elem {
                out.push(Self::build_server_buff_change_notify(
                    target_eid,
                    Self::element_buff_id(new_el),
                    true,
                    now,
                ));
            }
        }

        if died {
            out.push(Self::build_life_state_change_notify(
                attacker_eid,
                target_eid,
                2, // LIFE_DEAD
                now,
            ));
            self.pending_monster_disappears
                .push((target_eid, now + 1800));
            if let Some((drop_item_id, drop_count)) = teyvat_core::fauna_drop_for_monster(monster_id) {
                let drop_eid = 0x0402_0000 | (target_eid & 0xFFFF);
                self.world_session.gadgets.insert(
                    drop_eid,
                    teyvat_core::GadgetActor {
                        entity_id: drop_eid,
                        gadget_id: 70520001,
                        group_id,
                        config_id: drop_item_id,
                        pos: hit_pos,
                        rot_y: 0.0,
                        state: 0,
                        opened: false,
                        primogems: 0,
                        respawn_secs: None,
                        worktop_options: Vec::new(),
                    },
                );
                let mut drop_appear = Self::build_gadget_appear_notify(
                    drop_eid,
                    70520001,
                    group_id,
                    drop_item_id,
                    (hit_pos.x, hit_pos.y, hit_pos.z),
                    false,
                    now,
                );
                drop_appear.cmd_id = cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY;
                out.push(drop_appear);
                let _ = drop_count;
            }
            let lua_cmds = self.scene_lua.notify_monster_die(group_id, config_id);
            if !lua_cmds.is_empty() {
                out.extend(self.apply_lua_world_commands(lua_cmds, now));
            }
        }
        out
    }

    fn apply_monster_damage_to_avatar(
        &mut self,
        attacker_eid: u32,
        monster_id: u32,
        monster_level: u32,
        atk: f32,
        client_damage: Option<f32>,
        now: u64,
    ) -> Vec<PacketFrame> {
        let stats = self.compute_active_avatar_stats();
        let max_hp = stats
            .iter()
            .find(|(k, _)| *k == 2000)
            .map(|(_, v)| *v)
            .unwrap_or(911.791);
        let avatar_def = stats
            .iter()
            .find(|(k, _)| *k == 7)
            .map(|(_, v)| *v)
            .unwrap_or(57.225);
        let m_term = (monster_level as f32) + 100.0;
        let a_term = (f32::from(self.avatar_level) + 100.0) * (1.0 + avatar_def / 500.0);
        let def_mult = m_term / (m_term + a_term);
        let expected = (atk * 1.0 * def_mult).max(1.0);
        let dmg = match client_damage {
            Some(cd) if cd > 0.0 && cd <= atk * 2.5 => cd,
            _ => expected,
        };
        let mut av = self.active_avatar();
        let mut cur_hp = (av.hp as f32).min(max_hp);
        cur_hp = (cur_hp - dmg).max(0.0);
        av.hp = cur_hp as u32;
        if let Some(store) = &self.store {
            if let Ok(guard) = store.lock() {
                let _ = guard.upsert_avatar(self.profile.id, &av);
                let _ = guard.append_event_log(
                    self.profile.id,
                    now / 50,
                    &teyvat_core::CoreEventKind::DamageApplied {
                        attacker_id: attacker_eid,
                        target_id: STARTER_AVATAR_ENTITY_ID,
                        damage: dmg,
                        new_hp: cur_hp,
                    },
                );
            }
        }
        self.record_telemetry_line(format!(
            "AvatarHit target=0x{STARTER_AVATAR_ENTITY_ID:08x} attacker=0x{attacker_eid:08x} dmg={dmg:.1} hp={cur_hp:.1}"
        ));
        self.publish_live_state();
        let mut out = vec![
            Self::build_entity_fight_prop_update_notify(STARTER_AVATAR_ENTITY_ID, cur_hp, now),
            Self::build_entity_fight_prop_change_reason_notify(
                STARTER_AVATAR_ENTITY_ID,
                -dmg,
                2, // CHANGE_HP_SUB_MONSTER
                now,
            ),
        ];
        if cur_hp <= 0.0 {
            out.push(Self::build_avatar_life_state_change_notify(
                attacker_eid,
                STARTER_AVATAR_GUID,
                2, // LIFE_DEAD
                1, // PLAYER_DIE_KILL_BY_MONSTER
                now,
            ));
            out.push(Self::build_life_state_change_with_die_type(
                attacker_eid,
                STARTER_AVATAR_ENTITY_ID,
                2, // LIFE_DEAD
                1, // PLAYER_DIE_KILL_BY_MONSTER
                now,
            ));
            out.push(Self::build_world_player_die_notify(1, monster_id, attacker_eid));
        }
        out
    }

    fn tick_monster_counter_attacks(&mut self, player_pos: Vec3, now: u64) -> Vec<PacketFrame> {
        // Leash monsters that are > 35m away from their camp spawn point
        for m in self.monster_states.values_mut() {
            if m.alive && m.aggro && player_pos.dist_sq_xz(m.born_pos) > 35.0 * 35.0 {
                m.aggro = false;
            }
        }
        if self.active_avatar().hp == 0 {
            return Vec::new();
        }
        let mut attackers: Vec<(u32, u32, u32, f32)> = self
            .monster_states
            .iter()
            .filter(|(_, m)| {
                m.alive
                    && m.aggro
                    && now >= m.last_attack_ms.saturating_add(2500)
                    && m.pos.dist_sq_xz(player_pos) <= 5.5 * 5.5
            })
            .map(|(&eid, m)| (eid, m.monster_id, m.level, m.atk))
            .collect();
        attackers.sort_by_key(|(eid, _, _, _)| *eid);

        let mut out = Vec::new();
        for (eid, monster_id, level, atk) in attackers {
            if self.active_avatar().hp == 0 {
                break;
            }
            if let Some(m) = self.monster_states.get_mut(&eid) {
                m.last_attack_ms = now;
            }
            out.extend(self.apply_monster_damage_to_avatar(
                eid,
                monster_id,
                level,
                atk,
                None,
                now,
            ));
        }
        out
    }

    fn handle_being_hit_event(
        &mut self,
        attacker_eid: u32,
        target_eid: u32,
        client_damage: f32,
        now: u64,
    ) -> Vec<PacketFrame> {
        if target_eid == STARTER_AVATAR_ENTITY_ID && (attacker_eid >> 24) == 0x02 {
            // Monster hitting player avatar (never self-damage or friendly fire)
            let monster_info = self
                .monster_states
                .get_mut(&attacker_eid)
                .filter(|m| m.alive)
                .map(|m| {
                    m.aggro = true;
                    m.last_attack_ms = now;
                    (m.monster_id, m.level, m.atk)
                });
            let Some((monster_id, monster_level, atk)) = monster_info else {
                return Vec::new();
            };
            return self.apply_monster_damage_to_avatar(
                attacker_eid,
                monster_id,
                monster_level,
                atk,
                Some(client_damage),
                now,
            );
        }
        self.handle_monster_hit(target_eid, attacker_eid, client_damage, now)
    }

    pub(crate) fn build_entity_fight_prop_pair_notify(
        entity_id: u32,
        prop_id: u32,
        value: f32,
        now: u64,
    ) -> PacketFrame {
        let mut body = Vec::with_capacity(24);
        wire::push_varint_field(&mut body, 5, u64::from(entity_id));
        wire::push_map_u32_f32(&mut body, 10, prop_id, value);
        PacketFrame::with_seq(cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY, 7, now, body)
    }

    pub(crate) fn build_entity_fight_prop_update_notify(
        entity_id: u32,
        cur_hp: f32,
        now: u64,
    ) -> PacketFrame {
        Self::build_entity_fight_prop_pair_notify(entity_id, 1010, cur_hp, now) // FIGHT_PROP_CUR_HP
    }

    fn element_buff_id(element: teyvat_core::Element) -> u32 {
        match element {
            teyvat_core::Element::Pyro => 10001,
            teyvat_core::Element::Hydro => 10002,
            teyvat_core::Element::Electro => 10003,
            teyvat_core::Element::Cryo => 10004,
            teyvat_core::Element::Anemo => 10005,
            teyvat_core::Element::Geo => 10006,
            teyvat_core::Element::Dendro => 10007,
        }
    }

    pub(crate) fn build_server_buff_change_notify(
        entity_id: u32,
        buff_id: u32,
        is_add: bool,
        now: u64,
    ) -> PacketFrame {
        let mut buff = Vec::with_capacity(24);
        let buff_uid = (u64::from(entity_id) & 0x00FF_FFFF) * 100 + u64::from(buff_id % 100);
        wire::push_varint_field(&mut buff, 1, buff_uid); // server_buff_uid
        wire::push_varint_field(&mut buff, 2, u64::from(buff_id)); // server_buff_id
        wire::push_varint_field(&mut buff, 3, 2); // SERVER_BUFF_TOWER / ENTITY
        wire::push_varint_field(&mut buff, 4, 1); // instanced_modifier_id
        wire::push_varint_field(&mut buff, 5, u64::from(is_add)); // is_modifier_added

        let mut body = Vec::with_capacity(40);
        wire::push_varint_field(&mut body, 4, if is_add { 0 } else { 1 }); // ADD=0, DEL=1
        wire::push_varint_field(&mut body, 11, u64::from(entity_id)); // entity_id_list
        wire::push_bytes_field(&mut body, 12, &buff); // server_buff_list
        PacketFrame::with_seq(cmd_v7_2::SERVER_BUFF_CHANGE_NOTIFY, 7, now, body)
    }

    fn build_entity_fight_prop_change_reason_notify(
        entity_id: u32,
        prop_delta: f32,
        change_hp_reason: u64,
        now: u64,
    ) -> PacketFrame {
        let mut body = Vec::with_capacity(32);
        wire::push_varint_field(&mut body, 1, 0); // PROP_CHANGE_NONE
        wire::push_varint_field(&mut body, 2, change_hp_reason);
        wire::push_varint_field(&mut body, 8, u64::from(entity_id));
        wire::push_f32_field(&mut body, 10, prop_delta);
        wire::push_varint_field(&mut body, 15, 1010); // FIGHT_PROP_CUR_HP
        PacketFrame::with_seq(
            cmd_v7_2::ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY,
            7,
            now,
            body,
        )
    }

    pub(crate) fn build_life_state_change_notify(
        source_entity_id: u32,
        entity_id: u32,
        life_state: u64,
        now: u64,
    ) -> PacketFrame {
        let mut body = Vec::with_capacity(24);
        wire::push_varint_field(&mut body, 4, u64::from(entity_id));
        wire::push_varint_field(&mut body, 7, u64::from(source_entity_id));
        wire::push_varint_field(&mut body, 10, life_state); // LIFE_DEAD = 2
        PacketFrame::with_seq(cmd_v7_2::LIFE_STATE_CHANGE_NOTIFY, 7, now, body)
    }

    fn build_life_state_change_with_die_type(
        source_entity_id: u32,
        entity_id: u32,
        life_state: u64,
        die_type: u64,
        now: u64,
    ) -> PacketFrame {
        let mut body = Vec::with_capacity(32);
        wire::push_varint_field(&mut body, 4, u64::from(entity_id));
        wire::push_varint_field(&mut body, 7, u64::from(source_entity_id));
        wire::push_varint_field(&mut body, 9, die_type);
        wire::push_varint_field(&mut body, 10, life_state);
        PacketFrame::with_seq(cmd_v7_2::LIFE_STATE_CHANGE_NOTIFY, 7, now, body)
    }

    fn build_avatar_life_state_change_notify(
        source_entity_id: u32,
        avatar_guid: u64,
        life_state: u64,
        die_type: u64,
        now: u64,
    ) -> PacketFrame {
        let mut body = Vec::with_capacity(32);
        wire::push_varint_field(&mut body, 1, u64::from(source_entity_id));
        wire::push_varint_field(&mut body, 3, die_type);
        wire::push_varint_field(&mut body, 11, life_state);
        wire::push_varint_field(&mut body, 12, avatar_guid);
        PacketFrame::with_seq(cmd_v7_2::AVATAR_LIFE_STATE_CHANGE_NOTIFY, 7, now, body)
    }

    fn build_world_player_die_notify(
        die_type: u64,
        monster_id: u32,
        murderer_entity_id: u32,
    ) -> PacketFrame {
        let mut body = Vec::with_capacity(24);
        wire::push_varint_field(&mut body, 5, die_type);
        if monster_id != 0 {
            wire::push_varint_field(&mut body, 8, u64::from(monster_id));
        }
        if murderer_entity_id != 0 {
            wire::push_varint_field(&mut body, 20002, u64::from(murderer_entity_id));
        }
        PacketFrame::with_seq(cmd_v7_2::WORLD_PLAYER_DIE_NOTIFY, 0, 0, body)
    }

    fn apply_avatar_environmental_damage(
        &mut self,
        dmg: f32,
        change_hp_reason: u64,
        die_type: u64,
        now: u64,
    ) -> Vec<PacketFrame> {
        let max_hp = self
            .compute_active_avatar_stats()
            .into_iter()
            .find(|(k, _)| *k == 2000)
            .map(|(_, v)| v)
            .unwrap_or(911.791);
        let mut av = self.active_avatar();
        let prev_hp = (av.hp as f32).min(max_hp);
        let new_hp = (prev_hp - dmg).max(0.0);
        av.hp = new_hp as u32;
        if let Some(store) = &self.store {
            if let Ok(guard) = store.lock() {
                let _ = guard.upsert_avatar(self.profile.id, &av);
            }
        }
        self.record_telemetry_line(format!(
            "EnvDmg die_type={die_type} dmg={dmg:.1} hp={new_hp:.1}/{max_hp:.1}"
        ));
        self.publish_live_state();

        let mut out = vec![
            Self::build_entity_fight_prop_update_notify(STARTER_AVATAR_ENTITY_ID, new_hp, now),
            Self::build_entity_fight_prop_change_reason_notify(
                STARTER_AVATAR_ENTITY_ID,
                -dmg,
                change_hp_reason,
                now,
            ),
        ];
        if new_hp <= 0.0 {
            out.push(Self::build_avatar_life_state_change_notify(
                STARTER_AVATAR_ENTITY_ID,
                STARTER_AVATAR_GUID,
                2, // LIFE_DEAD
                die_type,
                now,
            ));
            out.push(Self::build_life_state_change_with_die_type(
                STARTER_AVATAR_ENTITY_ID,
                STARTER_AVATAR_ENTITY_ID,
                2, // LIFE_DEAD
                die_type,
                now,
            ));
            out.push(Self::build_world_player_die_notify(die_type, 0, 0));
        }
        out
    }

    fn apply_fall_and_drown_check(
        &mut self,
        pos_y: f32,
        speed_y: f32,
        motion_state: u32,
        now: u64,
    ) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        if self.active_avatar().hp == 0 {
            self.air_peak_y = None;
            self.monitor_landing_event = false;
            self.cached_landing_speed = 0.0;
            return out;
        }
        // Track airborne peak Y during jumps/falls (11..=13, 19); reset on glide/climb/swim/dash
        if matches!(motion_state, 11 | 12 | 13 | 19) {
            self.air_peak_y = Some(self.air_peak_y.map_or(pos_y, |p| p.max(pos_y)));
        } else if matches!(motion_state, 6..=10 | 14..=18) {
            self.air_peak_y = None;
            self.monitor_landing_event = false;
            self.cached_landing_speed = 0.0;
        }

        // MOTION_LAND_SPEED (38)
        if motion_state == 38 {
            self.cached_landing_speed = speed_y;
            self.cached_landing_time_ms = now;
            self.monitor_landing_event = true;
        } else if motion_state == 20
            || (self.air_peak_y.is_some() && (1..=5).contains(&motion_state))
        {
            let drop_h = self.air_peak_y.map(|p| p - pos_y).unwrap_or(0.0);
            let allow_speed_fall = (self.air_peak_y.is_none() && motion_state == 20) || drop_h >= 6.0;
            let speed_factor: f32 = if allow_speed_fall
                && self.monitor_landing_event
                && now.saturating_sub(self.cached_landing_time_ms) <= 1500
            {
                if self.cached_landing_speed < -28.0 {
                    1.0
                } else if self.cached_landing_speed < -25.0 {
                    0.66
                } else if self.cached_landing_speed < -21.5 {
                    0.45
                } else if self.cached_landing_speed < -18.0 {
                    0.25
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let height_factor: f32 = if drop_h >= 28.0 {
                1.0
            } else if drop_h >= 22.0 {
                0.66
            } else if drop_h >= 16.0 {
                0.35
            } else if drop_h >= 12.0 {
                0.18
            } else {
                0.0
            };
            self.monitor_landing_event = false;
            self.air_peak_y = None;
            self.cached_landing_speed = 0.0;
            let factor = speed_factor.max(height_factor);
            if factor > 0.0 {
                let max_hp = self
                    .compute_active_avatar_stats()
                    .into_iter()
                    .find(|(k, _)| *k == 2000)
                    .map(|(_, v)| v)
                    .unwrap_or(911.791);
                out.extend(self.apply_avatar_environmental_damage(
                    max_hp * factor,
                    5, // CHANGE_HP_SUB_FALL
                    3, // PLAYER_DIE_FALL
                    now,
                ));
            }
        }

        // Drowning: swimming (14..=17) with 0 stamina remaining
        if (14..=17).contains(&motion_state)
            && self.object_world.player.stamina == 0
            && self.active_avatar().hp > 0
        {
            let max_hp = self
                .compute_active_avatar_stats()
                .into_iter()
                .find(|(k, _)| *k == 2000)
                .map(|(_, v)| v)
                .unwrap_or(911.791);
            out.extend(self.apply_avatar_environmental_damage(
                max_hp,
                6, // CHANGE_HP_SUB_DRAWN
                4, // PLAYER_DIE_DRAWN
                now,
            ));
        }
        out
    }

    fn drain_monster_disappears(&mut self, now: u64) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        let mut remaining = Vec::new();
        for (entity_id, due) in std::mem::take(&mut self.pending_monster_disappears) {
            if now >= due {
                out.push(Self::build_entity_disappear_notify(entity_id, now));
            } else {
                remaining.push((entity_id, due));
            }
        }
        self.pending_monster_disappears = remaining;
        out
    }

    pub(crate) fn build_monster_appear_notify(
        entity_id: u32,
        monster_id: u32,
        group_id: u32,
        config_id: u32,
        level: u32,
        pos_xyz: (f32, f32, f32),
        stats: (f32, f32, f32, f32),
        now: u64,
    ) -> PacketFrame {
        let mut monster = Vec::with_capacity(48);
        wire::push_varint_field(&mut monster, 1, u64::from(monster_id));
        wire::push_varint_field(&mut monster, 2, u64::from(group_id));
        wire::push_varint_field(&mut monster, 3, u64::from(config_id));
        wire::push_varint_field(&mut monster, 5, 1); // authority_peer_id
        wire::push_varint_field(&mut monster, 12, 1); // MONSTER_BORN_DEFAULT
        wire::push_varint_field(&mut monster, 13, 3); // block_id

        let pos = wire::encode_vector(pos_xyz.0, pos_xyz.1, pos_xyz.2);
        let rot = wire::encode_vector(0.0, 163.116, 0.0);
        let speed = wire::encode_vector(0.0, 0.0, 0.0);
        let mut motion = Vec::with_capacity(64);
        wire::push_bytes_field(&mut motion, 1, &pos);
        wire::push_bytes_field(&mut motion, 2, &rot);
        wire::push_bytes_field(&mut motion, 3, &speed);

        let mut ai_info = Vec::with_capacity(8);
        wire::push_varint_field(&mut ai_info, 8, 1); // is_ai_open = true

        let mut authority = Vec::with_capacity(48);
        wire::push_bytes_field(&mut authority, 1, &[]);
        wire::push_bytes_field(&mut authority, 2, &[]);
        wire::push_bytes_field(&mut authority, 3, &ai_info);
        wire::push_bytes_field(&mut authority, 4, &pos);

        let mut prop_val = Vec::with_capacity(16);
        wire::push_varint_field(&mut prop_val, 1, 4001); // PROP_LEVEL
        wire::push_varint_field(&mut prop_val, 2, u64::from(level));
        wire::push_varint_field(&mut prop_val, 4, u64::from(level));
        let mut prop_pair = Vec::with_capacity(24);
        wire::push_varint_field(&mut prop_pair, 1, 4001);
        wire::push_bytes_field(&mut prop_pair, 2, &prop_val);

        let mut entity = Vec::with_capacity(160);
        wire::push_varint_field(&mut entity, 1, 2); // PROT_ENTITY_MONSTER
        wire::push_varint_field(&mut entity, 2, u64::from(entity_id));
        wire::push_bytes_field(&mut entity, 4, &motion);
        wire::push_bytes_field(&mut entity, 5, &prop_pair);
        wire::push_varint_field(&mut entity, 7, 1); // LIFE_ALIVE
        wire::push_bytes_field(&mut entity, 9, &[]);
        wire::push_bytes_field(&mut entity, 11, &monster);
        let (max_hp, atk, def, phys_res) = stats;
        wire::push_map_u32_f32(&mut entity, 6, 1, max_hp); // BASE_HP
        wire::push_map_u32_f32(&mut entity, 6, 4, atk); // BASE_ATTACK
        wire::push_map_u32_f32(&mut entity, 6, 7, def); // BASE_DEFENSE
        wire::push_map_u32_f32(&mut entity, 6, 29, phys_res); // PHYSICAL_SUB_HURT
        wire::push_map_u32_f32(&mut entity, 6, 1010, max_hp); // CUR_HP
        wire::push_map_u32_f32(&mut entity, 6, 2000, max_hp); // MAX_HP
        wire::push_map_u32_f32(&mut entity, 6, 2001, atk); // CUR_ATTACK
        wire::push_map_u32_f32(&mut entity, 6, 2002, def); // CUR_DEFENSE
        wire::push_bytes_field(&mut entity, 19, &[]);
        wire::push_bytes_field(&mut entity, 21, &authority);

        let mut appear = Vec::with_capacity(180);
        wire::push_bytes_field(&mut appear, 2, &entity);
        wire::push_varint_field(&mut appear, 9, 1); // VISION_MEET
        PacketFrame::with_seq(cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY, 7, now, appear)
    }

    fn tick_prologue_spatial_triggers(&mut self, pos: Vec3, now: u64) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        if self.scene_id != 3 {
            return out;
        }
        let is_active = |sub_id: u32, engine: &RealQuestEngine| {
            engine
                .subs
                .iter()
                .any(|s| s.sub_id == sub_id && s.state == teyvat_core::QuestStageStatus::Active)
        };
        // Q351FirstQuest (2737.866, 194.600, -1709.313) — 13.3m from spawn; wait for player approach (4.5m)
        if pos.dist_sq_xz(Vec3::new(2737.866, 194.600, -1709.313)) <= 4.5 * 4.5 {
            if is_active(35104, &self.real_quest_engine) {
                out.extend(self.dispatch_real_quest_event(QuestEventInput::FinishPlot(35104), now));
            } else if is_active(35100, &self.real_quest_engine) {
                out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1053), now));
                out.extend(self.dispatch_real_quest_event(QuestEventInput::FinishPlot(35100), now));
            }
        }
        // Path toward Hydro Slime (scene3_group133003429.lua: 2701.025, 194.500, -1663.234)
        if pos.dist_sq_xz(Vec3::new(2701.025, 194.500, -1663.234)) <= 16.0 * 16.0 {
            if is_active(35107, &self.real_quest_engine) {
                out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1101), now));
            }
            if is_active(35101, &self.real_quest_engine) {
                out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1100), now));
            }
        }
        // Q351FirstClimb (2622.897, 209.316, -1608.611) — first climbable cliff
        if pos.dist_sq_xz(Vec3::new(2622.897, 209.316, -1608.611)) <= 10.0 * 10.0
            && (is_active(35105, &self.real_quest_engine)
                || is_active(35103, &self.real_quest_engine))
        {
            out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1016), now));
        }
        // Q351ClimbEnd (2617.104, 216.082, -1604.167) — top of the first climb
        if pos.y >= 214.0
            && pos.dist_sq_xz(Vec3::new(2617.104, 216.082, -1604.167)) <= 8.0 * 8.0
            && is_active(35102, &self.real_quest_engine)
        {
            out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1017), now));
        }
        // Q352View cliff overlook (along ridge toward Starfell Lake, z >= -1575.0)
        if pos.z >= -1575.0 && pos.x >= 2450.0 && pos.x <= 2700.0 {
            if is_active(35200, &self.real_quest_engine) {
                out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1021), now));
            } else if is_active(35201, &self.real_quest_engine) {
                out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1001), now));
                out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1095), now));
            }
        }
        // Q352 Statue of the Seven approach (2566.12, 214.09, -1323.47)
        if pos.dist_sq_xz(Vec3::new(2566.12, 214.09, -1323.47)) <= 25.0 * 25.0
            && is_active(35204, &self.real_quest_engine)
        {
            out.extend(self.dispatch_real_quest_event(QuestEventInput::TriggerFire(1003), now));
        }
        out
    }

    fn dispatch_real_quest_event(&mut self, ev: QuestEventInput, now: u64) -> Vec<PacketFrame> {
        let mut out = Vec::new();
        let tick = self.real_quest_engine.on_event(&ev);
        if tick.changed_subs.is_empty() {
            return out;
        }

        let sec = now / 1000;
        let mut update_body = Vec::with_capacity(128);
        for &(main_id, sub_id, st) in &tick.changed_subs {
            let q = Self::encode_quest_pb(main_id, sub_id, st, sec);
            wire::push_bytes_field(&mut update_body, 3, &q);
        }
        out.push(PacketFrame::with_seq(
            cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY,
            7,
            now,
            update_body,
        ));

        for effect in tick.effects {
            match effect {
                QuestFinishEffect::UnlockPoint(scene_id, point_id) => {
                    if !self.unlocked_points.contains(&point_id) {
                        self.unlocked_points.push(point_id);
                    }
                    let mut ntf = Vec::new();
                    wire::push_varint_field(&mut ntf, 4, u64::from(point_id));
                    wire::push_varint_field(&mut ntf, 9, u64::from(scene_id));
                    out.push(PacketFrame::with_seq(
                        cmd_v7_2::SCENE_POINT_UNLOCK_NOTIFY,
                        7,
                        now,
                        ntf,
                    ));
                }
                QuestFinishEffect::GrantAnemoElement => {
                    if !self.unlocked_resonances.iter().any(|r| r == "Anemo") {
                        self.unlocked_resonances.push("Anemo".to_string());
                        out.push(self.build_skill_depot_change_notify(now, 7));
                        out.push(self.build_fight_prop_update_notify(STARTER_AVATAR_GUID, now));
                    }
                }
                QuestFinishEffect::GrantAvatar(avatar_id) => {
                    if avatar_id == AMBER_AVATAR_ID && !self.amber_unlocked {
                        self.amber_unlocked = true;
                        let [add_ntf, team_ntf] = self.build_amber_join_notifies(now);
                        out.push(add_ntf);
                        out.push(team_ntf);
                    }
                }
                QuestFinishEffect::RefreshGroupSuite(3, 133003429, 1) => {
                    // Hydro Slime along the beach-to-waypoint path (scene3_group133003429.lua)
                    if self.spawned_lua_entities.insert((133003429, 1430)) {
                        let eid = 0x0200_1430;
                        self.lua_entity_ids.insert((133003429, 1430), eid);
                        out.push(self.spawn_monster_entity(
                            eid,
                            20011001,
                            133003429,
                            1430,
                            2,
                            (2701.025, 194.500, -1663.234),
                            now,
                        ));
                    }
                    out.extend(self.stream_scene_grid_spawns(self.object_world.player.pos, now));
                }
                QuestFinishEffect::SetOpenState(..)
                | QuestFinishEffect::UnlockArea(..)
                | QuestFinishEffect::RefreshGroupSuite(..) => {}
            }
        }

        self.save_world_dat();
        out
    }

    fn build_amber_join_notifies(&self, now: u64) -> [PacketFrame; 2] {
        let amber_rec = AvatarRecord {
            avatar_id: AMBER_AVATAR_ID,
            level: 1,
            exp: 0,
            ascension: 0,
            hp: 912,
            energy: 40,
            constellation: 0,
            skill_levels_json: "{}".to_string(),
        };
        let mut amber_info =
            wire::encode_avatar_info(&amber_rec, AMBER_AVATAR_GUID, STARTER_BOW_GUID);
        for skill_id in [10041u32, 10032, 10017] {
            wire::push_map_u32_u32(&mut amber_info, 15, skill_id, 1);
        }
        let excel = Self::build_avatar_excel_info(AMBER_AVATAR_ID);
        wire::push_bytes_field(&mut amber_info, 26, &excel);

        let mut add_body = Vec::with_capacity(256);
        wire::push_bytes_field(&mut add_body, 4, &amber_info);
        wire::push_varint_field(&mut add_body, 6, 1); // is_in_team = true

        let mut team_update = Vec::with_capacity(128);
        let (_, traveler_scene_avatar, _) = self.build_scene_avatar_payloads();
        for (guid, entity_id, scene_av_opt) in [
            (
                STARTER_AVATAR_GUID,
                STARTER_AVATAR_ENTITY_ID,
                Some(traveler_scene_avatar),
            ),
            (AMBER_AVATAR_GUID, AMBER_AVATAR_ENTITY_ID, None),
        ] {
            let mut sta = Vec::with_capacity(96);
            wire::push_varint_field(&mut sta, 2, u64::from(self.profile.uid));
            wire::push_varint_field(&mut sta, 4, guid);
            wire::push_varint_field(&mut sta, 5, u64::from(self.scene_id));
            wire::push_varint_field(&mut sta, 7, u64::from(entity_id));
            wire::push_varint_field(&mut sta, 8, u64::from(STARTER_WEAPON_ENTITY_ID));
            wire::push_varint_field(&mut sta, 10, 1); // is_player_cur_avatar / on_scene
            if let Some(sav) = scene_av_opt {
                wire::push_bytes_field(&mut sta, 3, &sav);
            }
            wire::push_bytes_field(&mut team_update, 5, &sta);
        }
        wire::push_varint_field(&mut team_update, 13, 0); // is_in_mp = false

        [
            PacketFrame::with_seq(cmd_v7_2::AVATAR_ADD_NOTIFY, 7, now, add_body),
            PacketFrame::with_seq(cmd_v7_2::SCENE_TEAM_UPDATE_NOTIFY, 7, now, team_update),
        ]
    }

    fn build_player_data_notify(&self, now: u64) -> PacketFrame {
        let mut body = Vec::with_capacity(128);
        wire::push_varint_field(&mut body, 5, 1); // region_id = 1
        wire::push_prop_map_entry(&mut body, 6, 10002, 50_000); // PROP_MAX_SPRING_VOLUME
        wire::push_prop_map_entry(&mut body, 6, 10003, 50_000); // PROP_CUR_SPRING_VOLUME
        wire::push_prop_map_entry(&mut body, 6, 10004, 1); // PROP_IS_SPRING_AUTO_USE = 1
        wire::push_prop_map_entry(&mut body, 6, 10005, 50); // PROP_SPRING_AUTO_USE_PERCENT
        wire::push_prop_map_entry(&mut body, 6, 10006, if self.has_glider { 1 } else { 0 }); // PROP_IS_FLYABLE
        wire::push_prop_map_entry(&mut body, 6, 10009, 1); // PROP_IS_TRANSFERABLE = 1
        wire::push_prop_map_entry(&mut body, 6, 10010, 10_000); // PROP_MAX_STAMINA = 10000
        wire::push_prop_map_entry(&mut body, 6, 10011, 10_000); // PROP_CUR_PERSIST_STAMINA = 10000
        wire::push_prop_map_entry(&mut body, 6, 10013, 1); // PROP_PLAYER_LEVEL = 1
        wire::push_prop_map_entry(&mut body, 6, 10014, 0); // PROP_PLAYER_EXP = 0
        wire::push_prop_map_entry(&mut body, 6, 10015, 1_600); // PROP_PLAYER_HCOIN
        wire::push_prop_map_entry(&mut body, 6, 10016, 100_000); // PROP_PLAYER_SCOIN
        wire::push_prop_map_entry(&mut body, 6, 10017, 2); // PROP_PLAYER_MP_SETTING_TYPE
        wire::push_prop_map_entry(&mut body, 6, 10018, 1); // PROP_IS_MP_MODE_AVAILABLE
        wire::push_prop_map_entry(&mut body, 6, 10019, 0); // PROP_PLAYER_WORLD_LEVEL = 0
        wire::push_prop_map_entry(&mut body, 6, 10020, 200); // PROP_PLAYER_RESIN = 200
        wire::push_varint_field(&mut body, 7, 1); // is_first_login_today
        wire::push_bytes_field(&mut body, 8, self.profile.player_name.as_bytes());
        wire::push_varint_field(&mut body, 13, now);
        PacketFrame::with_seq(cmd_v7_2::PLAYER_DATA_NOTIFY, 2, now, body)
    }

    fn build_store_notifies(&self, now: u64) -> [PacketFrame; 2] {
        let mut limit_body = Vec::with_capacity(48);
        wire::push_varint_field(&mut limit_body, 1, 1800); // reliquary_count_limit
        wire::push_varint_field(&mut limit_body, 2, 30000); // weight_limit
        wire::push_varint_field(&mut limit_body, 5, 2000); // furniture_count_limit
        wire::push_varint_field(&mut limit_body, 6, 1); // store_type = STORE_PACK
        wire::push_varint_field(&mut limit_body, 9, 2000); // weapon_count_limit
        wire::push_varint_field(&mut limit_body, 14, 2000); // material_count_limit
        let limit_frame =
            PacketFrame::with_seq(cmd_v7_2::STORE_WEIGHT_LIMIT_NOTIFY, 2, now, limit_body);

        let mut store_body = Vec::with_capacity(128);
        let starter_weapon =
            wire::encode_weapon_store_item(STARTER_WEAPON_ITEM_ID, STARTER_WEAPON_GUID, 1, 0);
        wire::push_bytes_field(&mut store_body, 2, &starter_weapon);
        let starter_bow =
            wire::encode_weapon_store_item(STARTER_BOW_ITEM_ID, STARTER_BOW_GUID, 1, 0);
        wire::push_bytes_field(&mut store_body, 2, &starter_bow);
        for (idx, (mat_id, count)) in [(104001u32, 50u32), (104002, 20), (104003, 10)]
            .into_iter()
            .enumerate()
        {
            let mat = Self::encode_material_store_item(
                mat_id,
                0x0400_0000_0001_0000 + idx as u64,
                count,
            );
            wire::push_bytes_field(&mut store_body, 2, &mat);
        }
        wire::push_varint_field(&mut store_body, 8, 30000);
        wire::push_varint_field(&mut store_body, 14, 1); // STORE_PACK
        let store_frame = PacketFrame::with_seq(cmd_v7_2::PLAYER_STORE_NOTIFY, 2, now, store_body);

        [limit_frame, store_frame]
    }

    pub(crate) fn active_avatar(&self) -> AvatarRecord {
        let avatars = self
            .store
            .as_ref()
            .and_then(|s| s.lock().ok())
            .and_then(|g| g.list_avatars(self.profile.id).ok())
            .unwrap_or_default();
        let mut av = if let Some(chosen) = self.chosen_avatar_id {
            avatars
                .iter()
                .find(|a| a.avatar_id == chosen)
                .cloned()
                .unwrap_or(AvatarRecord {
                    avatar_id: chosen,
                    level: self.avatar_level,
                    exp: self.avatar_exp,
                    ascension: 0,
                    constellation: 0,
                    hp: 912,
                    energy: 0,
                    skill_levels_json: "{}".to_string(),
                })
        } else if let Some(traveler) = avatars
            .iter()
            .find(|a| a.avatar_id == 10000007 || a.avatar_id == 10000005)
        {
            traveler.clone()
        } else {
            avatars
                .into_iter()
                .next()
                .unwrap_or(AvatarRecord {
                    avatar_id: 10000005,
                    level: self.avatar_level,
                    exp: self.avatar_exp,
                    ascension: 0,
                    constellation: 0,
                    hp: 912,
                    energy: 0,
                    skill_levels_json: "{}".to_string(),
                })
        };
        av.level = av.level.max(self.avatar_level);
        av.exp = av.exp.max(self.avatar_exp);
        av
    }

    fn build_avatar_excel_info(avatar_id: u32) -> Vec<u8> {
        let (prefab, prefab_rem, ctrl, ctrl_rem, combat) = if avatar_id == 10000007 {
            (
                3_359_644_857_405_034_642u64,
                16_695_703_219_052_983_255u64,
                16_225_375_008_636_309_679u64,
                10_761_479_833_682_941_080u64,
                6_539_404_732_335_195_385u64,
            )
        } else {
            (
                15_226_614_807_408_239_869u64,
                12_536_773_066_255_941_804u64,
                17_650_043_375_074_422_160u64,
                10_948_695_505_325_057_441u64,
                17_235_148_253_593_515_976u64,
            )
        };
        let mut out = Vec::with_capacity(64);
        wire::push_varint_field(&mut out, 1, prefab);
        wire::push_varint_field(&mut out, 2, prefab_rem);
        wire::push_varint_field(&mut out, 3, ctrl);
        wire::push_varint_field(&mut out, 4, ctrl_rem);
        wire::push_varint_field(&mut out, 5, combat);
        out
    }

    fn build_limited_region_info() -> Vec<u8> {
        let mut lr = Vec::with_capacity(32);
        for id in [31001u64, 31001001, 31017, 31028, 33001, 33002, 31030] {
            wire::push_varint_field(&mut lr, 10, id);
        }
        lr
    }

    pub(crate) fn build_scene_avatar_payloads(&self) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let avatar = self.active_avatar();
        let (eq_weapon_guid, eq_weapon_id) = self.equipped_weapon;
        let mut avatar_info = wire::encode_avatar_info(&avatar, STARTER_AVATAR_GUID, eq_weapon_guid);
        let computed_stats = self.compute_active_avatar_stats();
        for (k, v) in computed_stats {
            wire::push_map_u32_f32(&mut avatar_info, 7, k, v);
        }
        wire::push_map_u32_f32(&mut avatar_info, 7, 2002, computed_stats[5].1); // CUR_DEFENSE
        for &(rel_guid, _) in self.equipped_reliquaries.values() {
            wire::push_varint_field(&mut avatar_info, 5, rel_guid);
        }
        let has_anemo = self.unlocked_resonances.iter().any(|r| r == "Anemo");
        let is_lumine = avatar.avatar_id == 10000007;
        let (depot, skills) = Self::traveler_depot_and_skills(is_lumine, has_anemo);
        for &skill_id in skills {
            wire::push_map_u32_u32(&mut avatar_info, 15, skill_id, 1); // AvatarInfo.skill_level_map
        }
        wire::push_varint_field(&mut avatar_info, 11, depot); // override skill_depot_id
        let excel_info = Self::build_avatar_excel_info(avatar.avatar_id);
        wire::push_bytes_field(&mut avatar_info, 26, &excel_info); // AvatarInfo.excel_info

        let mut weapon = Vec::with_capacity(48);
        wire::push_varint_field(&mut weapon, 1, u64::from(STARTER_WEAPON_ENTITY_ID));
        wire::push_varint_field(&mut weapon, 2, 50_000_000 + u64::from(eq_weapon_id)); // gadget_id
        wire::push_varint_field(&mut weapon, 3, u64::from(eq_weapon_id)); // item_id
        wire::push_varint_field(&mut weapon, 4, eq_weapon_guid);
        wire::push_varint_field(&mut weapon, 5, 1); // level

        let mut scene_avatar = Vec::with_capacity(128);
        wire::push_varint_field(&mut scene_avatar, 1, u64::from(self.profile.uid));
        wire::push_varint_field(&mut scene_avatar, 2, u64::from(avatar.avatar_id));
        wire::push_varint_field(&mut scene_avatar, 3, STARTER_AVATAR_GUID);
        wire::push_varint_field(&mut scene_avatar, 4, 1); // peer_id
        wire::push_varint_field(&mut scene_avatar, 5, u64::from(eq_weapon_id)); // equip_id_list
        for &(_, rel_id) in self.equipped_reliquaries.values() {
            wire::push_varint_field(&mut scene_avatar, 5, u64::from(rel_id));
        }
        wire::push_varint_field(&mut scene_avatar, 6, depot); // skill_depot_id
        wire::push_bytes_field(&mut scene_avatar, 8, &weapon);
        for &skill_id in skills {
            wire::push_map_u32_u32(&mut scene_avatar, 13, skill_id, 1); // skill_level_map
        }
        if self.has_glider {
            wire::push_varint_field(&mut scene_avatar, 17, 140001); // wearing_flycloak_id
        }
        wire::push_varint_field(&mut scene_avatar, 18, 1_700_000_000); // born_time
        wire::push_bytes_field(&mut scene_avatar, 21, &excel_info); // excel_info

        let p = self.object_world.player.pos;
        let pos = wire::encode_vector(p.x, p.y, p.z);
        let zero = wire::encode_vector(0.0, 0.0, 0.0);
        let mut motion = Vec::with_capacity(64);
        wire::push_bytes_field(&mut motion, 1, &pos);
        wire::push_bytes_field(&mut motion, 2, &zero);
        wire::push_bytes_field(&mut motion, 3, &zero);
        wire::push_varint_field(&mut motion, 4, 0); // MOTION_NONE

        let mut ai_info = Vec::new();
        wire::push_varint_field(&mut ai_info, 8, 1); // is_ai_open = true (field 8 in 7.2)
        let mut authority = Vec::new();
        wire::push_bytes_field(&mut authority, 1, &[]); // ability_info
        wire::push_bytes_field(&mut authority, 2, &[]); // renderer_changed_info
        wire::push_bytes_field(&mut authority, 3, &ai_info);
        wire::push_bytes_field(&mut authority, 4, &pos);

        let mut lvl_prop_val = Vec::new();
        wire::push_varint_field(&mut lvl_prop_val, 1, 4001);
        wire::push_varint_field(&mut lvl_prop_val, 2, u64::from(avatar.level));
        wire::push_varint_field(&mut lvl_prop_val, 4, u64::from(avatar.level));
        let mut lvl_pair = Vec::new();
        wire::push_varint_field(&mut lvl_pair, 1, 4001); // PROP_LEVEL
        wire::push_bytes_field(&mut lvl_pair, 2, &lvl_prop_val);

        let mut entity = Vec::with_capacity(288);
        wire::push_varint_field(&mut entity, 1, 1); // PROT_ENTITY_AVATAR
        wire::push_varint_field(&mut entity, 2, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_bytes_field(&mut entity, 4, &motion);
        wire::push_bytes_field(&mut entity, 5, &lvl_pair);
        let computed_stats = self.compute_active_avatar_stats();
        for (fp_type, fp_val) in [
            (1u32, computed_stats[0].1),
            (11u32, -0.12f32), // FIGHT_PROP_SPEED_PERCENT (-12%)
            (1010u32, computed_stats[10].1),
            (2000u32, computed_stats[11].1),
            (2001u32, computed_stats[12].1),
            (2002u32, computed_stats[5].1),
        ] {
            let mut fp = Vec::with_capacity(12);
            wire::push_varint_field(&mut fp, 1, u64::from(fp_type));
            wire::push_f32_field(&mut fp, 2, fp_val);
            wire::push_bytes_field(&mut entity, 6, &fp);
        }
        wire::push_varint_field(&mut entity, 7, 1); // life_state = LIFE_ALIVE
        wire::push_bytes_field(&mut entity, 9, &[]); // animator_para_list
        wire::push_bytes_field(&mut entity, 10, &scene_avatar);
        wire::push_bytes_field(&mut entity, 19, &[]); // entity_client_data
        wire::push_bytes_field(&mut entity, 21, &authority);

        (avatar_info, scene_avatar, entity)
    }

    fn build_avatar_data_notify(&self, now: u64) -> PacketFrame {
        let mut body = Vec::with_capacity(256);
        wire::push_varint_field(&mut body, 3, STARTER_AVATAR_GUID); // choose_avatar_guid
        for team_id in 1u64..=4 {
            let mut team = Vec::new();
            if team_id == 1 {
                wire::push_varint_field(&mut team, 12, STARTER_AVATAR_GUID); // avatar_guid_list (field 12 in 7.2)
            }
            let mut team_entry = Vec::new();
            wire::push_varint_field(&mut team_entry, 1, team_id);
            wire::push_bytes_field(&mut team_entry, 2, &team);
            wire::push_bytes_field(&mut body, 5, &team_entry); // avatar_team_map
        }

        if self.has_glider {
            wire::push_varint_field(&mut body, 4, 140001); // owned_flycloak_list
        }
        let (avatar_bytes, _, _) = self.build_scene_avatar_payloads();
        wire::push_bytes_field(&mut body, 6, &avatar_bytes); // avatar_list
        wire::push_varint_field(&mut body, 12, 1); // cur_avatar_team_id

        PacketFrame::with_seq(cmd_v7_2::AVATAR_DATA_NOTIFY, 2, now, body)
    }

    fn traveler_depot_and_skills(is_lumine: bool, has_anemo: bool) -> (u64, &'static [u32]) {
        match (is_lumine, has_anemo) {
            (true, true) => (704, &[100553, 10067, 10068]),
            (false, true) => (504, &[100543, 10067, 10068]),
            // Keep depot 704/504 with only normal sword attack (100553/100543) in skill_level_map
            // so client basic attacks work before Anemo resonance (35205), while E/Q stay blocked server-side.
            (true, false) => (704, &[100553]),
            (false, false) => (504, &[100543]),
        }
    }

    fn build_skill_depot_change_notify(&self, now: u64, seq: u32) -> PacketFrame {
        let active_id = self.active_avatar().avatar_id;
        let is_lumine = active_id == 10000007;
        let has_anemo = self.unlocked_resonances.iter().any(|r| r == "Anemo");
        let (depot, skills) = Self::traveler_depot_and_skills(is_lumine, has_anemo);
        let mut depot_change = Vec::new();
        wire::push_varint_field(&mut depot_change, 14, STARTER_AVATAR_GUID);
        wire::push_varint_field(&mut depot_change, 10, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_varint_field(&mut depot_change, 7, depot);
        for &skill_id in skills {
            wire::push_map_u32_u32(&mut depot_change, 2, skill_id, 1);
        }
        PacketFrame::with_seq(
            cmd_v7_2::AVATAR_SKILL_DEPOT_CHANGE_NOTIFY,
            seq,
            now,
            depot_change,
        )
    }

    fn build_login_notifies(&self, now: u64) -> Vec<PacketFrame> {
        let [limit_frame, store_frame] = self.build_store_notifies(now);
        let mut all_widget = Vec::new();
        wire::push_bytes_field(&mut all_widget, 15, &[]); // lunch_box_data

        let mut out = vec![
            self.build_player_data_notify(now),
            limit_frame,
            store_frame,
            build_open_state_update_notify(now),
            self.build_avatar_data_notify(now),
            self.build_skill_depot_change_notify(now, 2),
            PacketFrame::with_seq(cmd_v7_2::FINISHED_PARENT_QUEST_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::BATTLE_PASS_ALL_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(
                cmd_v7_2::BEYOND_BATTLE_PASS_ALL_DATA_NOTIFY,
                2,
                now,
                Vec::new(),
            ),
            self.build_quest_list_notify_from_orchestrator(now),
            PacketFrame::with_seq(cmd_v7_2::QUEST_GLOBAL_VAR_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::CODEX_DATA_FULL_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::ALL_WIDGET_DATA_NOTIFY, 2, now, all_widget),
            PacketFrame::with_seq(cmd_v7_2::WIDGET_GADGET_ALL_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::COMBINE_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::FORGE_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::COOK_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::COMPOUND_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::TOWER_BRIEF_DATA_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::HOME_BASIC_INFO_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::PLAYER_HOME_COMP_INFO_NOTIFY, 2, now, Vec::new()),
            PacketFrame::with_seq(cmd_v7_2::ACTIVITY_SCHEDULE_INFO_NOTIFY, 2, now, Vec::new()),
            self.build_player_enter_scene_notify(now),
            PacketFrame::with_seq(
                cmd_v7_2::PLAYER_LEVEL_REWARD_UPDATE_NOTIFY,
                2,
                now,
                Vec::new(),
            ),
        ];
        if !self.unlocked_points.is_empty() {
            let mut pt_ntf = Vec::new();
            for &pid in &self.unlocked_points {
                wire::push_varint_field(&mut pt_ntf, 4, u64::from(pid));
            }
            wire::push_varint_field(&mut pt_ntf, 9, u64::from(self.scene_id));
            out.push(PacketFrame::with_seq(
                cmd_v7_2::SCENE_POINT_UNLOCK_NOTIFY,
                2,
                now,
                pt_ntf,
            ));
        }
        out
    }

    fn build_player_enter_scene_notify(&self, now: u64) -> PacketFrame {
        let mut body = Vec::with_capacity(160);
        let p = self.object_world.player.pos;
        let pos = wire::encode_vector(p.x, p.y, p.z);
        let masked_world_level = ((0i32 ^ 31579).wrapping_add(19873)) as u32 as u64;
        let masked_begin_time = ((now as i64 ^ 27843).wrapping_add(16749)) as u64;
        let masked_scene_id = ((self.scene_id as i32).wrapping_sub(49379) ^ 11523) as u32 as u64;
        let masked_token = ((self.enter_scene_token as i32 ^ 57361).wrapping_sub(22665)) as u32 as u64;
        let masked_uid = ((self.profile.uid as i32).wrapping_sub(30259) ^ 4145) as u32 as u64;
        let tx = format!("3-{}-{}-18402", self.profile.uid, now / 1000);
        let limited_region = Self::build_limited_region_info();
        wire::push_varint_field(&mut body, 1, 0); // dungeon_id
        wire::push_varint_field(&mut body, 2, masked_world_level); // world_level (obfuscated 7.2)
        wire::push_varint_field(&mut body, 6, masked_begin_time); // scene_begin_time (obfuscated 7.2)
        wire::push_varint_field(&mut body, 7, masked_scene_id); // scene_id (obfuscated 7.2)
        wire::push_varint_field(&mut body, 8, 1); // ENTER_SELF
        wire::push_varint_field(&mut body, 10, masked_token); // enter_scene_token (obfuscated 7.2)
        wire::push_varint_field(&mut body, 11, masked_uid); // target_uid (obfuscated 7.2)
        wire::push_bytes_field(&mut body, 14, &pos);
        wire::push_bytes_field(&mut body, 15, &pos);
        wire::push_bytes_field(&mut body, 293, tx.as_bytes()); // scene_transaction
        wire::push_bytes_field(&mut body, 739, &limited_region); // _limited_region_info
        PacketFrame::with_seq(cmd_v7_2::PLAYER_ENTER_SCENE_NOTIFY, 2, now, body)
    }

    fn build_scene_init_packets(&self, now: u64) -> Vec<PacketFrame> {
        let mut world_data = Vec::new();
        wire::push_prop_map_entry(&mut world_data, 15, 1, 0); // world_level = 0
        wire::push_prop_map_entry(&mut world_data, 15, 2, 0); // is_mp = 0

        let mut host = Vec::new();
        wire::push_varint_field(&mut host, 7, 1); // host_peer_id
        wire::push_varint_field(&mut host, 9, u64::from(self.profile.uid));

        let active_id = self.active_avatar().avatar_id;
        let mut online_info = Vec::new();
        wire::push_varint_field(&mut online_info, 1, u64::from(self.profile.uid));
        wire::push_bytes_field(&mut online_info, 2, self.profile.player_name.as_bytes());
        wire::push_varint_field(&mut online_info, 3, 1); // player_level
        wire::push_varint_field(&mut online_info, 4, u64::from(active_id)); // avatar_id
        wire::push_varint_field(&mut online_info, 6, 1); // cur_player_num_in_world

        let mut world_player_info = Vec::new();
        wire::push_varint_field(&mut world_player_info, 5, u64::from(self.profile.uid));
        wire::push_bytes_field(&mut world_player_info, 14, &online_info);

        let mut online_info_scene = Vec::new();
        wire::push_varint_field(&mut online_info_scene, 1, u64::from(self.profile.uid));
        wire::push_bytes_field(&mut online_info_scene, 2, self.profile.player_name.as_bytes());
        wire::push_varint_field(&mut online_info_scene, 3, 1); // player_level
        wire::push_varint_field(&mut online_info_scene, 4, u64::from(active_id)); // avatar_id
        wire::push_varint_field(&mut online_info_scene, 6, 1); // cur_player_num_in_world

        let mut scene_player = Vec::new();
        wire::push_bytes_field(&mut scene_player, 3, self.profile.player_name.as_bytes()); // name
        wire::push_bytes_field(&mut scene_player, 4, &online_info_scene); // online_player_info
        wire::push_varint_field(&mut scene_player, 6, 1); // peer_id
        wire::push_varint_field(&mut scene_player, 7, 1); // is_connected
        wire::push_varint_field(&mut scene_player, 9, u64::from(self.profile.uid)); // uid
        wire::push_varint_field(&mut scene_player, 13, u64::from(self.scene_id)); // scene_id
        let mut scene_player_info = Vec::new();
        wire::push_bytes_field(&mut scene_player_info, 13, &scene_player);

        let mut avatar_enter = Vec::new();
        wire::push_varint_field(&mut avatar_enter, 4, u64::from(STARTER_AVATAR_ENTITY_ID)); // avatar_entity_id
        wire::push_bytes_field(&mut avatar_enter, 5, &[]); // avatar_ability_info
        wire::push_varint_field(&mut avatar_enter, 7, u64::from(STARTER_WEAPON_ENTITY_ID)); // weapon_entity_id
        wire::push_bytes_field(&mut avatar_enter, 8, &[]); // weapon_ability_info
        wire::push_varint_field(&mut avatar_enter, 10, STARTER_WEAPON_GUID); // weapon_guid
        wire::push_varint_field(&mut avatar_enter, 13, STARTER_AVATAR_GUID); // avatar_guid

        let mut mp_level = Vec::new();
        wire::push_varint_field(&mut mp_level, 1, 1); // authority_peer_id
        wire::push_bytes_field(&mut mp_level, 2, &[]); // ability_info
        wire::push_varint_field(&mut mp_level, 5, u64::from(MP_LEVEL_ENTITY_ID)); // entity_id

        let acb = build_ability_control_block(active_id);
        let team_acb = build_team_ability_control_block();
        let mut team_ability = Vec::with_capacity(96);
        for (sgv_name, sgv_val) in [
            ("SGV_PlayerTeam_Phlogiston", 100.0f32),
            ("SGV_HexenzirkelLevel", 0.0f32),
            ("SGV_MoonPhaseLevel", 0.0f32),
        ] {
            let mut key = Vec::with_capacity(36);
            wire::push_varint_field(&mut key, 2, u64::from(ability_hash(sgv_name)));
            let mut entry = Vec::with_capacity(48);
            wire::push_bytes_field(&mut entry, 1, &key);
            wire::push_f32_field(&mut entry, 3, sgv_val);
            wire::push_bytes_field(&mut team_ability, 6, &entry);
        }
        let mut team_enter = Vec::new();
        wire::push_bytes_field(&mut team_enter, 1, &team_acb); // ability_control_block
        wire::push_bytes_field(&mut team_enter, 4, &team_ability); // team_ability_info
        wire::push_varint_field(&mut team_enter, 7, u64::from(TEAM_ENTITY_ID)); // team_entity_id

        let mut enter_scene_info = Vec::new();
        wire::push_bytes_field(&mut enter_scene_info, 2, &avatar_enter);
        wire::push_varint_field(&mut enter_scene_info, 7, u64::from(self.enter_scene_token));
        wire::push_varint_field(&mut enter_scene_info, 12, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_bytes_field(&mut enter_scene_info, 14, &mp_level);
        wire::push_bytes_field(&mut enter_scene_info, 15, &team_enter);

        let (avatar_info, scene_avatar, scene_entity) = self.build_scene_avatar_payloads();
        let mut team_avatar = Vec::with_capacity(512);
        wire::push_bytes_field(&mut team_avatar, 1, &scene_avatar); // scene_avatar_info
        wire::push_varint_field(&mut team_avatar, 3, u64::from(self.profile.uid)); // player_uid
        wire::push_bytes_field(&mut team_avatar, 4, &acb); // ability_control_block
        wire::push_varint_field(&mut team_avatar, 5, u64::from(STARTER_WEAPON_ENTITY_ID)); // weapon_entity_id
        wire::push_bytes_field(&mut team_avatar, 6, &[]); // avatar_ability_info
        wire::push_varint_field(&mut team_avatar, 7, STARTER_WEAPON_GUID); // weapon_guid
        wire::push_bytes_field(&mut team_avatar, 8, &[]); // weapon_ability_info
        wire::push_varint_field(&mut team_avatar, 9, u64::from(STARTER_AVATAR_ENTITY_ID)); // entity_id
        wire::push_varint_field(&mut team_avatar, 10, u64::from(self.scene_id)); // scene_id
        wire::push_varint_field(&mut team_avatar, 11, STARTER_AVATAR_GUID); // avatar_guid
        wire::push_bytes_field(&mut team_avatar, 12, &scene_entity); // scene_entity_info
        wire::push_bytes_field(&mut team_avatar, 14, &avatar_info); // avatar_info
        wire::push_varint_field(&mut team_avatar, 15, 1); // is_player_cur_avatar
        wire::push_varint_field(&mut team_avatar, 549, 1); // is_on_scene
        let mut scene_team_update = Vec::with_capacity(420);
        wire::push_bytes_field(&mut scene_team_update, 5, &team_avatar);
        wire::push_varint_field(&mut scene_team_update, 13, 0); // is_in_mp = false

        let mut sync_team_entity = Vec::new();
        wire::push_varint_field(&mut sync_team_entity, 13, u64::from(self.scene_id));

        let mut sync_play_team_entity = Vec::new();
        wire::push_varint_field(&mut sync_play_team_entity, 1, u64::from(self.scene_id));

        let limited_region = Self::build_limited_region_info();
        let mut world_scene_1 = Vec::new();
        wire::push_varint_field(&mut world_scene_1, 7, 0); // is_locked = false
        wire::push_varint_field(&mut world_scene_1, 8, 1); // scene_id = 1
        let mut world_scene_3 = Vec::new();
        wire::push_bytes_field(&mut world_scene_3, 3, &limited_region);
        wire::push_varint_field(&mut world_scene_3, 7, 0); // is_locked = false
        wire::push_varint_field(&mut world_scene_3, 8, 3); // scene_id = 3
        let mut world_scene_list = Vec::new();
        wire::push_bytes_field(&mut world_scene_list, 6, &world_scene_1);
        wire::push_bytes_field(&mut world_scene_list, 6, &world_scene_3);
        for area_id in (1u64..=61)
            .chain(70..=77)
            .chain(99..=103)
            .chain([200, 210, 300, 600, 800, 900, 910, 920, 1000])
            .chain(400..=403)
            .chain(500..=503)
            .chain(700..=702)
        {
            wire::push_varint_field(&mut world_scene_list, 693, area_id);
        }

        let mut force_unlock = Vec::new();
        wire::push_varint_field(&mut force_unlock, 14, 1); // is_add = true
        wire::push_varint_field(&mut force_unlock, 15, 1); // force_id_list = [1]

        let mut scene_data = Vec::new();
        wire::push_bytes_field(&mut scene_data, 3, &limited_region);
        wire::push_varint_field(&mut scene_data, 7, u64::from(self.scene_id));

        let mut scene_time = Vec::new();
        wire::push_varint_field(&mut scene_time, 2, u64::from(self.scene_id));
        wire::push_varint_field(&mut scene_time, 10, 0);
        wire::push_varint_field(&mut scene_time, 13, 0);

        let mut game_time = Vec::new();
        wire::push_varint_field(&mut game_time, 3, 0); // is_home = false
        wire::push_varint_field(&mut game_time, 4, u64::from(self.profile.uid));
        wire::push_varint_field(&mut game_time, 9, 720); // noon

        let mut weather = Vec::new();
        wire::push_varint_field(&mut weather, 3, 1); // weather_area_id
        wire::push_varint_field(&mut weather, 9, 1); // climate_type (sunny)

        let mut init_rsp = Vec::new();
        let masked_token = ((self.enter_scene_token as i32).wrapping_sub(18277) ^ 51147) as u32 as u64;
        let masked_retcode = ((0i32.wrapping_sub(42120)) ^ 30000) as i64 as u64;
        wire::push_varint_field(&mut init_rsp, 1, masked_token);
        wire::push_varint_field(&mut init_rsp, 7, masked_retcode); // retcode = 0 (obfuscated 7.2)

        let mut srv_time = Vec::new();
        wire::push_varint_field(&mut srv_time, 7, now);

        vec![
            PacketFrame::with_seq(cmd_v7_2::SERVER_TIME_NOTIFY, 4, now, srv_time),
            PacketFrame::with_seq(cmd_v7_2::WORLD_DATA_NOTIFY, 4, now, world_data),
            PacketFrame::with_seq(
                cmd_v7_2::PLAYER_WORLD_SCENE_INFO_LIST_NOTIFY,
                4,
                now,
                world_scene_list,
            ),
            PacketFrame::with_seq(cmd_v7_2::SCENE_FORCE_UNLOCK_NOTIFY, 4, now, force_unlock),
            PacketFrame::with_seq(cmd_v7_2::HOST_PLAYER_NOTIFY, 4, now, host),
            PacketFrame::with_seq(cmd_v7_2::SCENE_DATA_NOTIFY, 4, now, scene_data),
            PacketFrame::with_seq(cmd_v7_2::SCENE_TIME_NOTIFY, 4, now, scene_time),
            PacketFrame::with_seq(cmd_v7_2::PLAYER_GAME_TIME_NOTIFY, 4, now, game_time),
            PacketFrame::with_seq(cmd_v7_2::SCENE_AREA_WEATHER_NOTIFY, 4, now, weather),
            PacketFrame::with_seq(cmd_v7_2::WORLD_PLAYER_INFO_NOTIFY, 4, now, world_player_info),
            PacketFrame::with_seq(cmd_v7_2::SCENE_PLAYER_INFO_NOTIFY, 4, now, scene_player_info),
            PacketFrame::with_seq(
                cmd_v7_2::PLAYER_ENTER_SCENE_INFO_NOTIFY,
                4,
                now,
                enter_scene_info,
            ),
            PacketFrame::with_seq(cmd_v7_2::SCENE_TEAM_UPDATE_NOTIFY, 4, now, scene_team_update),
            PacketFrame::with_seq(cmd_v7_2::SYNC_TEAM_ENTITY_NOTIFY, 4, now, sync_team_entity),
            PacketFrame::with_seq(
                cmd_v7_2::SYNC_SCENE_PLAY_TEAM_ENTITY_NOTIFY,
                4,
                now,
                sync_play_team_entity,
            ),
            PacketFrame::with_seq(cmd_v7_2::SCENE_INIT_FINISH_RSP, 4, now, init_rsp),
        ]
    }

    /// Handle an incoming 7.2.0 packet frame and return response frames + optional new XOR seed.
    pub fn handle_frame(&mut self, frame: &PacketFrame) -> (Vec<PacketFrame>, Option<u64>) {
        let now = now_epoch_ms();
        match frame.cmd_id {
            cmd_v7_2::GET_PLAYER_TOKEN_REQ => {
                let req = TokenReq72::decode(&frame.body);
                self.authenticated = true;
                let rsa_pair = if !req.client_rand_key.is_empty() && req.key_id != 0 {
                    self.keys_dir.as_deref().and_then(|dir| {
                        exchange_token_seed_rsa(
                            &req.client_rand_key,
                            req.key_id,
                            self.server_seed,
                            dir,
                        )
                    })
                } else {
                    None
                };

                let mut body = Vec::with_capacity(192);
                wire::push_varint_field(&mut body, 4, 3); // platform_type = 3 (PC)
                wire::push_bytes_field(&mut body, 5, req.account_uid.as_bytes());
                wire::push_bytes_field(&mut body, 6, req.account_token.as_bytes());
                wire::push_varint_field(&mut body, 9, u64::from(self.profile.uid));
                wire::push_varint_field(&mut body, 14, 0); // retcode = 0
                if let Some((srv_rand, sig)) = rsa_pair {
                    wire::push_varint_field(&mut body, 440, u64::from(req.key_id));
                    wire::push_bytes_field(&mut body, 477, srv_rand.as_bytes());
                    if !sig.is_empty() {
                        wire::push_bytes_field(&mut body, 208, sig.as_bytes());
                    }
                } else {
                    wire::push_varint_field(&mut body, 7, self.server_seed);
                }

                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::GET_PLAYER_TOKEN_RSP,
                        1,
                        now,
                        body,
                    )],
                    Some(self.server_seed),
                )
            }
            cmd_v7_2::PING_REQ => {
                let mut client_time = 0u32;
                let mut seq = 0u32;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        13 => client_time = val as u32,
                        14 => seq = val as u32,
                        _ => {}
                    }
                }
                let mut body = Vec::with_capacity(16);
                wire::push_varint_field(&mut body, 1, u64::from(seq));
                wire::push_varint_field(&mut body, 6, u64::from(client_time));
                wire::push_varint_field(&mut body, 11, 0);
                let mut out = vec![PacketFrame::with_seq(cmd_v7_2::PING_RSP, seq, now, body)];
                out.extend(self.drain_monster_disappears(now));
                if let Some(disappear) = self.maybe_chest_disappear_notify(now) {
                    out.push(disappear);
                }
                out.extend(self.drain_world_chest_disappears(now));
                (out, None)
            }
            cmd_v7_2::PLAYER_LOGIN_REQ => {
                self.logged_in = true;
                let mut login_rand = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    if field == 13 {
                        login_rand = val;
                    }
                }
                let mut res_cfg = Vec::with_capacity(32);
                wire::push_varint_field(&mut res_cfg, 1, 0);
                wire::push_bytes_field(&mut res_cfg, 6, b"7.2_live");
                let mut login_rsp = Vec::with_capacity(80);
                wire::push_bytes_field(&mut login_rsp, 3, b"hk4e_global");
                wire::push_varint_field(&mut login_rsp, 5, login_rand);
                wire::push_varint_field(&mut login_rsp, 6, u64::from(self.profile.uid));
                wire::push_varint_field(&mut login_rsp, 8, 0); // retcode = 0
                wire::push_bytes_field(&mut login_rsp, 61, &res_cfg); // res_version_config

                let needs_intro = if self.save_path.is_some() {
                    self.chosen_avatar_id.is_none()
                } else {
                    self.store
                        .as_ref()
                        .and_then(|s| s.lock().ok())
                        .and_then(|g| g.list_quests(self.profile.id).ok())
                        .map(|q| q.is_empty())
                        .unwrap_or(false)
                };
                if needs_intro {
                    let skip_intro = std::env::var("TEYVAT_SKIP_INTRO")
                        .ok()
                        .as_deref()
                        == Some("1");
                    if skip_intro {
                        self.chosen_avatar_id = Some(10000007); // Lumine
                        self.real_quest_engine
                            .on_event(&QuestEventInput::CompleteTalk(30902));
                        self.real_quest_engine
                            .on_event(&QuestEventInput::CompleteTalk(30904));
                    } else {
                        let out = vec![
                            PacketFrame::with_seq(
                                cmd_v7_2::DO_SET_PLAYER_BORN_DATA_NOTIFY,
                                2,
                                now,
                                Vec::new(),
                            ),
                            PacketFrame::with_seq(cmd_v7_2::PLAYER_LOGIN_RSP, 2, now, login_rsp),
                        ];
                        return (out, None);
                    }
                } else if self.chosen_avatar_id.is_some()
                    && !self.real_quest_engine.subs.iter().any(|s| {
                        s.sub_id == 35104
                            && matches!(
                                s.state,
                                teyvat_core::QuestStageStatus::Active
                                    | teyvat_core::QuestStageStatus::Completed
                            )
                    })
                {
                    self.real_quest_engine
                        .on_event(&QuestEventInput::CompleteTalk(30902));
                    self.real_quest_engine
                        .on_event(&QuestEventInput::CompleteTalk(30904));
                }

                self.save_world_dat();
                let mut out = self.build_login_notifies(now);
                out.push(PacketFrame::with_seq(
                    cmd_v7_2::PLAYER_LOGIN_RSP,
                    2,
                    now,
                    login_rsp,
                ));
                (out, None)
            }
            cmd_v7_2::SET_PLAYER_BORN_DATA_REQ => {
                let mut picked_avatar = 10000005u32;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    if field == 11 && (val == 10000005 || val == 10000007) {
                        picked_avatar = val as u32;
                    }
                }
                self.chosen_avatar_id = Some(picked_avatar);
                for (field, bytes) in wire::read_bytes_fields(&frame.body) {
                    if field == 4 {
                        let name = String::from_utf8_lossy(&bytes).into_owned();
                        if !name.is_empty() {
                            self.profile.player_name = name;
                        }
                    }
                }
                if let Some(store) = self.store.as_ref().and_then(|s| s.lock().ok()) {
                    let rec = AvatarRecord {
                        avatar_id: picked_avatar,
                        level: 1,
                        exp: 0,
                        ascension: 0,
                        constellation: 0,
                        hp: 1000,
                        energy: 0,
                        skill_levels_json: "{}".to_string(),
                    };
                    let _ = store.upsert_avatar(self.profile.id, &rec);
                    let _ = store.upsert_quest(
                        self.profile.id,
                        &teyvat_core::QuestRecord {
                            quest_id: 35104,
                            main_quest_id: 351,
                            state: 2,
                            progress_json: "[]".to_string(),
                        },
                    );
                }
                self.save_world_dat();
                let mut out = self.build_login_notifies(now);
                out.push(PacketFrame::with_seq(
                    cmd_v7_2::SET_PLAYER_BORN_DATA_RSP,
                    2,
                    now,
                    Vec::new(),
                ));
                (out, None)
            }
            cmd_v7_2::GET_SCENE_AREA_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 3, 0); // retcode = 0
                wire::push_varint_field(&mut rsp, 9, u64::from(self.scene_id));
                for area_id in [1u64, 2, 3, 4, 5, 6] {
                    wire::push_varint_field(&mut rsp, 11, area_id);
                }
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::GET_SCENE_AREA_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::GET_SCENE_POINT_REQ => {
                let mut rsp = Vec::new();
                for &pt in &self.unlocked_points {
                    wire::push_varint_field(&mut rsp, 1, u64::from(pt)); // unlocked_point_list
                }
                for area_id in 1u64..=6 {
                    wire::push_varint_field(&mut rsp, 11, area_id); // unlock_area_list
                }
                for pt in 1u64..=25 {
                    wire::push_varint_field(&mut rsp, 2, pt); // group_unlimit_point_list
                    wire::push_varint_field(&mut rsp, 14, pt); // unhide_point_list (so locked Statue 7 & Teleports are interactive)
                }
                for &pt in &self.unlocked_points {
                    if pt > 25 {
                        wire::push_varint_field(&mut rsp, 14, u64::from(pt));
                    }
                }
                wire::push_varint_field(&mut rsp, 6, u64::from(self.profile.uid));
                wire::push_varint_field(&mut rsp, 13, u64::from(self.scene_id));
                wire::push_varint_field(&mut rsp, 15, 0); // retcode = 0
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::GET_SCENE_POINT_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::ENTER_TRANS_POINT_REGION_NOTIFY => (
                vec![self.build_fight_prop_update_notify(STARTER_AVATAR_GUID, now)],
                None,
            ),
            cmd_v7_2::EXIT_TRANS_POINT_REGION_NOTIFY => (Vec::new(), None),
            cmd_v7_2::PATHFINDING_ENTER_SCENE_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 1, 0);
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::PATHFINDING_ENTER_SCENE_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::TO_THE_MOON_ENTER_SCENE_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 1, 0);
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::TO_THE_MOON_ENTER_SCENE_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::PLAYER_SET_PAUSE_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 10, 0); // retcode = 0
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::PLAYER_SET_PAUSE_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::SET_OPEN_STATE_REQ => {
                let mut key = 0u64;
                let mut value = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        11 => key = val,
                        14 => value = val,
                        _ => {}
                    }
                }
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 1, 0); // retcode = 0
                wire::push_varint_field(&mut rsp, 6, key);
                wire::push_varint_field(&mut rsp, 11, value);
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::SET_OPEN_STATE_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::ENTER_SCENE_READY_REQ => {
                let mut peer = Vec::with_capacity(24);
                wire::push_varint_field(&mut peer, 4, 1); // host_peer_id
                wire::push_varint_field(&mut peer, 10, 1); // peer_id
                wire::push_varint_field(&mut peer, 11, u64::from(self.enter_scene_token));
                wire::push_varint_field(&mut peer, 12, u64::from(self.scene_id));

                let mut rsp = Vec::with_capacity(16);
                let masked_token = ((self.enter_scene_token as i32).wrapping_add(57396) ^ 8638) as u32 as u64;
                let masked_retcode = ((0i32 ^ 33726).wrapping_add(4215)) as i64 as u64;
                wire::push_varint_field(&mut rsp, 2, masked_token);
                wire::push_varint_field(&mut rsp, 12, masked_retcode);

                let out = vec![
                    PacketFrame::with_seq(cmd_v7_2::ENTER_SCENE_PEER_NOTIFY, 3, now, peer),
                    PacketFrame::with_seq(cmd_v7_2::ENTER_SCENE_READY_RSP, 3, now, rsp),
                ];
                (out, None)
            }
            cmd_v7_2::SCENE_INIT_FINISH_REQ => (self.build_scene_init_packets(now), None),
            cmd_v7_2::ENTER_SCENE_DONE_REQ => {
                self.scene_ready = true;
                let mut srv_time = Vec::new();
                wire::push_varint_field(&mut srv_time, 7, now);

                let mut ply_time = Vec::new();
                wire::push_varint_field(&mut ply_time, 4, now);
                wire::push_varint_field(&mut ply_time, 10, 0);
                wire::push_varint_field(&mut ply_time, 13, 0);

                let (_, _, scene_entity) = self.build_scene_avatar_payloads();
                let mut appear = Vec::with_capacity(280);
                wire::push_bytes_field(&mut appear, 2, &scene_entity); // entity_list
                wire::push_varint_field(&mut appear, 9, 1); // VISION_BORN

                let mut done_rsp = Vec::new();
                let masked_token = ((self.enter_scene_token as i32 ^ 49009).wrapping_sub(34315)) as u32 as u64;
                let masked_retcode = ((0i32 ^ 27936).wrapping_sub(48812)) as i64 as u64;
                wire::push_varint_field(&mut done_rsp, 4, masked_token);
                wire::push_varint_field(&mut done_rsp, 6, masked_retcode);

                let p = self.object_world.player.pos;
        let pos = wire::encode_vector(p.x, p.y, p.z);
                let zero = wire::encode_vector(0.0, 0.0, 0.0);
                let mut player_loc = Vec::with_capacity(48);
                wire::push_varint_field(&mut player_loc, 6, u64::from(self.profile.uid));
                wire::push_bytes_field(&mut player_loc, 13, &zero);
                wire::push_bytes_field(&mut player_loc, 14, &pos);
                let mut scene_loc = Vec::with_capacity(64);
                wire::push_varint_field(&mut scene_loc, 1, u64::from(self.scene_id));
                wire::push_bytes_field(&mut scene_loc, 4, &player_loc);

                let mut world_loc = Vec::with_capacity(64);
                wire::push_bytes_field(&mut world_loc, 3, &player_loc);

                let mut rtt_info = Vec::with_capacity(16);
                wire::push_varint_field(&mut rtt_info, 5, 10_000_000);
                wire::push_varint_field(&mut rtt_info, 10, u64::from(self.profile.uid));
                let mut world_rtt = Vec::with_capacity(24);
                wire::push_bytes_field(&mut world_rtt, 5, &rtt_info);

                let out = vec![
                    PacketFrame::with_seq(cmd_v7_2::SERVER_TIME_NOTIFY, 5, now, srv_time),
                    PacketFrame::with_seq(cmd_v7_2::PLAYER_TIME_NOTIFY, 5, now, ply_time),
                    PacketFrame::with_seq(cmd_v7_2::WORLD_PLAYER_LOCATION_NOTIFY, 5, now, world_loc),
                    PacketFrame::with_seq(cmd_v7_2::SCENE_PLAYER_LOCATION_NOTIFY, 5, now, scene_loc),
                    PacketFrame::with_seq(cmd_v7_2::WORLD_PLAYER_RTT_NOTIFY, 5, now, world_rtt),
                    PacketFrame::with_seq(cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY, 5, now, appear),
                    PacketFrame::with_seq(cmd_v7_2::GROUP_SUITE_NOTIFY, 5, now, Vec::new()),
                    PacketFrame::with_seq(cmd_v7_2::DAILY_TASK_DATA_NOTIFY, 5, now, Vec::new()),
                    PacketFrame::with_seq(cmd_v7_2::WORLD_OWNER_DAILY_TASK_NOTIFY, 5, now, Vec::new()),
                    PacketFrame::with_seq(cmd_v7_2::ENTER_SCENE_DONE_RSP, 5, now, done_rsp),
                ];
                (out, None)
            }
            cmd_v7_2::POST_ENTER_SCENE_REQ => {
                let mut rsp = Vec::new();
                let masked_token = ((self.enter_scene_token as i32 ^ 59003).wrapping_add(18565)) as u32 as u64;
                let masked_retcode = ((0i32.wrapping_sub(3964)) ^ 29623) as i64 as u64;
                wire::push_varint_field(&mut rsp, 2, masked_token);
                wire::push_varint_field(&mut rsp, 6, masked_retcode);
                let mut out = vec![PacketFrame::with_seq(
                    cmd_v7_2::POST_ENTER_SCENE_RSP,
                    6,
                    now,
                    rsp,
                )];
                if self.scene_id == 3 {
                    out.extend(self.sync_nearby_world_chests_at(Self::now_unix_secs(), now));
                    let slime_quest_active = self.real_quest_engine.subs.iter().any(|s| {
                        (s.sub_id == 35101 || s.sub_id == 35106)
                            && s.state == teyvat_core::QuestStageStatus::Active
                    });
                    if slime_quest_active && self.spawned_lua_entities.insert((133003429, 1430)) {
                        let eid = 0x0200_1430;
                        self.lua_entity_ids.insert((133003429, 1430), eid);
                        out.push(self.spawn_monster_entity(
                            eid,
                            20011001,
                            133003429,
                            1430,
                            2,
                            (2701.025, 194.500, -1663.234),
                            now,
                        ));
                    }
                    out.extend(self.stream_scene_grid_spawns(self.object_world.player.pos, now));
                }
                (out, None)
            }
            cmd_v7_2::PULL_RECENT_CHAT_REQ => {
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::PULL_RECENT_CHAT_RSP,
                        7,
                        now,
                        Vec::new(),
                    )],
                    None,
                )
            }
            cmd_v7_2::PRIVATE_CHAT_REQ => {
                let mut target_uid = 99u32;
                let mut text = String::new();
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    if field == 6 {
                        target_uid = val as u32;
                    }
                }
                for (field, data) in wire::read_bytes_fields(&frame.body) {
                    if field == 5 {
                        text = String::from_utf8_lossy(&data).to_string();
                    }
                }
                let mut out = Vec::new();
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 1, 0);
                out.push(PacketFrame::with_seq(cmd_v7_2::PRIVATE_CHAT_RSP, 7, now, rsp));

                let cmd = text.trim();
                let reply = if cmd.starts_with('/') {
                    let mut parts = cmd.split_whitespace();
                    let op = parts.next().unwrap_or("");
                    match op {
                        "/spawn" => {
                            let (_, _, scene_entity) = self.build_scene_avatar_payloads();
                            let mut appear = Vec::with_capacity(280);
                            wire::push_bytes_field(&mut appear, 2, &scene_entity);
                            wire::push_varint_field(&mut appear, 9, 1);
                            out.push(PacketFrame::with_seq(
                                cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY,
                                7,
                                now,
                                appear,
                            ));
                            "Viajante re-spawnado na cena 3.".to_string()
                        }
                        "/skip" => {
                            if let Some(store) = self.store.as_ref().and_then(|s| s.lock().ok()) {
                                match teyvat_core::skip_active_quest(&store, self.profile.id) {
                                    Ok(Some(qid)) => format!("Quest/dialogo {qid} concluido."),
                                    Ok(None) => "Nenhuma quest pendente.".to_string(),
                                    Err(e) => format!("Erro ao pular: {e}"),
                                }
                            } else {
                                "Prologo marcado como pulado.".to_string()
                            }
                        }
                        "/giveall" => {
                            let all_avatars = [
                                10000005u32, 10000007, 10000002, 10000003, 10000014, 10000015,
                                10000016, 10000021, 10000022, 10000029, 10000030, 10000032,
                                10000038, 10000046, 10000052, 10000073, 10000089,
                            ];
                            if let Some(store) = self.store.as_ref().and_then(|s| s.lock().ok()) {
                                for av in all_avatars {
                                    let rec = AvatarRecord {
                                        avatar_id: av,
                                        level: 80,
                                        exp: 0,
                                        ascension: 5,
                                        constellation: 0,
                                        hp: 15000,
                                        energy: 100,
                                        skill_levels_json: "{}".to_string(),
                                    };
                                    let _ = store.upsert_avatar(self.profile.id, &rec);
                                }
                            }
                            out.push(self.build_avatar_data_notify(now));
                            format!("{} personagens desbloqueados!", all_avatars.len())
                        }
                        "/primogems" => {
                            let amt = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(16000);
                            if let Some(store) = self.store.as_ref().and_then(|s| s.lock().ok()) {
                                let item = teyvat_core::InventoryItemRecord {
                                    guid: 201,
                                    item_id: 201,
                                    item_type: "ITEM_VIRTUAL".to_string(),
                                    count: amt,
                                    level: 1,
                                    refinement: 1,
                                    equipped_avatar_guid: Some(0),
                                    extra_json: "{}".to_string(),
                                };
                                let _ = store.upsert_inventory_item(self.profile.id, &item);
                            }
                            format!("+{amt} Primogems adicionadas.")
                        }
                        _ => "Comandos: /spawn, /skip, /giveall, /primogems <qtd>".to_string(),
                    }
                } else {
                    "Console Chronicle: use /spawn, /skip, /giveall ou /primogems".to_string()
                };

                let mut chat_info = Vec::new();
                wire::push_varint_field(&mut chat_info, 1, u64::from(target_uid));
                wire::push_varint_field(&mut chat_info, 2, now / 1000);
                wire::push_varint_field(&mut chat_info, 6, 1);
                wire::push_varint_field(&mut chat_info, 7, 1);
                wire::push_bytes_field(&mut chat_info, 630, reply.as_bytes());
                wire::push_varint_field(&mut chat_info, 50000, u64::from(self.profile.uid));
                let mut notify = Vec::new();
                wire::push_bytes_field(&mut notify, 4, &chat_info);
                out.push(PacketFrame::with_seq(cmd_v7_2::PRIVATE_CHAT_NOTIFY, 7, now, notify));
                (out, None)
            }
            cmd_v7_2::ENTER_WORLD_AREA_REQ => {
                let mut area_id = 0u64;
                let mut area_type = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        2 => area_id = val,
                        12 => area_type = val,
                        _ => {}
                    }
                }
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 3, 0); // retcode
                wire::push_varint_field(&mut rsp, 5, area_type);
                wire::push_varint_field(&mut rsp, 12, area_id);
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::ENTER_WORLD_AREA_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::GET_WIDGET_SLOT_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::GET_WIDGET_SLOT_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::GET_WIDGET_QUICK_SLOT_LIST_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::GET_WIDGET_QUICK_SLOT_LIST_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::REUNION_BRIEF_INFO_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::REUNION_BRIEF_INFO_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::GET_REGION_SEARCH_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::REGION_SEARCH_NOTIFY,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::GET_ALL_ACTIVATED_BARGAIN_DATA_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::GET_ALL_ACTIVATED_BARGAIN_DATA_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::QUERY_CODEX_MONSTER_BE_KILLED_NUM_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::QUERY_CODEX_MONSTER_BE_KILLED_NUM_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::GET_PLAYER_SOCIAL_DETAIL_REQ => {
                let avatar_id = self.active_avatar().avatar_id;
                let mut pic = Vec::with_capacity(12);
                wire::push_varint_field(&mut pic, 1, u64::from(avatar_id));

                let mut detail = Vec::with_capacity(96);
                wire::push_varint_field(&mut detail, 1, self.profile.uid);
                wire::push_bytes_field(&mut detail, 2, self.profile.player_name.as_bytes());
                wire::push_varint_field(&mut detail, 3, 1); // level
                wire::push_varint_field(&mut detail, 4, u64::from(avatar_id));
                wire::push_bytes_field(&mut detail, 5, b"Teyvat Chronicle");
                wire::push_varint_field(&mut detail, 7, 0); // world_level
                wire::push_varint_field(&mut detail, 9, 1); // FRIEND_ONLINE
                wire::push_varint_field(&mut detail, 12, 1); // is_mp_mode_available
                wire::push_varint_field(&mut detail, 14, 210001); // name_card_id
                wire::push_varint_field(&mut detail, 21, 1); // is_show_avatar
                wire::push_bytes_field(&mut detail, 25, &pic); // profile_picture

                let mut rsp = Vec::with_capacity(112);
                wire::push_bytes_field(&mut rsp, 2, &detail);
                wire::push_varint_field(&mut rsp, 4, 0); // retcode = 0
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::GET_PLAYER_SOCIAL_DETAIL_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::GET_SHOP_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::GET_SHOP_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::TOWER_ALL_DATA_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::TOWER_ALL_DATA_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::GET_ACTIVITY_INFO_REQ => (
                vec![PacketFrame::with_seq(
                    cmd_v7_2::GET_ACTIVITY_INFO_RSP,
                    7,
                    now,
                    Vec::new(),
                )],
                None,
            ),
            cmd_v7_2::NPC_TALK_REQ => {
                let mut entity_id = 0u64;
                let mut npc_entity_id = 0u64;
                let mut talk_id = 0u64;
                let mut talk_type = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        4 => talk_id = val,
                        6 => talk_type = val,
                        10 => npc_entity_id = val,
                        11 => entity_id = val,
                        _ => {}
                    }
                }
                self.in_locked_dialogue = talk_type != 3 && talk_id != 0;
                self.publish_live_state();
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 5, entity_id);
                wire::push_varint_field(&mut rsp, 9, talk_id);
                wire::push_varint_field(&mut rsp, 10, 0); // retcode = 0
                wire::push_varint_field(&mut rsp, 14, npc_entity_id);
                let mut out = vec![PacketFrame::with_seq(cmd_v7_2::NPC_TALK_RSP, 7, now, rsp)];
                if talk_id != 0 {
                    out.extend(self.dispatch_real_quest_event(
                        QuestEventInput::CompleteTalk(talk_id as u32),
                        now,
                    ));
                }
                (out, None)
            }
            cmd_v7_2::UNLOCK_TRANS_POINT_REQ => {
                let mut scene_id = u64::from(self.scene_id);
                let mut point_id = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        2 => scene_id = val,
                        8 => point_id = val,
                        _ => {}
                    }
                }
                if point_id != 0 && !self.unlocked_points.contains(&(point_id as u32)) {
                    self.unlocked_points.push(point_id as u32);
                }
                if point_id != 0 {
                    if let Some(store) = &self.store {
                        if let Ok(guard) = store.lock() {
                            let _ = guard.upsert_world_state(
                                self.profile.id,
                                &teyvat_core::WorldStateRecord {
                                    scene_id: scene_id as u32,
                                    group_id: 0,
                                    config_id: point_id as u32,
                                    state_kind: "point_unlocked".to_string(),
                                    opened_at: Some(Self::now_unix_secs().to_string()),
                                    respawn_at: None,
                                },
                            );
                        }
                    }
                }
                let mut notify = Vec::new();
                wire::push_varint_field(&mut notify, 4, point_id);
                wire::push_varint_field(&mut notify, 9, scene_id);
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 8, 0); // retcode = 0

                let mut out = vec![
                    PacketFrame::with_seq(cmd_v7_2::SCENE_POINT_UNLOCK_NOTIFY, 7, now, notify),
                    PacketFrame::with_seq(cmd_v7_2::UNLOCK_TRANS_POINT_RSP, 7, now, rsp),
                ];

                if v72_scene_points()
                    .get(point_id as u32)
                    .is_some_and(|p| p.is_statue)
                    || point_id == 7
                {
                    let max_hp = self
                        .compute_active_avatar_stats()
                        .into_iter()
                        .find(|(k, _)| *k == 2000)
                        .map(|(_, v)| v)
                        .unwrap_or(911.791);
                    let mut av = self.active_avatar();
                    if (av.hp as f32) < max_hp {
                        av.hp = max_hp as u32;
                        if let Some(store) = &self.store {
                            if let Ok(guard) = store.lock() {
                                let _ = guard.upsert_avatar(self.profile.id, &av);
                            }
                        }
                        out.push(Self::build_entity_fight_prop_update_notify(
                            STARTER_AVATAR_ENTITY_ID,
                            max_hp,
                            now,
                        ));
                    }
                }

                if point_id == 6 {
                    let done = self
                        .quest_orchestrator
                        .tick(self.scene_id, Vec3::new(2655.0, 204.0, -1520.0));
                    if !done.is_empty() {
                        out.push(self.build_quest_list_update_notify_from_orchestrator(now));
                    }
                } else if point_id == 7 {
                    if !self.unlocked_resonances.iter().any(|r| r == "Anemo") {
                        self.unlocked_resonances.push("Anemo".to_string());
                        out.push(self.build_skill_depot_change_notify(now, 7));
                        let mut open_change = Vec::new();
                        wire::push_map_u32_u32(&mut open_change, 4, 1, 1); // OPEN_STATE_PAIMON / elemental unlocked
                        wire::push_map_u32_u32(&mut open_change, 4, 2, 1);
                        out.push(PacketFrame::with_seq(
                            cmd_v7_2::OPEN_STATE_CHANGE_NOTIFY,
                            7,
                            now,
                            open_change,
                        ));
                        out.push(self.build_fight_prop_update_notify(STARTER_AVATAR_GUID, now));
                    }
                    let done = self
                        .quest_orchestrator
                        .tick(self.scene_id, Vec3::new(2566.12, 214.09, -1323.47));
                    if !done.is_empty() {
                        out.push(self.build_quest_list_update_notify_from_orchestrator(now));
                    }
                }
                out.extend(self.dispatch_real_quest_event(
                    QuestEventInput::UnlockTransPoint(scene_id as u32, point_id as u32),
                    now,
                ));
                self.save_world_dat();
                (out, None)
            }
            cmd_v7_2::AVATAR_UPGRADE_REQ => (self.handle_avatar_upgrade(&frame.body, now), None),
            cmd_v7_2::SCENE_TRANS_TO_POINT_REQ => {
                let mut scene_id = u64::from(self.scene_id);
                let mut point_id = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        2 => scene_id = val,
                        5 => point_id = val,
                        _ => {}
                    }
                }
                let is_unlocked = self.unlocked_points.contains(&(point_id as u32));
                if !is_unlocked {
                    let mut rsp = Vec::new();
                    wire::push_varint_field(&mut rsp, 9, scene_id);
                    wire::push_varint_field(&mut rsp, 10, point_id);
                    wire::push_varint_field(&mut rsp, 15, 1); // retcode != 0 (locked)
                    return (
                        vec![PacketFrame::with_seq(
                            cmd_v7_2::SCENE_TRANS_TO_POINT_RSP,
                            7,
                            now,
                            rsp,
                        )],
                        None,
                    );
                }
                self.scene_id = scene_id as u32;
                if let Some(pt) = v72_scene_points().get(point_id as u32) {
                    self.object_world.player.pos = pt.tran_pos;
                }
                self.enter_scene_token = self.enter_scene_token.wrapping_add(1);
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 9, scene_id);
                wire::push_varint_field(&mut rsp, 10, point_id);
                wire::push_varint_field(&mut rsp, 15, 0); // retcode = 0
                (
                    vec![
                        PacketFrame::with_seq(cmd_v7_2::SCENE_TRANS_TO_POINT_RSP, 7, now, rsp),
                        self.build_player_enter_scene_notify(now),
                    ],
                    None,
                )
            }
            cmd_v7_2::ADD_QUEST_CONTENT_PROGRESS_REQ => {
                let mut content_type = 0u64;
                let mut param = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    match field {
                        11 => content_type = val,
                        9 if content_type == 0 => content_type = val,
                        13 => param = val,
                        _ => {}
                    }
                }
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 3, content_type);
                wire::push_varint_field(&mut rsp, 9, 0); // retcode = 0
                let mut out = vec![PacketFrame::with_seq(
                    cmd_v7_2::ADD_QUEST_CONTENT_PROGRESS_RSP,
                    7,
                    now,
                    rsp,
                )];
                let ev = match content_type {
                    2 => Some(QuestEventInput::CompleteTalk(param as u32)),
                    4 => Some(QuestEventInput::FinishPlot(param as u32)),
                    6 => Some(QuestEventInput::TriggerFire(param as u32)),
                    23 | 116 => Some(QuestEventInput::UnlockTransPoint(
                        self.scene_id,
                        param as u32,
                    )),
                    107 => Some(QuestEventInput::SkillUsed(param as u32)),
                    _ => None,
                };
                if let Some(ev) = ev {
                    out.extend(self.dispatch_real_quest_event(ev, now));
                }
                (out, None)
            }
            cmd_v7_2::EVT_DO_SKILL_SUCC_NOTIFY => {
                let mut skill_id = 0u64;
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    if field == 14 {
                        skill_id = val;
                        break;
                    }
                }
                if skill_id != 0 {
                    self.last_skill_id = Some(skill_id as u32);
                }
                let has_anemo = self.unlocked_resonances.iter().any(|r| r == "Anemo");
                let is_locked_elemental = !has_anemo && (skill_id == 10067 || skill_id == 10068);
                let mut out = if skill_id != 0 && !is_locked_elemental {
                    self.dispatch_real_quest_event(
                        QuestEventInput::SkillUsed(skill_id as u32),
                        now,
                    )
                } else {
                    Vec::new()
                };
                if has_anemo && (skill_id == 10067 || skill_id == 10068) {
                    let mut av = self.active_avatar();
                    if skill_id == 10067 {
                        // Elemental Skill generates 3 Anemo particles (9 energy)
                        av.energy = av.energy.saturating_add(9).min(60);
                    } else if skill_id == 10068 {
                        // Elemental Burst consumes 60 energy
                        av.energy = av.energy.saturating_sub(60);
                    }
                    let new_energy = av.energy as f32;
                    if let Some(store) = &self.store {
                        if let Ok(guard) = store.lock() {
                            let _ = guard.upsert_avatar(self.profile.id, &av);
                        }
                    }
                    out.push(Self::build_entity_fight_prop_pair_notify(
                        STARTER_AVATAR_ENTITY_ID,
                        1004, // FIGHT_PROP_CUR_WIND_ENERGY
                        new_energy,
                        now,
                    ));
                }
                (out, None)
            }
            cmd_v7_2::QUERY_PATH_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 13, 1); // STATUS_SUCC
                wire::push_varint_field(&mut rsp, 15, 0); // retcode = 0
                (
                    vec![PacketFrame::with_seq(cmd_v7_2::QUERY_PATH_RSP, 7, now, rsp)],
                    None,
                )
            }
            cmd_v7_2::SCENE_AVATAR_STAMINA_STEP_REQ => {
                let mut out = Vec::new();
                if let Some(prop_ntf) = self.apply_stamina_step(6, now) {
                    out.push(prop_ntf);
                }
                out.push(PacketFrame::with_seq(
                    cmd_v7_2::SCENE_AVATAR_STAMINA_STEP_RSP,
                    7,
                    now,
                    Vec::new(),
                ));
                (out, None)
            }
            cmd_v7_2::WEAR_EQUIP_REQ => {
                let mut equip_guid = 0u64;
                let mut avatar_guid = 0u64;
                for (f, val) in wire::read_varint_fields(&frame.body) {
                    match f {
                        4 => equip_guid = val,
                        8 => avatar_guid = val,
                        _ => {}
                    }
                }
                (self.handle_wear_equip(avatar_guid, equip_guid, now), None)
            }
            cmd_v7_2::TAKEOFF_EQUIP_REQ => {
                let mut slot = 0u32;
                let mut avatar_guid = 0u64;
                for (f, val) in wire::read_varint_fields(&frame.body) {
                    match f {
                        9 => avatar_guid = val,
                        15 => slot = val as u32,
                        _ => {}
                    }
                }
                (self.handle_takeoff_equip(avatar_guid, slot, now), None)
            }
            cmd_v7_2::GADGET_INTERACT_REQ => {
                let mut gadget_entity_id = 0u32;
                let mut gadget_id = 0u32;
                let mut op_type = 0u64;
                for (f, val) in wire::read_varint_fields(&frame.body) {
                    match f {
                        5 => op_type = val,
                        7 => gadget_id = val as u32,
                        11 => gadget_entity_id = val as u32,
                        _ => {}
                    }
                }
                if let Some(gather_out) = self.handle_world_gather_interact(gadget_entity_id, now) {
                    (gather_out, None)
                } else {
                    (
                        self.handle_beach_chest_interact(gadget_entity_id, gadget_id, op_type, now),
                        None,
                    )
                }
            }
            cmd_v7_2::PLAYER_LOGOUT_REQ => {
                self.save_world_dat();
                (Vec::new(), None)
            }
            cmd_v7_2::WORLD_PLAYER_REVIVE_REQ => {
                let max_hp = self
                    .compute_active_avatar_stats()
                    .into_iter()
                    .find(|(k, _)| *k == 2000)
                    .map(|(_, v)| v)
                    .unwrap_or(911.791);
                let revived_hp = (max_hp * 0.4).max(1.0);
                let mut av = self.active_avatar();
                av.hp = revived_hp as u32;
                if let Some(store) = &self.store {
                    if let Ok(guard) = store.lock() {
                        let _ = guard.upsert_avatar(self.profile.id, &av);
                    }
                }
                self.object_world.player.stamina = 10000;
                self.enter_scene_token = self.enter_scene_token.wrapping_add(1);
                let cur = self.object_world.player.pos;
                let mut candidates = Vec::new();
                if self.unlocked_points.contains(&6) {
                    candidates.push(Vec3::new(2650.56, 200.0, -1630.82));
                }
                if self.unlocked_points.contains(&7) {
                    candidates.push(Vec3::new(2566.12, 214.09, -1323.47));
                }
                if let Some(safe) = self.last_safe_pos {
                    candidates.push(safe);
                }
                self.object_world.player.pos = candidates
                    .into_iter()
                    .min_by(|a, b| {
                        a.dist_sq_xz(cur)
                            .partial_cmp(&b.dist_sq_xz(cur))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .unwrap_or_else(|| Vec3::new(2744.171, 194.602, -1719.048));
                let revive_pos = self.object_world.player.pos;
                if let Some(store) = &self.store {
                    if let Ok(guard) = store.lock() {
                        let _ = guard.append_event_log(
                            self.profile.id,
                            now / 50,
                            &teyvat_core::CoreEventKind::SceneChanged {
                                scene_id: self.scene_id,
                                pos: [revive_pos.x, revive_pos.y, revive_pos.z],
                            },
                        );
                    }
                }
                let out = vec![
                    Self::build_entity_fight_prop_update_notify(
                        STARTER_AVATAR_ENTITY_ID,
                        revived_hp,
                        now,
                    ),
                    Self::build_avatar_life_state_change_notify(
                        STARTER_AVATAR_ENTITY_ID,
                        STARTER_AVATAR_GUID,
                        1, // LIFE_ALIVE
                        0,
                        now,
                    ),
                    Self::build_life_state_change_with_die_type(
                        STARTER_AVATAR_ENTITY_ID,
                        STARTER_AVATAR_ENTITY_ID,
                        1, // LIFE_ALIVE
                        0,
                        now,
                    ),
                    self.build_player_enter_scene_notify(now),
                    PacketFrame::with_seq(
                        cmd_v7_2::WORLD_PLAYER_REVIVE_RSP,
                        0,
                        now,
                        Vec::new(),
                    ),
                ];
                (out, None)
            }
            cmd_v7_2::UNION_CMD_NOTIFY => {
                let mut out = Vec::new();
                if let Some(disappear) = self.maybe_chest_disappear_notify(now) {
                    out.push(disappear);
                }
                out.extend(self.drain_world_chest_disappears(now));
                out.extend(self.drain_monster_disappears(now));
                if let Some(echo_frame) = collect_union_combat_forward_echoes(&frame.body) {
                    out.push(echo_frame);
                }
                let being_hit_evts = extract_union_being_hit_events(&frame.body);
                for (attacker_eid, target_eid, client_damage) in being_hit_evts {
                    out.extend(self.handle_being_hit_event(
                        attacker_eid,
                        target_eid,
                        client_damage,
                        now,
                    ));
                }
                let combat_evts = inspect_union_combat_events(&frame.body);
                if !combat_evts.is_empty() {
                    for line in combat_evts {
                        self.record_telemetry_line(line);
                    }
                    self.publish_live_state();
                }
                if let Some((pos, speed_y, motion_state)) = extract_union_move_info(&frame.body) {
                    if (1..=5).contains(&motion_state) {
                        self.last_safe_pos = Some(pos);
                    }
                    if (3..=17).contains(&motion_state) {
                        self.in_locked_dialogue = false;
                    }
                    self.object_world.tick_position(pos);
                    out.extend(self.sync_nearby_world_chests_at(Self::now_unix_secs(), now));
                    out.extend(self.stream_scene_grid_spawns(pos, now));
                    out.extend(self.tick_prologue_spatial_triggers(pos, now));
                    let lua_cmds = self.scene_lua.tick_player_position(self.scene_id, pos, now);
                    if !lua_cmds.is_empty() {
                        out.extend(self.apply_lua_world_commands(lua_cmds, now));
                    }
                    if let Some(prop_ntf) = self.apply_stamina_step(motion_state, now) {
                        out.push(prop_ntf);
                    }
                    out.extend(self.apply_fall_and_drown_check(pos.y, speed_y, motion_state, now));
                    out.extend(self.tick_monster_counter_attacks(pos, now));
                    if v72_scene_points()
                        .nearest_unlocked_statue(pos, &self.unlocked_points, 8.0)
                        .is_some()
                    {
                        let max_hp = self
                            .compute_active_avatar_stats()
                            .into_iter()
                            .find(|(k, _)| *k == 2000)
                            .map(|(_, v)| v)
                            .unwrap_or(911.791);
                        let mut av = self.active_avatar();
                        if av.hp > 0 && (av.hp as f32) < max_hp {
                            av.hp = max_hp as u32;
                            if let Some(store) = &self.store {
                                if let Ok(guard) = store.lock() {
                                    let _ = guard.upsert_avatar(self.profile.id, &av);
                                }
                            }
                            out.push(Self::build_entity_fight_prop_update_notify(
                                STARTER_AVATAR_ENTITY_ID,
                                max_hp,
                                now,
                            ));
                        }
                    }
                    let completed_quests = self.quest_orchestrator.tick(self.scene_id, pos);
                    if !completed_quests.is_empty() {
                        out.push(self.build_quest_list_update_notify_from_orchestrator(now));
                        self.save_world_dat();
                    }
                    self.publish_live_state();
                }
                (out, None)
            }
            cmd_v7_2::CLIENT_TRIGGER_EVENT_NOTIFY => (Vec::new(), None),
            cmd_v7_2::QUEST_CREATE_ENTITY_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 15, 0); // retcode = 0
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::QUEST_CREATE_ENTITY_RSP,
                        7,
                        now,
                        rsp,
                    )],
                    None,
                )
            }
            cmd_v7_2::AVATAR_DIE_ANIMATION_END_REQ => {
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::AVATAR_DIE_ANIMATION_END_RSP,
                        7,
                        now,
                        Vec::new(),
                    )],
                    None,
                )
            }
            cmd_v7_2::SET_CODEX_PUSHTIPS_READ_REQ => {
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::SET_CODEX_PUSHTIPS_READ_RSP,
                        7,
                        now,
                        Vec::new(),
                    )],
                    None,
                )
            }
            cmd_v7_2::GET_PUSH_TIPS_REWARD_REQ => {
                (
                    vec![PacketFrame::with_seq(
                        cmd_v7_2::GET_PUSH_TIPS_REWARD_RSP,
                        7,
                        now,
                        Vec::new(),
                    )],
                    None,
                )
            }
            cmd_v7_2::ENTITY_AI_SYNC_NOTIFY => {
                for (field, val) in wire::read_varint_fields(&frame.body) {
                    if field == 2 && val != 0 {
                        self.focused_monster_entity_id = Some(val as u32);
                    }
                }
                (Vec::new(), None)
            }
            cmd_v7_2::EVT_AI_SYNC_COMBAT_THREAT_INFO_NOTIFY => {
                for (f15, b15) in wire::read_bytes_fields(&frame.body) {
                    if f15 == 15 {
                        for (f, val) in wire::read_varint_fields(&b15) {
                            if f == 1 && val != 0 {
                                self.focused_monster_entity_id = Some(val as u32);
                            }
                        }
                    }
                }
                (Vec::new(), None)
            }
            cmd_v7_2::EVT_BEING_HIT_NOTIFY => {
                let mut out = Vec::new();
                for (f11, info_bytes) in wire::read_bytes_fields(&frame.body) {
                    if f11 == 11 {
                        if let Some((_, atk_res)) = wire::read_bytes_fields(&info_bytes)
                            .into_iter()
                            .find(|(f, _)| *f == 12)
                        {
                            let mut attacker_id = 0u32;
                            let mut defense_id = 0u32;
                            for (f, v) in wire::read_varint_fields(&atk_res) {
                                match f {
                                    1 => attacker_id = v as u32,
                                    4 => defense_id = v as u32,
                                    _ => {}
                                }
                            }
                            let dmg = wire::read_f32_fields(&atk_res)
                                .into_iter()
                                .find(|(f, _)| *f == 14)
                                .map(|(_, v)| v)
                                .unwrap_or(0.0);
                            if attacker_id != 0 && defense_id != 0 {
                                out.extend(self.handle_being_hit_event(
                                    attacker_id,
                                    defense_id,
                                    dmg,
                                    now,
                                ));
                            }
                        }
                    }
                }
                (out, None)
            }
            cmd_v7_2::CLIENT_ABILITY_INIT_FINISH_NOTIFY
            | cmd_v7_2::CLIENT_ABILITY_CHANGE_NOTIFY
            | cmd_v7_2::EVT_ENTITY_RENDERERS_CHANGED_NOTIFY
            | cmd_v7_2::EVT_AI_SYNC_SKILL_CD_NOTIFY
            | cmd_v7_2::EVT_CREATE_GADGET_NOTIFY
            | cmd_v7_2::EVT_DESTROY_GADGET_NOTIFY
            | cmd_v7_2::HIT_CLIENT_TRIVIAL_NOTIFY
            | cmd_v7_2::UI_SETTING_INPUT_TYPE_NOTIFY => (Vec::new(), None),
            cmd_v7_2::ABILITY_INVOCATIONS_NOTIFY => {
                (self.handle_ability_invocations_notify(&frame.body, now), None)
            }
            cmd_v7_2::SET_UP_AVATAR_TEAM_REQ => {
                (self.handle_set_up_avatar_team_req(&frame.body, now), None)
            }
            cmd_v7_2::SCENE_ENTITY_DROWN_REQ => {
                (self.handle_scene_entity_drown_req(&frame.body, now), None)
            }
            cmd_v7_2::CHANGE_AVATAR_REQ => {
                (self.handle_change_avatar_req(&frame.body, now), None)
            }
            cmd_v7_2::USE_ITEM_REQ => (self.handle_use_item_req(&frame.body, now), None),
            cmd_v7_2::SELECT_WORKTOP_OPTION_REQ => {
                (self.handle_select_worktop_option_req(&frame.body, now), None)
            }
            cmd_v7_2::SEE_MONSTER_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::SEE_MONSTER_RSP, now), None)
            }
            cmd_v7_2::GET_PLAYER_FRIEND_LIST_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_PLAYER_FRIEND_LIST_RSP, now), None)
            }
            cmd_v7_2::GET_PLAYER_BLACKLIST_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_PLAYER_BLACKLIST_RSP, now), None)
            }
            cmd_v7_2::GET_CHAT_EMOJI_COLLECTION_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_CHAT_EMOJI_COLLECTION_RSP, now), None)
            }
            cmd_v7_2::GET_ALL_SCENE_GALLERY_INFO_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_ALL_SCENE_GALLERY_INFO_RSP, now), None)
            }
            cmd_v7_2::GET_PLAYER_HOME_COMP_INFO_REQ
            | cmd_v7_2::GET_FURNITURE_CUR_MODULE_ARRANGE_COUNT_REQ => (Vec::new(), None),
            cmd_v7_2::GET_HOME_EXCHANGE_WOOD_INFO_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_HOME_EXCHANGE_WOOD_INFO_RSP, now), None)
            }
            cmd_v7_2::GET_MAP_MARK_TIPS_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_MAP_MARK_TIPS_RSP, now), None)
            }
            cmd_v7_2::GET_CITY_REPUTATION_MAP_INFO_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_CITY_REPUTATION_MAP_INFO_RSP, now), None)
            }
            cmd_v7_2::AVATAR_EXPEDITION_ALL_DATA_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::AVATAR_EXPEDITION_ALL_DATA_RSP, now), None)
            }
            cmd_v7_2::GET_SHOP_BATCH_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_SHOP_BATCH_RSP, now), None)
            }
            cmd_v7_2::GET_AREA_EXPLORE_POINT_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_AREA_EXPLORE_POINT_RSP, now), None)
            }
            cmd_v7_2::GET_INVESTIGATION_MONSTER_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_INVESTIGATION_MONSTER_RSP, now), None)
            }
            cmd_v7_2::GET_ALL_MAIL_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_ALL_MAIL_RSP, now), None)
            }
            cmd_v7_2::MARK_MAP_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::MARK_MAP_RSP, now), None)
            }
            cmd_v7_2::GET_MAP_AREA_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::GET_MAP_AREA_RSP, now), None)
            }
            cmd_v7_2::SET_PLAYER_NAME_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::SET_PLAYER_NAME_RSP, now), None)
            }
            cmd_v7_2::SET_PLAYER_SIGNATURE_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::SET_PLAYER_SIGNATURE_RSP, now), None)
            }
            cmd_v7_2::SET_PLAYER_HEAD_IMAGE_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::SET_PLAYER_HEAD_IMAGE_RSP, now), None)
            }
            cmd_v7_2::SET_PLAYER_BIRTHDAY_REQ => {
                (self.handle_simple_retcode_rsp(cmd_v7_2::SET_PLAYER_BIRTHDAY_RSP, now), None)
            }
            other => {
                self.record_unhandled_rx(other, &frame.body);
                (Vec::new(), None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v72_session_completes_login_and_scene_sequence() {
        let mut session = V72Session::new(CampaignProfile {
            id: 1,
            uid: 100_000_001,
            player_name: "Chronicle".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });

        let mut token_req = Vec::new();
        wire::push_bytes_field(&mut token_req, 2, b"local-chronicle-token");
        wire::push_bytes_field(&mut token_req, 9, b"100000001");
        let (rsps, seed) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::GET_PLAYER_TOKEN_REQ,
            1,
            100,
            token_req,
        ));
        assert!(session.authenticated);
        assert_eq!(seed, Some(session.server_seed));
        assert_eq!(rsps[0].cmd_id, cmd_v7_2::GET_PLAYER_TOKEN_RSP);

        let mut ping_req = Vec::new();
        wire::push_varint_field(&mut ping_req, 13, 12345);
        wire::push_varint_field(&mut ping_req, 14, 7);
        let (ping_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::PING_REQ,
            7,
            200,
            ping_req,
        ));
        assert_eq!(ping_rsps[0].cmd_id, cmd_v7_2::PING_RSP);

        let mut login_req = Vec::new();
        wire::push_varint_field(&mut login_req, 13, 999);
        let (login_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::PLAYER_LOGIN_REQ,
            2,
            300,
            login_req,
        ));
        assert!(session.logged_in);
        assert!(login_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_LOGIN_RSP));
        assert!(login_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_DATA_NOTIFY));
        assert!(login_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_DATA_NOTIFY));
        assert!(login_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_ENTER_SCENE_NOTIFY));

        let (ready_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::ENTER_SCENE_READY_REQ,
            3,
            400,
            Vec::new(),
        ));
        assert!(ready_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTER_SCENE_PEER_NOTIFY));
        assert!(ready_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTER_SCENE_READY_RSP));

        let (init_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::SCENE_INIT_FINISH_REQ,
            4,
            500,
            Vec::new(),
        ));
        assert!(init_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_INIT_FINISH_RSP));
        assert!(init_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_ENTER_SCENE_INFO_NOTIFY));

        let (done_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::ENTER_SCENE_DONE_REQ,
            5,
            600,
            Vec::new(),
        ));
        assert!(session.scene_ready);
        assert!(done_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTER_SCENE_DONE_RSP));

        let (post_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::POST_ENTER_SCENE_REQ,
            6,
            700,
            Vec::new(),
        ));
        assert_eq!(post_rsps[0].cmd_id, cmd_v7_2::POST_ENTER_SCENE_RSP);
    }

    #[test]
    fn union_cmd_entity_move_updates_object_world_and_live_state() {
        let mut session = V72Session::default();

        let mut pos_bytes = Vec::new();
        wire::push_f32_field(&mut pos_bytes, 1, 2751.5);
        wire::push_f32_field(&mut pos_bytes, 2, 195.25);
        wire::push_f32_field(&mut pos_bytes, 3, -1710.75);

        let mut motion_bytes = Vec::new();
        wire::push_bytes_field(&mut motion_bytes, 1, &pos_bytes);

        let mut move_bytes = Vec::new();
        wire::push_varint_field(&mut move_bytes, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_bytes_field(&mut move_bytes, 2, &motion_bytes);

        let mut invoke_bytes = Vec::new();
        wire::push_varint_field(&mut invoke_bytes, 6, 7); // CombatTypeArgument_ENTITY_MOVE
        wire::push_bytes_field(&mut invoke_bytes, 8, &move_bytes);

        let mut combat_notify = Vec::new();
        wire::push_bytes_field(&mut combat_notify, 14, &invoke_bytes);

        let mut union_cmd = Vec::new();
        wire::push_varint_field(
            &mut union_cmd,
            2,
            u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY),
        );
        wire::push_bytes_field(&mut union_cmd, 14, &combat_notify);

        let mut union_notify = Vec::new();
        wire::push_bytes_field(&mut union_notify, 12, &union_cmd);

        session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNION_CMD_NOTIFY,
            9,
            800,
            union_notify,
        ));

        let p = session.object_world.player.pos;
        assert!((p.x - 2751.5).abs() < 0.01);
        assert!((p.y - 195.25).abs() < 0.01);
        assert!((p.z - (-1710.75)).abs() < 0.01);

        let snap = LIVE_WORLD_STATE
            .lock()
            .expect("lock live state")
            .clone()
            .expect("live state populated");
        assert!((snap.pos[0] - 2751.5).abs() < 0.01);
        assert_eq!(snap.scene_id, 3);
    }

    #[test]
    fn beach_chest_spawns_and_grants_festering_desire_on_interact() {
        let mut session = V72Session::default();
        let (post_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::POST_ENTER_SCENE_REQ,
            6,
            700,
            Vec::new(),
        ));
        assert!(post_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::POST_ENTER_SCENE_RSP));
        assert!(!post_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY));

        let mut interact_req = Vec::new();
        wire::push_varint_field(&mut interact_req, 5, 0);
        wire::push_varint_field(&mut interact_req, 7, u64::from(BEACH_CHEST_GADGET_ID));
        wire::push_varint_field(&mut interact_req, 11, u64::from(BEACH_CHEST_ENTITY_ID));

        let (rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::GADGET_INTERACT_REQ,
            7,
            710,
            interact_req,
        ));
        assert!(session.beach_chest_opened);
        assert!(rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::GADGET_STATE_NOTIFY));
        assert!(rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::STORE_ITEM_CHANGE_NOTIFY));
        assert!(rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ITEM_ADD_HINT_NOTIFY));
        assert!(rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::GADGET_INTERACT_RSP));

        // Equip Festering Desire (SwordOneHand) -> succeeds
        let mut wear_sword = Vec::new();
        wire::push_varint_field(&mut wear_sword, 4, 0x0200_0000_0000_1413);
        wire::push_varint_field(&mut wear_sword, 8, STARTER_AVATAR_GUID);
        let (eq_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WEAR_EQUIP_REQ,
            8,
            720,
            wear_sword,
        ));
        assert_eq!(session.equipped_weapon.1, FESTERING_DESIRE_ID);
        assert!(eq_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY));

        // Equip Bow (15101) on Swordsman Traveler -> rejected
        let mut wear_bow = Vec::new();
        wire::push_varint_field(&mut wear_bow, 4, STARTER_BOW_GUID);
        wire::push_varint_field(&mut wear_bow, 8, STARTER_AVATAR_GUID);
        let (bow_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WEAR_EQUIP_REQ,
            9,
            730,
            wear_bow,
        ));
        assert_eq!(session.equipped_weapon.1, FESTERING_DESIRE_ID);
        assert!(!bow_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY));

        // Equip 4-star artifact (51440) -> succeeds
        let mut wear_art = Vec::new();
        wire::push_varint_field(&mut wear_art, 4, 0x0300_0000_0000_5144);
        wire::push_varint_field(&mut wear_art, 8, STARTER_AVATAR_GUID);
        session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WEAR_EQUIP_REQ,
            10,
            740,
            wear_art,
        ));
        assert_eq!(
            session.equipped_reliquaries.get(&4).copied(),
            Some((0x0300_0000_0000_5144, 51440))
        );
    }

    #[test]
    fn stamina_drains_on_dash_climb_swim_and_recovers_on_standby() {
        let mut session = V72Session::default();
        assert_eq!(session.object_world.player.stamina, 10_000);

        let prop = session.apply_stamina_step(6, 100); // MOTION_DASH
        assert!(prop.is_some());
        assert_eq!(session.object_world.player.stamina, 9_750);

        let _ = session.apply_stamina_step(7, 101); // MOTION_CLIMB
        assert_eq!(session.object_world.player.stamina, 9_570);

        let _ = session.apply_stamina_step(14, 102); // MOTION_SWIM_MOVE
        assert_eq!(session.object_world.player.stamina, 9_390);

        let _ = session.apply_stamina_step(2, 103); // MOTION_STANDBY
        assert_eq!(session.object_world.player.stamina, 9_690);
    }

    #[test]
    fn spatial_quest_event_advances_and_emits_quest_list_notify() {
        let mut session = V72Session::default();
        assert_eq!(
            session.quest_orchestrator.active_stage().map(|s| s.quest_id),
            Some(35104)
        );

        let mut pos_bytes = Vec::new();
        wire::push_f32_field(&mut pos_bytes, 1, 2740.35);
        wire::push_f32_field(&mut pos_bytes, 2, 194.51);
        wire::push_f32_field(&mut pos_bytes, 3, -1720.01);

        let mut motion_bytes = Vec::new();
        wire::push_bytes_field(&mut motion_bytes, 1, &pos_bytes);
        wire::push_varint_field(&mut motion_bytes, 4, 5); // MOTION_RUN

        let mut move_bytes = Vec::new();
        wire::push_varint_field(&mut move_bytes, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_bytes_field(&mut move_bytes, 2, &motion_bytes);

        let mut invoke_bytes = Vec::new();
        wire::push_varint_field(&mut invoke_bytes, 6, 7);
        wire::push_bytes_field(&mut invoke_bytes, 8, &move_bytes);

        let mut combat_notify = Vec::new();
        wire::push_bytes_field(&mut combat_notify, 14, &invoke_bytes);

        let mut union_cmd = Vec::new();
        wire::push_varint_field(
            &mut union_cmd,
            2,
            u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY),
        );
        wire::push_bytes_field(&mut union_cmd, 14, &combat_notify);

        let mut union_notify = Vec::new();
        wire::push_bytes_field(&mut union_notify, 12, &union_cmd);

        let (rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNION_CMD_NOTIFY,
            11,
            900,
            union_notify,
        ));
        assert!(rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY));
        assert_eq!(
            session.quest_orchestrator.active_stage().map(|s| s.quest_id),
            Some(35101)
        );

        // Advance through 35101 -> 35205 -> 35301 -> 35402 (Amber joins at end of forest)
        for (x, y, z) in [
            (2655.0, 204.0, -1520.0),
            (2566.12, 214.09, -1323.47),
            (2530.0, 215.0, -1355.0),
        ] {
            session.quest_orchestrator.tick(3, Vec3::new(x, y, z));
        }
        assert_eq!(
            session.quest_orchestrator.active_stage().map(|s| s.quest_id),
            Some(35402)
        );

        let mut amber_pos = Vec::new();
        wire::push_f32_field(&mut amber_pos, 1, 2503.88);
        wire::push_f32_field(&mut amber_pos, 2, 215.54);
        wire::push_f32_field(&mut amber_pos, 3, -1385.58);
        let mut amber_motion = Vec::new();
        wire::push_bytes_field(&mut amber_motion, 1, &amber_pos);
        wire::push_varint_field(&mut amber_motion, 4, 5);
        let mut amber_move = Vec::new();
        wire::push_varint_field(&mut amber_move, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_bytes_field(&mut amber_move, 2, &amber_motion);
        let mut amber_invoke = Vec::new();
        wire::push_varint_field(&mut amber_invoke, 6, 7);
        wire::push_bytes_field(&mut amber_invoke, 8, &amber_move);
        let mut amber_combat = Vec::new();
        wire::push_bytes_field(&mut amber_combat, 14, &amber_invoke);
        let mut amber_uc = Vec::new();
        wire::push_varint_field(&mut amber_uc, 2, u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY));
        wire::push_bytes_field(&mut amber_uc, 14, &amber_combat);
        let mut amber_uc_ntf = Vec::new();
        wire::push_bytes_field(&mut amber_uc_ntf, 12, &amber_uc);

        let (amber_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNION_CMD_NOTIFY,
            12,
            950,
            amber_uc_ntf,
        ));
        // Amber must NOT unlock prematurely from legacy QuestOrchestrator before RealQuestEngine finishes 35402
        assert!(!session.amber_unlocked);
        assert!(amber_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY));
    }

    #[test]
    fn dat_save_persists_chosen_twin_chest_and_quest_state() {
        let tmp_dat = std::env::temp_dir().join("teyvat_v72_save_test.dat");
        let _ = std::fs::remove_file(&tmp_dat);

        let mut s1 = V72Session::default();
        s1.save_path = Some(tmp_dat.clone());
        s1.chosen_avatar_id = Some(10000007); // Lumine
        s1.beach_chest_opened = true;
        s1.object_world.player.pos = Vec3::new(2566.12, 214.09, -1323.47);
        s1.save_world_dat();

        let mut s2 = V72Session::default();
        s2.save_path = Some(tmp_dat.clone());
        s2.load_world_dat();
        assert_eq!(s2.chosen_avatar_id, Some(10000007));
        assert!(s2.beach_chest_opened);
        assert!((s2.object_world.player.pos.x - 2566.12).abs() < 0.01);

        let _ = std::fs::remove_file(&tmp_dat);
    }

    #[test]
    fn traveler_stats_table_and_equip_bonus_recalculate_correctly() {
        assert_eq!(
            V72Session::traveler_base_stats(0, 1),
            (911.791, 17.808, 57.225, 0.0)
        );
        assert_eq!(
            V72Session::traveler_base_stats(6, 90),
            (10875.0, 212.0, 683.0, 0.24)
        );

        let mut session = V72Session::default();
        // Default: lv 1 Traveler (17.808) + starter sword (23) = 40.808 ATK
        let base_stats = session.compute_active_avatar_stats();
        assert!((base_stats[2].1 - 40.808).abs() < 0.01);

        // Equip Festering Desire (+42 ATK, +10% ER) + Flower (+717 HP) + Plume (+47 ATK)
        session.equipped_weapon = (0x0200_0000_0000_1413, FESTERING_DESIRE_ID);
        session.equipped_reliquaries.insert(4, (1, 51440));
        session.equipped_reliquaries.insert(2, (2, 51420));
        session.unlocked_resonances.push("Anemo".to_string()); // +10% CR
        let boosted = session.compute_active_avatar_stats();
        assert!((boosted[11].1 - (911.791 + 717.0)).abs() < 0.01); // MAX_HP
        assert!((boosted[12].1 - (17.808 + 42.0 + 47.0)).abs() < 0.01); // CUR_ATTACK
        assert!((boosted[7].1 - 0.15).abs() < 0.001); // CR = 5% + 10% Anemo
        assert!((boosted[9].1 - 1.10).abs() < 0.001); // ER
    }

    #[test]
    fn beach_chest_disappears_with_vision_die_after_3_seconds() {
        let mut session = V72Session::default();
        let mut interact_req = Vec::new();
        wire::push_varint_field(&mut interact_req, 5, 0);
        wire::push_varint_field(&mut interact_req, 7, u64::from(BEACH_CHEST_GADGET_ID));
        wire::push_varint_field(&mut interact_req, 11, u64::from(BEACH_CHEST_ENTITY_ID));
        session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::GADGET_INTERACT_REQ,
            7,
            100,
            interact_req,
        ));
        let due = session
            .pending_chest_disappear_at
            .expect("disappear scheduled");
        assert!(session.maybe_chest_disappear_notify(due - 1).is_none());
        let disappear = session
            .maybe_chest_disappear_notify(due)
            .expect("disappear notify after 3s");
        assert_eq!(disappear.cmd_id, cmd_v7_2::SCENE_ENTITY_DISAPPEAR_NOTIFY);
        assert!(session.maybe_chest_disappear_notify(due + 1).is_none());
    }

    #[test]
    fn social_detail_rsp_includes_active_avatar_profile_picture() {
        let mut session = V72Session::default();
        session.chosen_avatar_id = Some(10000007);
        let (rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::GET_PLAYER_SOCIAL_DETAIL_REQ,
            7,
            200,
            Vec::new(),
        ));
        assert_eq!(rsps[0].cmd_id, cmd_v7_2::GET_PLAYER_SOCIAL_DETAIL_RSP);
        assert!(!rsps[0].body.is_empty());
    }

    #[test]
    fn avatar_upgrade_and_teleport_unlock_advance_stats_and_quests() {
        let mut session = V72Session::default();
        let mut param = Vec::new();
        wire::push_varint_field(&mut param, 1, 104002); // 5000 EXP
        wire::push_varint_field(&mut param, 2, 1);
        let mut up_req = Vec::new();
        wire::push_varint_field(&mut up_req, 2, STARTER_AVATAR_GUID);
        wire::push_bytes_field(&mut up_req, 8, &param);

        let (up_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::AVATAR_UPGRADE_REQ,
            7,
            300,
            up_req,
        ));
        assert_eq!(session.avatar_level, 6);
        assert!(up_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_UPGRADE_RSP));
        assert!(up_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_FIGHT_PROP_UPDATE_NOTIFY));

        let mut tp_req = Vec::new();
        wire::push_varint_field(&mut tp_req, 2, 3);
        wire::push_varint_field(&mut tp_req, 8, 6); // Teleport point 6
        let (tp_rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNLOCK_TRANS_POINT_REQ,
            8,
            310,
            tp_req,
        ));
        assert!(tp_rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY));
    }

    #[test]
    fn world_chest_spawns_grants_min_5_gems_and_respects_2_day_respawn() {
        let mut session = V72Session::new(CampaignProfile {
            id: 1,
            uid: 100_000_001,
            player_name: "Chronicle".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });

        let mut grid = SceneGrid::new(3);
        let (primogems, respawn_secs) = teyvat_core::classify_chest_gadget(70211101).unwrap();
        assert_eq!(primogems, 5);
        grid.insert(teyvat_core::WorldObject {
            uid: 0xDEAD_BEEF_0001,
            group_id: 133003001,
            config_id: 101,
            pos: Vec3::new(2747.0, 194.6, -1719.0),
            radius_sq: 80.0 * 80.0,
            kind: teyvat_core::WorldObjectKind::Chest {
                gadget_id: 70211101,
                primogems,
                respawn_secs,
            },
        });
        session.object_world.insert_scene(grid);
        session.object_world.player.pos = Vec3::new(2747.0, 194.6, -1719.0);

        let spawned = session.sync_nearby_world_chests_at(1_000_000, 100);
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0].cmd_id, cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY);

        let (&entity_id, &(chest_uid, _, gems, _)) =
            session.world_chest_entities.iter().next().unwrap();
        assert_eq!(chest_uid, 0xDEAD_BEEF_0001);
        assert_eq!(gems, 5);

        let mut interact = Vec::new();
        wire::push_varint_field(&mut interact, 5, 1);
        wire::push_varint_field(&mut interact, 7, 70211101);
        wire::push_varint_field(&mut interact, 11, u64::from(entity_id));
        let (rsps, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::GADGET_INTERACT_REQ,
            10,
            200,
            interact,
        ));
        assert!(rsps
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ITEM_ADD_HINT_NOTIFY));
        assert!(session.opened_chests.contains_key(&0xDEAD_BEEF_0001));

        // Disappears after 3 seconds
        let due = session.pending_world_chest_disappears[0].1;
        assert!(session.drain_world_chest_disappears(due - 1).is_empty());
        assert_eq!(session.drain_world_chest_disappears(due).len(), 1);

        // Respawn blocked before 2 days, allowed after 2 days
        session.spawned_world_chests.clear();
        let opened_at = session.opened_chests[&0xDEAD_BEEF_0001];
        assert!(session
            .sync_nearby_world_chests_at(
                opened_at + teyvat_core::CHEST_RESPAWN_TWO_DAYS_SECS - 1,
                300
            )
            .is_empty());
        assert_eq!(
            V72Session::traveler_depot_and_skills(true, false),
            (704, &[100553][..])
        );
        assert_eq!(
            V72Session::traveler_depot_and_skills(false, false),
            (504, &[100543][..])
        );
        assert_eq!(
            session
                .sync_nearby_world_chests_at(
                    opened_at + teyvat_core::CHEST_RESPAWN_TWO_DAYS_SECS,
                    301
                )
                .len(),
            1
        );
    }

    #[test]
    fn hydro_slime_real_stats_and_hit_25422_kills_and_triggers_lua_die() {
        let mut session = V72Session::new(CampaignProfile {
            id: 1,
            uid: 100_000_011,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        let slime_eid = 0x0200_1430u32;
        let appear = session.spawn_monster_entity(
            slime_eid,
            20011001,
            133003429,
            1430,
            2,
            (2701.025, 194.500, -1663.234),
            100,
        );
        assert_eq!(appear.cmd_id, cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY);
        let state = session.monster_states.get(&slime_eid).expect("slime state");
        assert!((state.max_hp - 74.1024).abs() < 0.2 || (state.max_hp - 80.0).abs() < 0.1);
        assert!(state.alive);

        // Build UnionCmdNotify (24007) -> CombatInvocationsNotify (5791) -> CombatInvokeEntry (argument_type=1)
        let mut atk_res = Vec::new();
        wire::push_varint_field(&mut atk_res, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_varint_field(&mut atk_res, 4, u64::from(slime_eid));
        wire::push_f32_field(&mut atk_res, 14, 10.0);
        let mut hit_info = Vec::new();
        wire::push_bytes_field(&mut hit_info, 12, &atk_res);
        let mut invoke_entry = Vec::new();
        wire::push_varint_field(&mut invoke_entry, 6, 1); // COMBAT_EVT_BEING_HIT
        wire::push_bytes_field(&mut invoke_entry, 8, &hit_info);
        let mut combat_ntf = Vec::new();
        wire::push_bytes_field(&mut combat_ntf, 14, &invoke_entry);
        let mut union_cmd = Vec::new();
        wire::push_varint_field(
            &mut union_cmd,
            2,
            u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY),
        );
        wire::push_bytes_field(&mut union_cmd, 14, &combat_ntf);
        let mut union_body = Vec::new();
        wire::push_bytes_field(&mut union_body, 12, &union_cmd);

        let mut saw_hp_update = false;
        let mut saw_life_dead = false;
        for step in 0..16 {
            let (out, _) = session.handle_frame(&PacketFrame::with_seq(
                cmd_v7_2::UNION_CMD_NOTIFY,
                7,
                200 + step * 50,
                union_body.clone(),
            ));
            if out
                .iter()
                .any(|f| f.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY)
            {
                saw_hp_update = true;
            }
            if out
                .iter()
                .any(|f| f.cmd_id == cmd_v7_2::LIFE_STATE_CHANGE_NOTIFY)
            {
                saw_life_dead = true;
                break;
            }
        }
        assert!(saw_hp_update, "must emit EntityFightPropUpdateNotify (23211)");
        assert!(saw_life_dead, "repeated hits must emit LifeStateChangeNotify (7450)");
        assert!(!session.monster_states[&slime_eid].alive);
        // Disappear is delayed ~1.8s for death animation
        let due = session.pending_monster_disappears[0].1;
        assert!(session.drain_monster_disappears(due - 1).is_empty());
        assert_eq!(
            session.drain_monster_disappears(due)[0].cmd_id,
            cmd_v7_2::SCENE_ENTITY_DISAPPEAR_NOTIFY
        );
    }

    #[test]
    fn aoe_self_damage_and_locked_elemental_hits_leave_traveler_hp_intact() {
        let mut session = V72Session::new(CampaignProfile {
            id: 1,
            uid: 100_000_012,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        let hp_before = session.active_avatar().hp;

        // Simulate AoE self-hit via UnionCmdNotify (target == attacker == STARTER_AVATAR_ENTITY_ID)
        let mut atk_res = Vec::new();
        wire::push_varint_field(&mut atk_res, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_varint_field(&mut atk_res, 4, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_f32_field(&mut atk_res, 14, 50.0);
        let mut hit_info = Vec::new();
        wire::push_bytes_field(&mut hit_info, 12, &atk_res);
        let mut invoke_entry = Vec::new();
        wire::push_varint_field(&mut invoke_entry, 6, 1);
        wire::push_bytes_field(&mut invoke_entry, 8, &hit_info);
        let mut combat_ntf = Vec::new();
        wire::push_bytes_field(&mut combat_ntf, 14, &invoke_entry);
        let mut union_cmd = Vec::new();
        wire::push_varint_field(
            &mut union_cmd,
            2,
            u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY),
        );
        wire::push_bytes_field(&mut union_cmd, 14, &combat_ntf);
        let mut self_hit_body = Vec::new();
        wire::push_bytes_field(&mut self_hit_body, 12, &union_cmd);

        let (out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNION_CMD_NOTIFY,
            7,
            300,
            self_hit_body,
        ));
        assert!(out.is_empty());
        assert_eq!(session.active_avatar().hp, hp_before);

        // Also verify blocked E skill (10067) before Statue [3, 7] cannot damage a monster
        let slime_eid = 0x0200_1430u32;
        session.spawn_monster_entity(
            slime_eid,
            20011001,
            133003429,
            1430,
            2,
            (2701.025, 194.500, -1663.234),
            350,
        );
        let slime_hp_before = session.monster_states[&slime_eid].cur_hp;
        session.last_skill_id = Some(10067);
        let out_e = session.handle_monster_hit(slime_eid, STARTER_AVATAR_ENTITY_ID, 0.0, 400);
        assert!(out_e.is_empty());
        assert_eq!(session.monster_states[&slime_eid].cur_hp, slime_hp_before);
    }

    #[test]
    fn fall_damage_and_drowning_emit_hp_and_life_state_notifies() {
        let mut session = V72Session::new(CampaignProfile {
            id: 1,
            uid: 100_000_013,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        // Tiny <6m hop (Y=202 -> Y=200) must NEVER trigger fall damage even if MOTION_LAND_SPEED spiked
        assert!(session.apply_fall_and_drown_check(202.0, -5.0, 12, 900).is_empty());
        assert!(session.apply_fall_and_drown_check(200.5, -26.0, 38, 950).is_empty());
        assert!(session.apply_fall_and_drown_check(200.0, 0.0, 20, 980).is_empty());

        // Fall damage: MOTION_LAND_SPEED (38) with speed_y = -25.5 -> MOTION_FALL_ON_GROUND (20)
        let land = session.apply_fall_and_drown_check(200.0, -25.5, 38, 1000);
        assert!(land.is_empty());
        let fall = session.apply_fall_and_drown_check(194.6, 0.0, 20, 1100);
        assert!(fall
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY));
        assert!(fall
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY));

        // Height-based fall damage: freefall from Y=230 -> ground Y=200 (30m fatal)
        assert!(session.apply_fall_and_drown_check(230.0, -5.0, 12, 1150).is_empty());
        let fatal_height = session.apply_fall_and_drown_check(200.0, 0.0, 2, 1180);
        assert!(fatal_height
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_DIE_NOTIFY));

        // Drowning: swimming (14) with 0 stamina -> LIFE_DEAD + PLAYER_DIE_DRAWN
        session.object_world.player.stamina = 0;
        let drown = session.apply_fall_and_drown_check(194.0, 0.0, 14, 1200);
        assert!(drown
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_LIFE_STATE_CHANGE_NOTIFY));
        assert!(drown
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::LIFE_STATE_CHANGE_NOTIFY));
        assert!(drown
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_DIE_NOTIFY));

        // Revive via WORLD_PLAYER_REVIVE_REQ -> restores HP + PLAYER_ENTER_SCENE_NOTIFY + WORLD_PLAYER_REVIVE_RSP
        let (revive, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WORLD_PLAYER_REVIVE_REQ,
            9,
            1500,
            Vec::new(),
        ));
        assert!(revive
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_REVIVE_RSP));
        assert!(revive
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_ENTER_SCENE_NOTIFY));
        assert!(session.active_avatar().hp > 0);
    }

    fn build_union_move_frame(pos: Vec3, speed_y: f32, motion_state: u64, now: u64) -> PacketFrame {
        let pos_bytes = wire::encode_vector(pos.x, pos.y, pos.z);
        let speed_bytes = wire::encode_vector(0.0, speed_y, 0.0);
        let mut motion = Vec::new();
        wire::push_bytes_field(&mut motion, 1, &pos_bytes);
        wire::push_bytes_field(&mut motion, 3, &speed_bytes);
        wire::push_varint_field(&mut motion, 4, motion_state);
        let mut move_info = Vec::new();
        wire::push_varint_field(&mut move_info, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_bytes_field(&mut move_info, 2, &motion);
        let mut invoke = Vec::new();
        wire::push_varint_field(&mut invoke, 6, 7); // ENTITY_MOVE
        wire::push_bytes_field(&mut invoke, 8, &move_info);
        let mut combat_notif = Vec::new();
        wire::push_bytes_field(&mut combat_notif, 14, &invoke);
        let mut union_cmd = Vec::new();
        wire::push_varint_field(&mut union_cmd, 2, u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY));
        wire::push_bytes_field(&mut union_cmd, 14, &combat_notif);
        let mut body = Vec::new();
        wire::push_bytes_field(&mut body, 12, &union_cmd);
        PacketFrame::with_seq(cmd_v7_2::UNION_CMD_NOTIFY, 7, now, body)
    }

    #[test]
    fn integration_beach_spawn_activates_paimon_and_spawns_hydro_slime() {
        let mut session = V72Session::new(CampaignProfile {
            id: 99,
            uid: 100_000_099,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        session.chosen_avatar_id = Some(10000007);
        session
            .real_quest_engine
            .on_event(&QuestEventInput::CompleteTalk(30902));
        session
            .real_quest_engine
            .on_event(&QuestEventInput::CompleteTalk(30904));
        assert!(
            session
                .real_quest_engine
                .subs
                .iter()
                .any(|s| s.sub_id == 35104 && s.state == teyvat_core::QuestStageStatus::Active),
            "35104 (Paimon on beach) must be active after intro"
        );

        // Approach Paimon at (2737.866, 194.600, -1709.313) -> finishes 35104, then 35100
        let (out1, _) = session.handle_frame(&build_union_move_frame(
            Vec3::new(2737.866, 194.600, -1709.313),
            0.0,
            3,
            1000,
        ));
        assert!(out1.iter().any(|p| p.cmd_id == cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY));
        let (out2, _) = session.handle_frame(&build_union_move_frame(
            Vec3::new(2737.866, 194.600, -1709.313),
            0.0,
            3,
            1100,
        ));
        assert!(out2.iter().any(|p| p.cmd_id == cmd_v7_2::QUEST_LIST_UPDATE_NOTIFY));

        // Walk toward Hydro Slime at (2701.025, 194.500, -1663.234) -> spawns 133003429 Slime
        let (out3, _) = session.handle_frame(&build_union_move_frame(
            Vec3::new(2701.025, 194.500, -1663.234),
            0.0,
            3,
            1200,
        ));
        assert!(
            out3.iter()
                .any(|p| p.cmd_id == cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY),
            "approaching beach path must spawn Hydro Slime 133003429"
        );
        assert!(session.monster_states.contains_key(&0x0200_1430));
    }

    #[test]
    fn integration_slime_hit_death_fall_and_drown_emit_expected_packets() {
        let mut session = V72Session::new(CampaignProfile {
            id: 100,
            uid: 100_000_100,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        session.chosen_avatar_id = Some(10000007);
        let slime_eid = 0x0200_1430;
        session.spawn_monster_entity(
            slime_eid,
            20011001,
            133003429,
            1430,
            2,
            (2701.025, 194.500, -1663.234),
            100,
        );

        // (b) Hit Slime via UNION_CMD_NOTIFY (COMBAT_EVT_BEING_HIT) -> emits 23211 + 2257
        let mut atk_res = Vec::new();
        wire::push_varint_field(&mut atk_res, 1, u64::from(STARTER_AVATAR_ENTITY_ID));
        wire::push_varint_field(&mut atk_res, 4, u64::from(slime_eid));
        wire::push_f32_field(&mut atk_res, 14, 10.0);
        let mut hit_info = Vec::new();
        wire::push_bytes_field(&mut hit_info, 12, &atk_res);
        let mut invoke_entry = Vec::new();
        wire::push_varint_field(&mut invoke_entry, 6, 1); // COMBAT_EVT_BEING_HIT
        wire::push_bytes_field(&mut invoke_entry, 8, &hit_info);
        let mut combat_ntf = Vec::new();
        wire::push_bytes_field(&mut combat_ntf, 14, &invoke_entry);
        let mut union_cmd = Vec::new();
        wire::push_varint_field(&mut union_cmd, 2, u64::from(cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY));
        wire::push_bytes_field(&mut union_cmd, 14, &combat_ntf);
        let mut hit_body = Vec::new();
        wire::push_bytes_field(&mut hit_body, 12, &union_cmd);

        let (hit_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNION_CMD_NOTIFY,
            7,
            200,
            hit_body.clone(),
        ));
        assert!(hit_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY));
        assert!(hit_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY));

        // (c) Kill Slime -> emits LifeStateChangeNotify (7450) immediately, 1530 only after 1.8s
        let mut saw_life_dead = false;
        for step in 1..20 {
            let (out, _) = session.handle_frame(&PacketFrame::with_seq(
                cmd_v7_2::UNION_CMD_NOTIFY,
                7,
                200 + step * 50,
                hit_body.clone(),
            ));
            if out
                .iter()
                .any(|p| p.cmd_id == cmd_v7_2::LIFE_STATE_CHANGE_NOTIFY)
            {
                saw_life_dead = true;
                assert!(
                    !out.iter()
                        .any(|p| p.cmd_id == cmd_v7_2::SCENE_ENTITY_DISAPPEAR_NOTIFY),
                    "1530 must be delayed 1.8s after LifeStateChangeNotify"
                );
                break;
            }
        }
        assert!(saw_life_dead);

        // (d) Fatal fall via UNION_CMD_NOTIFY -> 4889 + revive restores HP
        let _ = session.handle_frame(&build_union_move_frame(
            Vec3::new(2744.0, 195.0, -1719.0),
            -35.0,
            38,
            2000,
        ));
        let (fall_out, _) = session.handle_frame(&build_union_move_frame(
            Vec3::new(2744.0, 194.6, -1719.0),
            0.0,
            20,
            2100,
        ));
        assert!(fall_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_DIE_NOTIFY));
        let (rev_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WORLD_PLAYER_REVIVE_REQ,
            8,
            2200,
            Vec::new(),
        ));
        assert!(rev_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_REVIVE_RSP));
        assert!(session.active_avatar().hp > 0);

        // (e) Drowning via UNION_CMD_NOTIFY with 0 stamina -> 4889
        session.object_world.player.stamina = 0;
        let (drown_out, _) = session.handle_frame(&build_union_move_frame(
            Vec3::new(2744.0, 194.0, -1719.0),
            0.0,
            14,
            2300,
        ));
        assert!(drown_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_DIE_NOTIFY));
    }

    #[test]
    fn integration_scene_grid_streaming_dedup_and_domain_handlers() {
        let mut session = V72Session::new(CampaignProfile {
            id: 101,
            uid: 100_000_101,
            player_name: "Traveler".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        session.scene_ready = true;

        let mut grid = SceneGrid::new(3);
        grid.insert(teyvat_core::WorldObject {
            uid: 5001,
            group_id: 133003429,
            config_id: 1430,
            pos: Vec3::new(2701.0, 194.5, -1663.2),
            radius_sq: 100.0,
            kind: teyvat_core::WorldObjectKind::Monster {
                monster_id: 20011001,
                level: 2,
            },
        });
        grid.insert(teyvat_core::WorldObject {
            uid: 5002,
            group_id: 133003999,
            config_id: 9901,
            pos: Vec3::new(2704.0, 195.2, -1660.0),
            radius_sq: 100.0,
            kind: teyvat_core::WorldObjectKind::Monster {
                monster_id: 20011001,
                level: 3,
            },
        });

        let first = session.stream_scene_grid_spawns_with_grid(
            &grid,
            Vec3::new(2702.0, 194.5, -1662.0),
            1000,
        );
        assert_eq!(first.len(), 1, "133003429:1430 reserved for prologue; only 133003999:9901 spawns");
        assert_eq!(first[0].cmd_id, cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY);

        let second = session.stream_scene_grid_spawns_with_grid(
            &grid,
            Vec3::new(2702.0, 194.5, -1662.0),
            1100,
        );
        assert!(second.is_empty(), "must not duplicate already streamed entities");

        // Verify domain handlers: PLAYER_SET_PAUSE_REQ, WEAR_EQUIP_REQ, SELECT_WORKTOP_OPTION_REQ
        let (pause_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::PLAYER_SET_PAUSE_REQ,
            1,
            1200,
            Vec::new(),
        ));
        assert_eq!(pause_out[0].cmd_id, cmd_v7_2::PLAYER_SET_PAUSE_RSP);

        let mut wear_body = Vec::new();
        wire::push_varint_field(&mut wear_body, 4, STARTER_WEAPON_GUID);
        wire::push_varint_field(&mut wear_body, 8, STARTER_AVATAR_GUID);
        let (wear_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WEAR_EQUIP_REQ,
            2,
            1300,
            wear_body,
        ));
        assert!(wear_out.iter().any(|p| p.cmd_id == cmd_v7_2::WEAR_EQUIP_RSP));
        assert!(wear_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY));

        // Verify SET_UP_AVATAR_TEAM_REQ (28691) -> SCENE_TEAM_UPDATE_NOTIFY + SET_UP_AVATAR_TEAM_RSP
        let mut packed_team = Vec::new();
        wire::push_varint(&mut packed_team, STARTER_AVATAR_GUID);
        wire::push_varint(&mut packed_team, AMBER_AVATAR_GUID);
        let mut team_req = Vec::new();
        wire::push_varint_field(&mut team_req, 6, 1);
        wire::push_varint_field(&mut team_req, 13, STARTER_AVATAR_GUID);
        wire::push_bytes_field(&mut team_req, 15, &packed_team);
        let (team_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::SET_UP_AVATAR_TEAM_REQ,
            3,
            1400,
            team_req,
        ));
        assert!(team_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_TEAM_UPDATE_NOTIFY));
        assert!(team_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SET_UP_AVATAR_TEAM_RSP));

        // Verify SCENE_ENTITY_DROWN_REQ (1724) -> SCENE_ENTITY_DROWN_RSP
        let mut drown_req = Vec::new();
        wire::push_varint_field(&mut drown_req, 4, 0x0200_0001);
        let (drown_rsp, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::SCENE_ENTITY_DROWN_REQ,
            4,
            1500,
            drown_req,
        ));
        assert!(drown_rsp
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_ENTITY_DROWN_RSP));
    }

    #[test]
    fn monster_counter_attack_revive_and_fresh_campaign_quest_chain() {
        let db_path = std::env::temp_dir().join("teyvat_test_counter_attack.db");
        let _ = std::fs::remove_file(&db_path);
        let store = Arc::new(Mutex::new(CampaignStore::open(&db_path).expect("db")));
        let profile = store
            .lock()
            .unwrap()
            .create_campaign("FreshTraveler")
            .expect("create campaign");

        let mut session = V72Session::with_store(profile.clone(), store.clone());
        session.save_path = None; // isolate from local disk .dat
        session.chosen_avatar_id = Some(10000007);
        session.real_quest_engine.on_event(&QuestEventInput::CompleteTalk(30902));
        session.real_quest_engine.on_event(&QuestEventInput::CompleteTalk(30904));
        assert!(session
            .real_quest_engine
            .subs
            .iter()
            .any(|s| s.sub_id == 35104 && s.state == teyvat_core::QuestStageStatus::Active));

        // Spawn a tougher monster at player pos, hit it -> aggro + periodic counter-attack
        let mob_eid = 0x0200_1999u32;
        session.spawn_monster_entity(
            mob_eid,
            20011001,
            133003429,
            1430,
            10,
            (2701.0, 194.5, -1663.0),
            1000,
        );
        if let Some(m) = session.monster_states.get_mut(&mob_eid) {
            m.cur_hp = 500.0;
            m.max_hp = 500.0;
            m.atk = 80.0;
        }
        let hit_out = session.handle_monster_hit(mob_eid, STARTER_AVATAR_ENTITY_ID, 0.0, 2000);
        assert!(hit_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY));
        assert!(session.monster_states[&mob_eid].aggro);

        let hp_before = session.active_avatar().hp;
        let counter_out =
            session.tick_monster_counter_attacks(Vec3::new(2702.0, 194.5, -1663.0), 4000);
        assert!(counter_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY));
        assert!(session.active_avatar().hp < hp_before);

        // AVATAR_DIE_ANIMATION_END_REQ (28357) -> AVATAR_DIE_ANIMATION_END_RSP (29820)
        let (die_end_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::AVATAR_DIE_ANIMATION_END_REQ,
            7,
            4500,
            Vec::new(),
        ));
        assert!(die_end_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_DIE_ANIMATION_END_RSP));

        // Revive logs SceneChanged in SQLite event_log
        let (revive_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::WORLD_PLAYER_REVIVE_REQ,
            7,
            5000,
            Vec::new(),
        ));
        assert!(revive_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::WORLD_PLAYER_REVIVE_RSP));
        let events = store
            .lock()
            .unwrap()
            .list_event_log(profile.id, 0)
            .expect("event_log");
        assert!(events.iter().any(|e| e.event.kind_name() == "DamageApplied"));
        assert!(events.iter().any(|e| e.event.kind_name() == "SceneChanged"));
    }

    #[test]
    fn elemental_energy_particles_reactions_and_monster_loot_persist_in_sqlite() {
        let reg = teyvat_core::ReactionRegistry::default_v72();
        assert_eq!(
            reg.find_rule(teyvat_core::Element::Pyro, teyvat_core::Element::Hydro)
                .map(|r| r.mihoyo_name),
            Some("REACTION_STEAM")
        );
        assert_eq!(
            teyvat_core::ElementalReaction::LunarCharged.mihoyo_name(),
            "REACTION_MOONSHOCK"
        );
        assert_eq!(
            teyvat_core::ElementalReaction::LunarBloom.mihoyo_name(),
            "REACTION_MOONOVERGROW"
        );

        let db_path = std::env::temp_dir().join("teyvat_test_elem_loot.db");
        let _ = std::fs::remove_file(&db_path);
        let store = Arc::new(Mutex::new(CampaignStore::open(&db_path).expect("db")));
        let profile = store
            .lock()
            .unwrap()
            .create_campaign("ElemTraveler")
            .expect("create campaign");
        let mut session = V72Session::with_store(profile.clone(), store.clone());
        session.save_path = None;
        session.unlocked_resonances.push("Anemo".to_string());

        // Use Anemo Skill (10067) -> generates 9 energy (3 particles) and emits prop 1004
        let mut skill_req = Vec::new();
        wire::push_varint_field(&mut skill_req, 14, 10067);
        let (skill_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::EVT_DO_SKILL_SUCC_NOTIFY,
            7,
            1000,
            skill_req,
        ));
        assert!(skill_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY));
        assert_eq!(session.active_avatar().energy, 9);

        // Spawn Hydro Slime with Hydro aura, hit with Anemo Skill -> Swirl + kill -> loot persisted
        let slime_eid = 0x0200_1444u32;
        session.spawn_monster_entity(
            slime_eid,
            20011001,
            133003429,
            1430,
            2,
            (2701.0, 194.5, -1663.0),
            1100,
        );
        if let Some(m) = session.monster_states.get_mut(&slime_eid) {
            m.auras.primary = Some(teyvat_core::ElementalAura::new(
                teyvat_core::Element::Hydro,
                1.0,
            ));
            m.cur_hp = 15.0;
        }
        let kill_out = session.handle_monster_hit(slime_eid, STARTER_AVATAR_ENTITY_ID, 0.0, 1200);
        assert!(kill_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::LIFE_STATE_CHANGE_NOTIFY));
        assert!(!session.monster_states[&slime_eid].alive);

        let items = store
            .lock()
            .unwrap()
            .list_inventory_items(profile.id)
            .expect("items");
        assert!(items.iter().any(|i| i.item_id == 202 && i.count > 0)); // Mora
        assert!(items.iter().any(|i| i.item_id == 102 && i.count > 0)); // AdventureExp
        assert!(items.iter().any(|i| i.item_id == 112002 && i.count > 0)); // Slime Condensate
    }

    #[test]
    fn data_driven_scene_points_statue_heal_teleport_group_aggro_and_prologue_354xx() {
        let db_path = std::env::temp_dir().join("teyvat_test_world_b.db");
        let _ = std::fs::remove_file(&db_path);
        let store = Arc::new(Mutex::new(CampaignStore::open(&db_path).expect("db")));
        let profile = store
            .lock()
            .unwrap()
            .create_campaign("MondstadtTester")
            .expect("create campaign");
        let mut session = V72Session::with_store(profile.clone(), store.clone());
        session.save_path = None;

        // 1. Locked teleport point (7) is rejected by SCENE_TRANS_TO_POINT_REQ
        let mut trans_req = Vec::new();
        wire::push_varint_field(&mut trans_req, 2, 3);
        wire::push_varint_field(&mut trans_req, 5, 7);
        let (locked_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::SCENE_TRANS_TO_POINT_REQ,
            7,
            1000,
            trans_req.clone(),
        ));
        assert!(locked_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_TRANS_TO_POINT_RSP));
        assert!(!locked_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_ENTER_SCENE_NOTIFY));

        // 2. Unlock Statue [3, 7] -> heals injured avatar, persists point_unlocked, unlocks Anemo
        {
            let mut av = session.active_avatar();
            av.hp = 100;
            store
                .lock()
                .unwrap()
                .upsert_avatar(profile.id, &av)
                .unwrap();
        }
        let mut unlock_req = Vec::new();
        wire::push_varint_field(&mut unlock_req, 2, 3);
        wire::push_varint_field(&mut unlock_req, 8, 7);
        let (unlock_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNLOCK_TRANS_POINT_REQ,
            7,
            1100,
            unlock_req,
        ));
        assert!(unlock_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_POINT_UNLOCK_NOTIFY));
        assert!(session.active_avatar().hp > 100);
        assert!(session.unlocked_resonances.iter().any(|r| r == "Anemo"));

        // 3. Validated teleport to unlocked Statue [3, 7] moves player to real tran_pos from scene3_point.json
        let (tp_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::SCENE_TRANS_TO_POINT_REQ,
            7,
            1200,
            trans_req,
        ));
        assert!(tp_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::PLAYER_ENTER_SCENE_NOTIFY));
        assert!((session.object_world.player.pos.x - 2564.53).abs() < 2.0);

        // 4. Camp group aggro + leash > 35m
        session.spawn_monster_entity(
            0x0200_2001,
            20011001,
            133003999,
            1,
            5,
            (2600.0, 200.0, -1600.0),
            1300,
        );
        session.spawn_monster_entity(
            0x0200_2002,
            20011001,
            133003999,
            2,
            5,
            (2604.0, 200.0, -1600.0),
            1300,
        );
        if let Some(m) = session.monster_states.get_mut(&0x0200_2001) {
            m.cur_hp = 500.0;
        }
        let _ = session.handle_monster_hit(0x0200_2001, STARTER_AVATAR_ENTITY_ID, 0.0, 1400);
        assert!(session.monster_states[&0x0200_2001].aggro);
        assert!(session.monster_states[&0x0200_2002].aggro); // group aggro!
        let _ = session.tick_monster_counter_attacks(Vec3::new(2700.0, 200.0, -1600.0), 4000);
        assert!(!session.monster_states[&0x0200_2001].aggro); // leashed!

        // 5. Prologue chain from beach (351xx -> 352xx -> 353xx -> 354xx) without .dat
        session
            .real_quest_engine
            .on_event(&QuestEventInput::CompleteTalk(30902));
        session
            .real_quest_engine
            .on_event(&QuestEventInput::CompleteTalk(30904));
        assert!(session
            .real_quest_engine
            .subs
            .iter()
            .any(|s| s.sub_id == 35104 && s.state == teyvat_core::QuestStageStatus::Active));
    }

    #[test]
    fn full_mondstadt_prologue_acts_domains_ar_and_party_unlock() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let excel_dir = PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources/ExcelBinOutput");
        if !excel_dir.join("PlayerLevelExcelConfigData.json").exists() {
            return;
        }
        let db_path = std::env::temp_dir().join("teyvat_test_mondstadt_full.db");
        let _ = std::fs::remove_file(&db_path);
        let store = Arc::new(Mutex::new(CampaignStore::open(&db_path).expect("db")));
        let profile = store
            .lock()
            .unwrap()
            .create_campaign("PrologueFull")
            .expect("create campaign");
        let mut session = V72Session::with_store(profile.clone(), store.clone());
        session.save_path = None;

        // 1. Beach -> Statue [3, 7] -> QUEST_CREATE_ENTITY_REQ
        session
            .real_quest_engine
            .on_event(&QuestEventInput::CompleteTalk(30902));
        session
            .real_quest_engine
            .on_event(&QuestEventInput::CompleteTalk(30904));
        assert!(session.real_quest_engine.subs.len() >= 20);

        let (qce_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::QUEST_CREATE_ENTITY_REQ,
            7,
            1000,
            Vec::new(),
        ));
        assert!(qce_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::QUEST_CREATE_ENTITY_RSP));

        // 2. Unlock Statue [3, 7] -> Anemo resonance
        let mut unlock_req = Vec::new();
        wire::push_varint_field(&mut unlock_req, 2, 3);
        wire::push_varint_field(&mut unlock_req, 8, 7);
        let _ = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNLOCK_TRANS_POINT_REQ,
            7,
            1100,
            unlock_req,
        ));
        assert!(session.unlocked_resonances.iter().any(|r| r == "Anemo"));

        // 3. Prologue Domain + AR progression + Unlock Amber, Kaeya, Lisa via AvatarSpec
        let levels = teyvat_core::PlayerLevelTable::load_from_excel_dir(&excel_dir).unwrap();
        let rewards = teyvat_core::RewardTable::load_from_excel_dir(&excel_dir).unwrap();
        let dungeons = teyvat_core::DungeonTable::load_from_excel_dir(&excel_dir).unwrap();

        let mut ar = teyvat_core::AdventureRankState::default();
        let unlocked_rids = ar.grant_exp(1200, &levels);
        assert!(ar.level >= 3);
        for rid in unlocked_rids {
            if let Some(rw) = rewards.get(rid) {
                teyvat_core::grant_reward_to_store(&store.lock().unwrap(), profile.id, rw, 50)
                    .unwrap();
            }
        }

        let dg = dungeons.get(4).expect("Temple domain");
        let mut domain = teyvat_core::ActiveDomainRun::enter(
            dg,
            2,
            3,
            Vec3::new(2250.0, 210.0, -900.0),
        );
        assert!(!domain.advance_wave());
        assert!(domain.advance_wave());
        assert!(domain.cleared);

        for (idx, aid) in [10000021u32, 10000015, 10000006].into_iter().enumerate() {
            teyvat_core::unlock_companion_in_store(
                &store.lock().unwrap(),
                profile.id,
                aid,
                0x0100_0020 + idx as u32,
                200 + idx as u64,
            )
            .unwrap()
            .expect("companion spec");
        }
        let avatars = store.lock().unwrap().list_avatars(profile.id).unwrap();
        assert!(avatars.iter().any(|a| a.avatar_id == 10000021));
        assert!(avatars.iter().any(|a| a.avatar_id == 10000015));
        assert!(avatars.iter().any(|a| a.avatar_id == 10000006));
    }

    #[test]
    fn no_element_traveler_statue_unlock_lua_regions_fauna_gather_and_oculus() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let scripts_dir = PathBuf::from(&home).join(".local/share/teyvat-chronicle/v7.2/resources/Scripts/Scene/3");
        if scripts_dir.join("scene3_group133003079.lua").exists() {
            let regs = teyvat_core::extract_lua_group_regions(&scripts_dir, 3, 133003079)
                .expect("lua regions");
            assert!(!regs.is_empty());
            assert!((regs[0].pos.x - 2503.883).abs() < 0.1);
        }

        let db_path = std::env::temp_dir().join("teyvat_test_phase2b.db");
        let _ = std::fs::remove_file(&db_path);
        let store = Arc::new(Mutex::new(CampaignStore::open(&db_path).expect("db")));
        let profile = store.lock().unwrap().create_campaign("Phase2B").unwrap();
        let mut session = V72Session::with_store(profile.clone(), store.clone());
        session.save_path = None;

        // 1. Starts pre-resonance (depot 704 / normal skill 100553 only), unlocks full Anemo (10067/10068) + OpenStateChangeNotify at Statue [3, 7]
        assert_eq!(V72Session::traveler_depot_and_skills(true, false), (704, &[100553][..]));
        let mut unlock_req = Vec::new();
        wire::push_varint_field(&mut unlock_req, 2, 3);
        wire::push_varint_field(&mut unlock_req, 8, 7);
        let (unlock_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::UNLOCK_TRANS_POINT_REQ,
            7,
            1000,
            unlock_req,
        ));
        assert!(unlock_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::AVATAR_SKILL_DEPOT_CHANGE_NOTIFY));
        assert!(unlock_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::OPEN_STATE_CHANGE_NOTIFY));

        // 2. Fauna kill (Boar 28020101) -> spawns physical Raw Meat (100061) drop -> gather via GADGET_INTERACT_REQ
        let boar_eid = 0x0200_3001u32;
        session.spawn_monster_entity(
            boar_eid,
            28020101,
            133003429,
            1,
            1,
            (2700.0, 195.0, -1660.0),
            1100,
        );
        if let Some(m) = session.monster_states.get_mut(&boar_eid) {
            m.cur_hp = 5.0;
        }
        let kill_out = session.handle_monster_hit(boar_eid, STARTER_AVATAR_ENTITY_ID, 0.0, 1200);
        assert!(kill_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY));
        let drop_eid = 0x0402_0000 | (boar_eid & 0xFFFF);
        let gather_out = session
            .handle_world_gather_interact(drop_eid, 1300)
            .expect("gather drop");
        assert!(gather_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::GADGET_STATE_NOTIFY));
        assert!(gather_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::GADGET_INTERACT_RSP));

        // 3. Anemoculus offering increases max stamina
        let new_stam = teyvat_core::apply_anemoculus_offering(10_000, 3);
        assert_eq!(new_stam, 12_400);

        let items = store.lock().unwrap().list_inventory_items(profile.id).unwrap();
        assert!(items.iter().any(|i| i.item_id == 100061 && i.count >= 1));
    }

    #[test]
    fn equipment_2pc_4pc_party_of_4_and_full_wish_system_with_selector() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let excel_dir = PathBuf::from(&home).join(".local/share/teyvat-chronicle/v7.2/resources/ExcelBinOutput");
        if !excel_dir.join("WeaponExcelConfigData.json").exists() {
            return;
        }
        let eq_db = teyvat_core::EquipmentDatabase::load_from_excel_dir(&excel_dir).unwrap();
        let amber_spec = teyvat_core::prologue_companion_spec(10000021).unwrap();
        let props_base = teyvat_core::compute_avatar_fight_props(&amber_spec, 20, Some(11101), 1, &[], &eq_db);
        let glad_2pc: Vec<u32> = eq_db
            .reliquaries
            .values()
            .filter(|r| r.set_id == 15001)
            .take(2)
            .map(|r| r.id)
            .collect();
        let props_2pc = teyvat_core::compute_avatar_fight_props(&amber_spec, 20, Some(11101), 20, &glad_2pc, &eq_db);
        assert!(props_2pc.atk > props_base.atk);

        let db_path = std::env::temp_dir().join("teyvat_test_phase3_wish.db");
        let _ = std::fs::remove_file(&db_path);
        let store = Arc::new(Mutex::new(CampaignStore::open(&db_path).unwrap()));
        let profile = store.lock().unwrap().create_campaign("WishTester").unwrap();
        let mut session = V72Session::with_store(profile.clone(), store.clone());
        session.save_path = None;

        // 1. Party of 4 switching via CHANGE_AVATAR_REQ (4204)
        let mut change_req = Vec::new();
        wire::push_varint_field(&mut change_req, 15, STARTER_AVATAR_GUID);
        let (chg_out, _) = session.handle_frame(&PacketFrame::with_seq(
            cmd_v7_2::CHANGE_AVATAR_REQ,
            7,
            1000,
            change_req,
        ));
        assert!(chg_out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::CHANGE_AVATAR_RSP));

        // 2. Beginners' Wish (Noelle guaranteed in first 10-pull, closes after 20 pulls)
        let mut gacha_state = teyvat_core::FullGachaState::with_seed(123456);
        let beginners = teyvat_core::GachaPoolConfig {
            banner_id: 400,
            kind: teyvat_core::BannerKind::BeginnersNoelle,
            featured_5_stars: vec![],
            featured_4_stars: vec![10000034],
            standard_5_stars: teyvat_core::STANDARD_5_STAR_SELECTOR_POOL.to_vec(),
            standard_4_stars: vec![10000034, 10000032],
            fate_point_target: None,
        };
        let p1 = teyvat_core::execute_banner_ten_pull(
            &store.lock().unwrap(),
            profile.id,
            &beginners,
            &mut gacha_state,
        )
        .unwrap();
        assert_eq!(p1.len(), 10);
        assert!(p1.iter().any(|r| r.item_id == 10000034)); // Noelle guaranteed!
        let p2 = teyvat_core::execute_banner_ten_pull(
            &store.lock().unwrap(),
            profile.id,
            &beginners,
            &mut gacha_state,
        )
        .unwrap();
        assert_eq!(p2.len(), 10);
        assert!(teyvat_core::execute_banner_ten_pull(
            &store.lock().unwrap(),
            profile.id,
            &beginners,
            &mut gacha_state,
        )
        .unwrap()
        .is_empty());

        // 3. Wanderlust Standard + Event/Weapon with Starglitter/Stardust & Fate Points
        let weapon_banner = teyvat_core::GachaPoolConfig {
            banner_id: 302,
            kind: teyvat_core::BannerKind::WeaponEvent,
            featured_5_stars: vec![11501],
            featured_4_stars: vec![11401, 11402],
            standard_5_stars: vec![11502, 12501],
            standard_4_stars: vec![11401, 11402],
            fate_point_target: Some(11501),
        };
        gacha_state.pity.pity_5 = 79;
        let wp = teyvat_core::execute_banner_ten_pull(
            &store.lock().unwrap(),
            profile.id,
            &weapon_banner,
            &mut gacha_state,
        )
        .unwrap();
        assert!(wp.iter().any(|r| r.rarity == 5));
        assert!(gacha_state.starglitter > 0 && gacha_state.stardust > 0);

        // 4. Free Standard 5-Star Selector (one-time at AR >= 5) -> Diluc (10000016)
        assert!(!teyvat_core::claim_standard_5_star_selector(
            &store.lock().unwrap(),
            profile.id,
            &mut gacha_state,
            10000016,
            3,
        )
        .unwrap());
        assert!(teyvat_core::claim_standard_5_star_selector(
            &store.lock().unwrap(),
            profile.id,
            &mut gacha_state,
            10000016,
            5,
        )
        .unwrap());
        // One-time claim prevents second redeem
        assert!(!teyvat_core::claim_standard_5_star_selector(
            &store.lock().unwrap(),
            profile.id,
            &mut gacha_state,
            10000003,
            5,
        )
        .unwrap());
        let avatars = store.lock().unwrap().list_avatars(profile.id).unwrap();
        assert!(avatars.iter().any(|a| a.avatar_id == 10000016));
    }

    #[test]
    fn server_buff_change_notify_and_reaction_visual_sync() {
        let mut session = V72Session::new(CampaignProfile {
            id: 1,
            uid: 100_000_099,
            player_name: "VisualSync".to_string(),
            phase: TimelinePhase::launch_1_0(),
            rules: GameRules::default(),
        });
        session.unlocked_resonances.push("Anemo".to_string());
        session.last_skill_id = Some(10067);

        let mob_eid = 0x0200_1888u32;
        session.spawn_monster_entity(
            mob_eid,
            20011001,
            133003429,
            1,
            5,
            (2700.0, 195.0, -1660.0),
            1000,
        );
        if let Some(m) = session.monster_states.get_mut(&mob_eid) {
            m.cur_hp = 400.0;
            m.auras.primary = Some(teyvat_core::ElementalAura::new(
                teyvat_core::Element::Hydro,
                0.5,
            ));
        }
        let out = session.handle_monster_hit(mob_eid, STARTER_AVATAR_ENTITY_ID, 0.0, 1100);
        assert!(out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_UPDATE_NOTIFY));
        assert!(
            out.iter()
                .filter(|p| p.cmd_id == cmd_v7_2::ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY)
                .count()
                >= 2
        );
        assert!(out
            .iter()
            .any(|p| p.cmd_id == cmd_v7_2::SERVER_BUFF_CHANGE_NOTIFY));
    }
}
