use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crypto::{ability_hash, exchange_token_seed_rsa, resolve_or_init_keys_dir};
use crate::packet::{cmd_v4_0, PacketFrame};
use teyvat_core::{
    active_banners_for_phase, execute_gacha_pull, open_chest, run_weekly_reset, skip_active_quest,
    AvatarRecord, CampaignProfile, CampaignStore, CoopSession, GachaPityState, InventoryItemRecord,
    SceneGroupSpawns, TimelinePhase,
};

const STARTER_AVATAR_ENTITY_ID: u32 = 0x0100_0001;
const STARTER_WEAPON_ENTITY_ID: u32 = 0x0600_0001;
const TEAM_ENTITY_ID: u32 = 0x0900_0001;
const MP_LEVEL_ENTITY_ID: u32 = 0x0B00_0001;
const STARTER_AVATAR_GUID: u64 = 0x0100_0000_0000_0001;
const STARTER_WEAPON_GUID: u64 = 0x0200_0000_0000_0001;
const STARTER_WEAPON_ITEM_ID: u32 = 11101;
const STARTER_WEAPON_GADGET_ID: u32 = 50011101;
const CONSOLE_COMPANION_UID: u32 = 99;

const DEFAULT_AVATAR_ABILITIES: &[&str] = &[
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
];

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1_700_000_000_000)
}

/// Clean-room Protobuf wire writer & reader supporting verified 4.0.0 messages.
pub mod wire {
    use super::*;

    /// Encode an unsigned 64-bit integer as base-128 varint.
    pub fn push_varint(out: &mut Vec<u8>, mut val: u64) {
        loop {
            let mut byte = (val & 0x7F) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    /// Encode a varint field (`wire_type = 0`).
    pub fn push_varint_field(out: &mut Vec<u8>, field_number: u32, val: u64) {
        let tag = u64::from(field_number) << 3;
        push_varint(out, tag);
        push_varint(out, val);
    }

    /// Encode a UTF-8 string / bytes / embedded message field (`wire_type = 2`).
    pub fn push_bytes_field(out: &mut Vec<u8>, field_number: u32, data: &[u8]) {
        let tag = (u64::from(field_number) << 3) | 2;
        push_varint(out, tag);
        push_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    /// Encode an IEEE-754 `f32` field (`wire_type = 5`).
    pub fn push_f32_field(out: &mut Vec<u8>, field_number: u32, val: f32) {
        let tag = (u64::from(field_number) << 3) | 5;
        push_varint(out, tag);
        out.extend_from_slice(&val.to_le_bytes());
    }

    /// Encode a 32-bit fixed integer field (`wire_type = 5`).
    pub fn push_fixed32_field(out: &mut Vec<u8>, field_number: u32, val: u32) {
        let tag = (u64::from(field_number) << 3) | 5;
        push_varint(out, tag);
        out.extend_from_slice(&val.to_le_bytes());
    }

    /// Encode a `map<uint32, uint32>` entry on `field_number`.
    pub fn push_map_u32_u32(out: &mut Vec<u8>, field_number: u32, key: u32, val: u32) {
        let mut entry = Vec::with_capacity(16);
        push_varint_field(&mut entry, 1, u64::from(key));
        push_varint_field(&mut entry, 2, u64::from(val));
        push_bytes_field(out, field_number, &entry);
    }

    /// Encode a `map<uint32, float>` entry on `field_number`.
    pub fn push_map_u32_f32(out: &mut Vec<u8>, field_number: u32, key: u32, val: f32) {
        let mut entry = Vec::with_capacity(16);
        push_varint_field(&mut entry, 1, u64::from(key));
        push_f32_field(&mut entry, 2, val);
        push_bytes_field(out, field_number, &entry);
    }

    /// Encode a `map<uint32, PropValue>` entry (`PropValue { type=1, ival=2, val=4 }`).
    pub fn push_prop_map_entry(out: &mut Vec<u8>, field_number: u32, prop_type: u32, ival: i64) {
        let mut pv = Vec::with_capacity(24);
        push_varint_field(&mut pv, 1, u64::from(prop_type));
        push_varint_field(&mut pv, 2, ival as u64);
        push_varint_field(&mut pv, 4, ival as u64);

        let mut entry = Vec::with_capacity(32);
        push_varint_field(&mut entry, 1, u64::from(prop_type));
        push_bytes_field(&mut entry, 2, &pv);
        push_bytes_field(out, field_number, &entry);
    }

    /// Encode a `FightPropPair { prop_type=1, prop_value=2 }`.
    pub fn encode_fight_prop_pair(prop_type: u32, val: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        push_varint_field(&mut out, 1, u64::from(prop_type));
        push_f32_field(&mut out, 2, val);
        out
    }

    /// Encode `AbilityControlBlock` from a list of ability name strings.
    pub fn encode_ability_control_block(names: &[&str]) -> Vec<u8> {
        let default_override = ability_hash("Default");
        let mut out = Vec::new();
        for (idx, name) in names.iter().enumerate() {
            let mut embryo = Vec::with_capacity(18);
            push_varint_field(&mut embryo, 1, (idx + 1) as u64);
            push_fixed32_field(&mut embryo, 2, ability_hash(name));
            push_fixed32_field(&mut embryo, 3, default_override);
            push_bytes_field(&mut out, 1, &embryo);
        }
        out
    }

    /// Encode a 3D `Vector { x=1, y=2, z=3 }`.
    pub fn encode_vector(x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut v = Vec::with_capacity(15);
        push_f32_field(&mut v, 1, x);
        push_f32_field(&mut v, 2, y);
        push_f32_field(&mut v, 3, z);
        v
    }

    /// Encode `ItemParam { item_id=1, count=2 }`.
    pub fn encode_item_param(item_id: u32, count: u32) -> Vec<u8> {
        let mut out = Vec::new();
        push_varint_field(&mut out, 1, u64::from(item_id));
        push_varint_field(&mut out, 2, u64::from(count));
        out
    }

    /// Encode a store `Item` for a weapon (`Item { item_id=1, guid=2, equip=6 { weapon=2 } }`).
    pub fn encode_weapon_store_item(item_id: u32, guid: u64, level: u32, refinement: u32) -> Vec<u8> {
        let mut weapon = Vec::new();
        push_varint_field(&mut weapon, 1, u64::from(level.max(1)));
        push_varint_field(&mut weapon, 3, 0); // promote_level
        if refinement > 0 {
            push_map_u32_u32(&mut weapon, 4, 100_000 + item_id, refinement.saturating_sub(1));
        }

        let mut equip = Vec::new();
        push_bytes_field(&mut equip, 2, &weapon);
        push_varint_field(&mut equip, 3, 1); // is_locked = true

        let mut item = Vec::new();
        push_varint_field(&mut item, 1, u64::from(item_id));
        push_varint_field(&mut item, 2, guid);
        push_bytes_field(&mut item, 6, &equip);
        item
    }

    /// Encode a store `Item` for a stackable material (`Item { item_id=1, guid=2, material=5 { count=1 } }`).
    pub fn encode_material_store_item(item_id: u32, guid: u64, count: u32) -> Vec<u8> {
        let mut mat = Vec::new();
        push_varint_field(&mut mat, 1, u64::from(count.max(1)));

        let mut item = Vec::new();
        push_varint_field(&mut item, 1, u64::from(item_id));
        push_varint_field(&mut item, 2, guid);
        push_bytes_field(&mut item, 5, &mat);
        item
    }

    /// Encode `AvatarInfo` with required 4.0.0 `prop_map`, `fight_prop_map`, `skill_depot_id`, and `equip_guid_list`.
    pub fn encode_avatar_info(avatar: &AvatarRecord, guid: u64, weapon_guid: u64) -> Vec<u8> {
        let hp = (avatar.hp.max(1000)) as f32;
        let depot = match avatar.avatar_id {
            10000005 => 504,
            10000007 => 704,
            id => (id % 1000) * 100 + 1,
        };

        let mut out = Vec::new();
        push_varint_field(&mut out, 1, u64::from(avatar.avatar_id));
        push_varint_field(&mut out, 2, guid);
        // prop_map = 3 (PROP_EXP=1001, PROP_BREAK_LEVEL=1002, PROP_LEVEL=4001)
        push_prop_map_entry(&mut out, 3, 1001, i64::from(avatar.exp));
        push_prop_map_entry(&mut out, 3, 1002, i64::from(avatar.ascension));
        push_prop_map_entry(&mut out, 3, 4001, i64::from(avatar.level.max(1)));
        push_varint_field(&mut out, 4, 1); // life_state = LIFE_ALIVE
        push_varint_field(&mut out, 5, weapon_guid); // equip_guid_list
        // fight_prop_map = 7
        push_map_u32_f32(&mut out, 7, 1, hp); // BASE_HP
        push_map_u32_f32(&mut out, 7, 4, 60.0); // BASE_ATTACK
        push_map_u32_f32(&mut out, 7, 7, 60.0); // BASE_DEFENSE
        push_map_u32_f32(&mut out, 7, 20, 0.05); // CRITICAL
        push_map_u32_f32(&mut out, 7, 22, 0.50); // CRITICAL_HURT
        push_map_u32_f32(&mut out, 7, 23, 1.0); // CHARGE_EFFICIENCY
        push_map_u32_f32(&mut out, 7, 1010, hp); // CUR_HP
        push_map_u32_f32(&mut out, 7, 2000, hp); // MAX_HP
        push_map_u32_f32(&mut out, 7, 2001, 60.0); // CUR_ATTACK
        push_map_u32_f32(&mut out, 7, 2002, 60.0); // CUR_DEFENSE
        push_varint_field(&mut out, 11, u64::from(depot)); // skill_depot_id

        let mut fetter = Vec::new();
        push_varint_field(&mut fetter, 1, 1); // exp_level = 1
        push_bytes_field(&mut out, 12, &fetter);

        push_varint_field(&mut out, 19, 1); // avatar_type = FORMAL
        push_varint_field(&mut out, 21, 140001); // wearing_flycloak_id
        push_varint_field(&mut out, 23, 1_700_000_000); // born_time
        out
    }

    /// Encode `GachaInfo` for a chronological banner.
    pub fn encode_gacha_info(banner: &teyvat_core::ChronologicalBanner) -> Vec<u8> {
        let mut out = Vec::new();
        push_varint_field(&mut out, 1, 301); // gachaType = character event wish
        push_varint_field(&mut out, 3, 1_601_251_200); // begin_time
        push_varint_field(&mut out, 5, u64::from(banner.banner_id)); // schedule_id
        push_varint_field(&mut out, 6, 223); // tenCostItemId (Intertwined Fate)
        push_varint_field(&mut out, 7, 1_999_999_999); // end_time
        push_varint_field(&mut out, 8, 10); // tenCostItemNum
        push_varint_field(&mut out, 13, 223); // costItemId
        push_varint_field(&mut out, 15, u32::MAX as u64); // leftGachaTimes
        out
    }

    /// Encode `MotionInfo` at position `(x, y, z)`.
    pub fn encode_motion_info(x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut out = Vec::new();
        let pos = encode_vector(x, y, z);
        let rot = encode_vector(0.0, 0.0, 0.0);
        push_bytes_field(&mut out, 1, &pos);
        push_bytes_field(&mut out, 2, &rot);
        out
    }

    /// Encode `SceneWeaponInfo` for an equipped avatar weapon in scene packets.
    pub fn encode_scene_weapon_info(weapon_entity_id: u32, weapon_guid: u64) -> Vec<u8> {
        let mut w = Vec::new();
        push_varint_field(&mut w, 1, u64::from(weapon_entity_id));
        push_varint_field(&mut w, 2, u64::from(STARTER_WEAPON_GADGET_ID));
        push_varint_field(&mut w, 3, u64::from(STARTER_WEAPON_ITEM_ID));
        push_varint_field(&mut w, 4, weapon_guid);
        push_varint_field(&mut w, 5, 1); // level
        push_bytes_field(&mut w, 7, &[]); // empty AbilitySyncStateInfo
        w
    }

    /// Encode `SceneAvatarInfo` including `SceneWeaponInfo` and `skill_depot_id`.
    pub fn encode_scene_avatar_info(
        uid: u64,
        avatar_id: u32,
        guid: u64,
        weapon_entity_id: u32,
        weapon_guid: u64,
    ) -> Vec<u8> {
        let depot = match avatar_id {
            10000005 => 504,
            10000007 => 704,
            id => (id % 1000) * 100 + 1,
        };
        let weapon = encode_scene_weapon_info(weapon_entity_id, weapon_guid);
        let mut avatar = Vec::new();
        push_varint_field(&mut avatar, 1, uid);
        push_varint_field(&mut avatar, 2, u64::from(avatar_id));
        push_varint_field(&mut avatar, 3, guid);
        push_varint_field(&mut avatar, 4, 1); // peer_id = 1
        push_varint_field(&mut avatar, 5, u64::from(STARTER_WEAPON_ITEM_ID)); // equip_id_list
        push_varint_field(&mut avatar, 6, u64::from(depot)); // skill_depot_id
        push_bytes_field(&mut avatar, 8, &weapon);
        push_varint_field(&mut avatar, 17, 140001); // wearing_flycloak_id
        push_varint_field(&mut avatar, 18, 1_700_000_000); // born_time
        avatar
    }

    /// Encode `SceneEntityInfo` for an active player avatar.
    pub fn encode_scene_avatar_entity(
        entity_id: u32,
        uid: u64,
        avatar_id: u32,
        guid: u64,
        x: f32,
        y: f32,
        z: f32,
    ) -> Vec<u8> {
        let avatar = encode_scene_avatar_info(
            uid,
            avatar_id,
            guid,
            STARTER_WEAPON_ENTITY_ID,
            STARTER_WEAPON_GUID,
        );
        let motion = encode_motion_info(x, y, z);
        let mut entity = Vec::new();
        push_varint_field(&mut entity, 1, 1); // PROT_ENTITY_AVATAR = 1
        push_varint_field(&mut entity, 2, u64::from(entity_id));
        push_bytes_field(&mut entity, 4, &motion);
        for &(pt, pv) in &[
            (1u32, 1000.0f32),
            (1010, 1000.0),
            (2000, 1000.0),
            (2001, 60.0),
            (2002, 60.0),
        ] {
            let fp = encode_fight_prop_pair(pt, pv);
            push_bytes_field(&mut entity, 6, &fp);
        }
        push_varint_field(&mut entity, 7, 1); // LIFE_ALIVE
        push_bytes_field(&mut entity, 10, &avatar);
        entity
    }

    /// Encode `SceneEntityInfo` for a monster spawn (`entity_type = 2`).
    pub fn encode_scene_monster_entity(
        entity_id: u32,
        group_id: u32,
        monster: &teyvat_core::GroupMonsterSpawn,
    ) -> Vec<u8> {
        let mut minfo = Vec::new();
        push_varint_field(&mut minfo, 1, u64::from(monster.monster_id));
        push_varint_field(&mut minfo, 2, u64::from(group_id));
        push_varint_field(&mut minfo, 3, u64::from(monster.config_id));
        push_varint_field(&mut minfo, 5, 1); // authority_peer_id
        if monster.level >= 70 {
            push_varint_field(&mut minfo, 7, 1); // is_elite
        }

        let hp = f32::from(monster.level.max(1)) * 120.0;
        let motion = encode_motion_info(monster.x, monster.y, monster.z);
        let mut entity = Vec::new();
        push_varint_field(&mut entity, 1, 2); // PROT_ENTITY_MONSTER = 2
        push_varint_field(&mut entity, 2, u64::from(entity_id));
        push_bytes_field(&mut entity, 4, &motion);
        for &(pt, pv) in &[(1u32, hp), (1010, hp), (2000, hp)] {
            let fp = encode_fight_prop_pair(pt, pv);
            push_bytes_field(&mut entity, 6, &fp);
        }
        push_varint_field(&mut entity, 7, 1); // LIFE_ALIVE
        push_bytes_field(&mut entity, 11, &minfo);
        entity
    }

    /// Encode `SceneEntityInfo` for a gadget/chest spawn (`entity_type = 4`).
    pub fn encode_scene_gadget_entity(
        entity_id: u32,
        group_id: u32,
        gadget: &teyvat_core::GroupGadgetSpawn,
    ) -> Vec<u8> {
        let mut ginfo = Vec::new();
        push_varint_field(&mut ginfo, 1, u64::from(gadget.gadget_id));
        push_varint_field(&mut ginfo, 2, u64::from(group_id));
        push_varint_field(&mut ginfo, 3, u64::from(gadget.config_id));
        push_varint_field(&mut ginfo, 10, 1); // is_enable_interact

        let motion = encode_motion_info(gadget.x, gadget.y, gadget.z);
        let mut entity = Vec::new();
        push_varint_field(&mut entity, 1, 4); // PROT_ENTITY_GADGET = 4
        push_varint_field(&mut entity, 2, u64::from(entity_id));
        push_bytes_field(&mut entity, 4, &motion);
        push_varint_field(&mut entity, 7, 1); // LIFE_ALIVE
        push_bytes_field(&mut entity, 13, &ginfo);
        entity
    }

    /// Decode a base-128 varint from a byte slice, returning `(value, bytes_consumed)`.
    pub fn read_varint(bytes: &[u8]) -> Option<(u64, usize)> {
        let mut val = 0u64;
        for (i, &b) in bytes.iter().enumerate() {
            if i >= 10 {
                return None;
            }
            val |= u64::from(b & 0x7F) << (7 * i);
            if (b & 0x80) == 0 {
                return Some((val, i + 1));
            }
        }
        None
    }

    /// Extract all varint (`wire_type = 0`) fields from a Protobuf message as `(field_number, value)`.
    pub fn read_varint_fields(mut bytes: &[u8]) -> Vec<(u32, u64)> {
        let mut out = Vec::new();
        while let Some((tag, consumed)) = read_varint(bytes) {
            bytes = &bytes[consumed..];
            let field_number = (tag >> 3) as u32;
            let wire_type = (tag & 0x7) as u8;
            match wire_type {
                0 => {
                    let Some((val, n)) = read_varint(bytes) else {
                        break;
                    };
                    out.push((field_number, val));
                    bytes = &bytes[n..];
                }
                1 => {
                    if bytes.len() < 8 {
                        break;
                    }
                    bytes = &bytes[8..];
                }
                2 => {
                    let Some((len, n)) = read_varint(bytes) else {
                        break;
                    };
                    let len = len as usize;
                    if bytes.len() < n + len {
                        break;
                    }
                    bytes = &bytes[n + len..];
                }
                5 => {
                    if bytes.len() < 4 {
                        break;
                    }
                    bytes = &bytes[4..];
                }
                _ => break,
            }
        }
        out
    }

    /// Extract all length-delimited (`wire_type = 2`) fields from a Protobuf message as `(field_number, bytes)`.
    pub fn read_bytes_fields(mut bytes: &[u8]) -> Vec<(u32, Vec<u8>)> {
        let mut out = Vec::new();
        while let Some((tag, consumed)) = read_varint(bytes) {
            bytes = &bytes[consumed..];
            let field_number = (tag >> 3) as u32;
            let wire_type = (tag & 0x7) as u8;
            match wire_type {
                0 => {
                    let Some((_, n)) = read_varint(bytes) else {
                        break;
                    };
                    bytes = &bytes[n..];
                }
                1 => {
                    if bytes.len() < 8 {
                        break;
                    }
                    bytes = &bytes[8..];
                }
                2 => {
                    let Some((len, n)) = read_varint(bytes) else {
                        break;
                    };
                    let len = len as usize;
                    if bytes.len() < n + len {
                        break;
                    }
                    out.push((field_number, bytes[n..n + len].to_vec()));
                    bytes = &bytes[n + len..];
                }
                5 => {
                    if bytes.len() < 4 {
                        break;
                    }
                    bytes = &bytes[4..];
                }
                _ => break,
            }
        }
        out
    }

    /// Reads all 32-bit fixed (`wire_type == 5`) fields as `(field_number, f32)` pairs.
    pub fn read_f32_fields(mut bytes: &[u8]) -> Vec<(u32, f32)> {
        let mut out = Vec::new();
        while let Some((tag, consumed)) = read_varint(bytes) {
            bytes = &bytes[consumed..];
            let field_num = (tag >> 3) as u32;
            let wire_type = (tag & 0x07) as u8;
            match wire_type {
                0 => {
                    let Some((_, n)) = read_varint(bytes) else {
                        break;
                    };
                    bytes = &bytes[n..];
                }
                1 => {
                    if bytes.len() < 8 {
                        break;
                    }
                    bytes = &bytes[8..];
                }
                2 => {
                    let Some((len, n)) = read_varint(bytes) else {
                        break;
                    };
                    let len = len as usize;
                    if bytes.len() < n + len {
                        break;
                    }
                    bytes = &bytes[n + len..];
                }
                5 => {
                    if bytes.len() < 4 {
                        break;
                    }
                    let val = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    out.push((field_num, val));
                    bytes = &bytes[4..];
                }
                _ => break,
            }
        }
        out
    }
}

/// Per-connection session state for the 4.0.0 protocol handler backed by SQLite WAL.
pub struct SessionV40 {
    pub profile: CampaignProfile,
    pub store: Option<Arc<Mutex<CampaignStore>>>,
    pub keys_dir: Option<PathBuf>,
    pub pity: GachaPityState,
    pub coop: CoopSession,
    pub group_spawns: Vec<SceneGroupSpawns>,
    pub scene_id: u32,
    pub enter_scene_token: u32,
    pub secret_key_seed: u64,
    pub logged_in: bool,
    pub is_paused: bool,
    chat_seq: u32,
}

impl SessionV40 {
    /// Create an in-memory 4.0 session (useful for isolated unit tests).
    pub fn new(profile: CampaignProfile) -> Self {
        let secret_key_seed = profile.uid ^ 0x4348_524F_4E49_434C;
        let host_uid = profile.uid;
        Self {
            pity: GachaPityState::with_seed(host_uid),
            coop: CoopSession::new(host_uid),
            profile,
            store: None,
            keys_dir: resolve_or_init_keys_dir(),
            group_spawns: Vec::new(),
            scene_id: 3,
            enter_scene_token: 1001,
            secret_key_seed,
            logged_in: false,
            is_paused: false,
            chat_seq: 1,
        }
    }

    /// Create a 4.0 session backed by a persistent `CampaignStore`.
    pub fn with_store(profile: CampaignProfile, store: Arc<Mutex<CampaignStore>>) -> Self {
        let mut s = Self::new(profile);
        s.store = Some(store);
        s
    }

    fn build_appear_packet(&self) -> PacketFrame {
        let entity = wire::encode_scene_avatar_entity(
            STARTER_AVATAR_ENTITY_ID,
            self.profile.uid,
            10000005,
            STARTER_AVATAR_GUID,
            2747.0,
            194.0,
            -1719.0,
        );
        let mut appear = Vec::new();
        wire::push_varint_field(&mut appear, 5, 1); // VISION_BORN
        wire::push_bytes_field(&mut appear, 7, &entity);

        let mut next_monster_id = 0x0200_0001u32;
        let mut next_gadget_id = 0x0400_0001u32;
        for grp in &self.group_spawns {
            for m in &grp.monsters {
                let me = wire::encode_scene_monster_entity(next_monster_id, grp.group_id, m);
                wire::push_bytes_field(&mut appear, 7, &me);
                next_monster_id += 1;
            }
            for g in &grp.gadgets {
                let ge = wire::encode_scene_gadget_entity(next_gadget_id, grp.group_id, g);
                wire::push_bytes_field(&mut appear, 7, &ge);
                next_gadget_id += 1;
            }
        }

        PacketFrame {
            cmd_id: cmd_v4_0::SCENE_ENTITY_APPEAR_NOTIFY,
            header: Vec::new(),
            body: appear,
        }
    }

    fn build_chat_notify(&mut self, from_uid: u32, to_uid: u32, text: &str) -> PacketFrame {
        let now_s = (now_epoch_ms() / 1000) as u32;
        let seq = self.chat_seq;
        self.chat_seq = self.chat_seq.wrapping_add(1);

        let mut chat = Vec::new();
        wire::push_varint_field(&mut chat, 4, u64::from(from_uid));
        wire::push_varint_field(&mut chat, 5, u64::from(seq));
        wire::push_varint_field(&mut chat, 7, 1); // is_read
        wire::push_varint_field(&mut chat, 10, u64::from(to_uid));
        wire::push_varint_field(&mut chat, 13, u64::from(now_s));
        wire::push_bytes_field(&mut chat, 962, text.as_bytes());

        let mut notify = Vec::new();
        wire::push_bytes_field(&mut notify, 5, &chat);
        PacketFrame {
            cmd_id: cmd_v4_0::PRIVATE_CHAT_NOTIFY,
            header: Vec::new(),
            body: notify,
        }
    }

    fn execute_console_command(&mut self, raw_cmd: &str) -> String {
        let cmd = raw_cmd.trim();
        match cmd {
            "/skip" => {
                if let Some(store_arc) = &self.store {
                    if let Ok(store) = store_arc.lock() {
                        return match skip_active_quest(&store, self.profile.id) {
                            Ok(Some(qid)) => format!("Quest/diálogo {qid} concluído."),
                            Ok(None) => "Nenhuma quest pendente no momento.".to_string(),
                            Err(e) => format!("Erro ao pular quest: {e}"),
                        };
                    }
                }
                "Nenhuma quest pendente.".to_string()
            }
            "/era" => {
                let cur_ord = self.profile.phase.ordinal();
                if let Some(next) = TimelinePhase::catalog()
                    .into_iter()
                    .find(|p| p.ordinal() > cur_ord)
                {
                    if let Some(store_arc) = &self.store {
                        if let Ok(store) = store_arc.lock() {
                            let _ = store.set_campaign_phase(self.profile.id, &next);
                        }
                    }
                    let label = next.label.clone();
                    self.profile.phase = next;
                    format!("Campanha avançada para a era {label}.")
                } else {
                    "Campanha já está na era máxima (4.0).".to_string()
                }
            }
            "/reset" | "/resetboss" => {
                if let Some(store_arc) = &self.store {
                    if let Ok(store) = store_arc.lock() {
                        if let Ok(summary) = run_weekly_reset(&store, self.profile.id) {
                            return format!(
                                "Reset concluído: {} objetos reabertos.",
                                summary.objects_reset
                            );
                        }
                    }
                }
                "Reset concluído.".to_string()
            }
            _ => "Comandos Teyvat Chronicle: /skip, /era, /resetboss".to_string(),
        }
    }

    /// Handle an incoming decoded packet frame using verified 4.0.0 wire field numbers.
    pub fn handle_frame(&mut self, req: &PacketFrame) -> Vec<PacketFrame> {
        let client_seq = req.client_sequence_id();
        let now_ms = now_epoch_ms();

        match req.cmd_id {
            cmd_v4_0::PING_REQ => {
                let vfields = wire::read_varint_fields(&req.body);
                let client_time = vfields
                    .iter()
                    .find(|(f, _)| *f == 2)
                    .map(|(_, v)| *v)
                    .unwrap_or(0);
                let seq = vfields
                    .iter()
                    .find(|(f, _)| *f == 10)
                    .map(|(_, v)| *v)
                    .unwrap_or(0);

                let mut body = Vec::with_capacity(16);
                wire::push_varint_field(&mut body, 2, 0); // retcode = 0
                wire::push_varint_field(&mut body, 6, seq);
                wire::push_varint_field(&mut body, 12, client_time);
                vec![PacketFrame::with_seq(
                    cmd_v4_0::PING_RSP,
                    client_seq,
                    now_ms,
                    body,
                )]
            }
            cmd_v4_0::GET_PLAYER_TOKEN_REQ => {
                let vfields = wire::read_varint_fields(&req.body);
                let bfields = wire::read_bytes_fields(&req.body);
                let key_id = vfields
                    .iter()
                    .find(|(f, _)| *f == 407)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(0);
                let client_rand_key = bfields
                    .iter()
                    .find(|(f, _)| *f == 355)
                    .and_then(|(_, b)| std::str::from_utf8(b).ok());

                let mut body = Vec::new();
                wire::push_bytes_field(&mut body, 3, self.profile.uid.to_string().as_bytes());
                wire::push_varint_field(&mut body, 4, 0); // retcode = 0
                wire::push_varint_field(&mut body, 5, 3); // platform_type = PC
                wire::push_varint_field(&mut body, 7, self.profile.uid);
                wire::push_varint_field(&mut body, 8, 1); // is_proficient_player = true
                wire::push_bytes_field(&mut body, 11, b"local-chronicle-token");
                wire::push_varint_field(&mut body, 13, self.secret_key_seed);
                if let Some(dir) = &self.keys_dir {
                    if let Ok(sec_buf) = std::fs::read(dir.join("secretKeyBuffer.bin")) {
                        wire::push_bytes_field(&mut body, 15, &sec_buf);
                    }
                    if key_id > 0 {
                        wire::push_varint_field(&mut body, 1676, u64::from(key_id));
                        if let Some(rand_b64) = client_rand_key {
                            if let Some((srv_rand, sig)) = exchange_token_seed_rsa(
                                rand_b64,
                                key_id,
                                self.secret_key_seed,
                                dir,
                            ) {
                                wire::push_bytes_field(&mut body, 517, srv_rand.as_bytes());
                                wire::push_bytes_field(&mut body, 394, sig.as_bytes());
                            }
                        }
                    }
                }
                wire::push_varint_field(&mut body, 259, 1); // channel_id = 1
                wire::push_bytes_field(&mut body, 678, b"c25-314dd05b0b5f");
                wire::push_varint_field(&mut body, 1241, 3); // reg_platform = PC
                wire::push_bytes_field(&mut body, 1412, b"US");
                wire::push_varint_field(&mut body, 1585, 1); // account_type = 1
                wire::push_bytes_field(&mut body, 1921, b"127.0.0.1");

                vec![PacketFrame::with_seq(
                    cmd_v4_0::GET_PLAYER_TOKEN_RSP,
                    client_seq,
                    now_ms,
                    body,
                )]
            }
            cmd_v4_0::PLAYER_LOGIN_REQ => {
                self.logged_in = true;

                // 1. PlayerDataNotify (2051): nick_name=7, server_time=6, is_first_login_today=12, region_id=15, prop_map=3
                let mut player_data = Vec::new();
                wire::push_varint_field(&mut player_data, 6, now_ms);
                wire::push_bytes_field(&mut player_data, 7, self.profile.player_name.as_bytes());
                wire::push_varint_field(&mut player_data, 12, 1);
                wire::push_varint_field(&mut player_data, 15, 1);
                for &(prop_id, val) in &[
                    (10004u32, 1i64),
                    (10005, 100),
                    (10006, 1),
                    (10010, 24_000),
                    (10011, 24_000),
                    (10013, 10),
                    (10015, 1_600),
                    (10016, 50_000),
                    (10017, 2),
                    (10018, 1),
                    (10019, 1),
                    (10020, 160),
                ] {
                    wire::push_prop_map_entry(&mut player_data, 3, prop_id, val);
                }

                // 2. OpenStateUpdateNotify (9279): core gameplay HUD/menus unlocked (strictly zero Miliastra)
                let mut open_states = Vec::new();
                for state_id in [1u32, 2, 3, 4, 5, 7, 8, 10, 11, 12, 14, 16, 27, 28, 33, 35, 45, 53] {
                    wire::push_map_u32_u32(&mut open_states, 13, state_id, 1);
                }

                // 3. StoreWeightLimitNotify (22706)
                let mut weight_limit = Vec::new();
                wire::push_varint_field(&mut weight_limit, 1, 2000);
                wire::push_varint_field(&mut weight_limit, 2, 30000);
                wire::push_varint_field(&mut weight_limit, 4, 1); // STORE_PACK
                wire::push_varint_field(&mut weight_limit, 10, 2000);
                wire::push_varint_field(&mut weight_limit, 11, 1800);
                wire::push_varint_field(&mut weight_limit, 14, 2000);

                let (avatars, items): (Vec<AvatarRecord>, Vec<InventoryItemRecord>) =
                    if let Some(store_arc) = &self.store {
                        if let Ok(store) = store_arc.lock() {
                            (
                                store.list_avatars(self.profile.id).unwrap_or_default(),
                                store.list_inventory_items(self.profile.id).unwrap_or_default(),
                            )
                        } else {
                            (Vec::new(), Vec::new())
                        }
                    } else {
                        (Vec::new(), Vec::new())
                    };

                // 4. PlayerStoreNotify (4667): starter weapon + saved inventory encoded as `Item`
                let mut store_notify = Vec::new();
                wire::push_varint_field(&mut store_notify, 5, 30000);
                wire::push_varint_field(&mut store_notify, 8, 1); // STORE_PACK
                let starter_weapon = wire::encode_weapon_store_item(
                    STARTER_WEAPON_ITEM_ID,
                    STARTER_WEAPON_GUID,
                    1,
                    1,
                );
                wire::push_bytes_field(&mut store_notify, 6, &starter_weapon);
                for it in &items {
                    let encoded_item = if it.item_type == "WEAPON" {
                        wire::encode_weapon_store_item(
                            it.item_id,
                            it.guid as u64,
                            u32::from(it.level),
                            u32::from(it.refinement),
                        )
                    } else {
                        wire::encode_material_store_item(it.item_id, it.guid as u64, it.count)
                    };
                    wire::push_bytes_field(&mut store_notify, 6, &encoded_item);
                }

                // 5. AvatarDataNotify (29811): AvatarInfo + AvatarTeam map
                let mut avatar_notify = Vec::new();
                wire::push_varint_field(&mut avatar_notify, 2, 1); // cur_avatar_team_id = 1
                wire::push_varint_field(&mut avatar_notify, 14, 140001); // default flycloak
                let mut team_guids = Vec::new();
                if avatars.is_empty() {
                    let default_av = AvatarRecord {
                        avatar_id: 10000005,
                        level: 1,
                        exp: 0,
                        ascension: 0,
                        constellation: 0,
                        hp: 1000,
                        energy: 0,
                        skill_levels_json: "{}".to_string(),
                    };
                    let av_bytes =
                        wire::encode_avatar_info(&default_av, STARTER_AVATAR_GUID, STARTER_WEAPON_GUID);
                    wire::push_bytes_field(&mut avatar_notify, 3, &av_bytes);
                    team_guids.push(STARTER_AVATAR_GUID);
                } else {
                    for (idx, av) in avatars.iter().enumerate() {
                        let guid = if idx == 0 {
                            STARTER_AVATAR_GUID
                        } else {
                            STARTER_AVATAR_GUID + (idx as u64)
                        };
                        let av_bytes = wire::encode_avatar_info(av, guid, STARTER_WEAPON_GUID);
                        wire::push_bytes_field(&mut avatar_notify, 3, &av_bytes);
                        if team_guids.len() < 4 {
                            team_guids.push(guid);
                        }
                    }
                }
                let choose_guid = team_guids.first().copied().unwrap_or(STARTER_AVATAR_GUID);
                let mut team_proto = Vec::new();
                wire::push_bytes_field(&mut team_proto, 1, b"Chronicle");
                for g in &team_guids {
                    wire::push_varint_field(&mut team_proto, 4, *g);
                }
                let mut team_map_entry = Vec::new();
                wire::push_varint_field(&mut team_map_entry, 1, 1); // team 1
                wire::push_bytes_field(&mut team_map_entry, 2, &team_proto);
                wire::push_bytes_field(&mut avatar_notify, 13, &team_map_entry);
                wire::push_varint_field(&mut avatar_notify, 15, choose_guid);

                // 6. PlayerEnterSceneNotify (2783)
                let mut enter_scene = Vec::new();
                wire::push_varint_field(&mut enter_scene, 1, self.profile.uid);
                wire::push_varint_field(&mut enter_scene, 4, 1); // world_level
                wire::push_varint_field(&mut enter_scene, 5, now_ms); // scene_begin_time
                wire::push_varint_field(&mut enter_scene, 6, 1); // ENTER_TYPE_SELF
                wire::push_varint_field(&mut enter_scene, 7, u64::from(self.enter_scene_token));
                wire::push_varint_field(&mut enter_scene, 10, u64::from(self.scene_id));
                let start_pos = wire::encode_vector(2747.0, 194.0, -1719.0);
                wire::push_bytes_field(&mut enter_scene, 14, &start_pos);
                wire::push_varint_field(&mut enter_scene, 164, 1); // is_first_login_enter_scene
                wire::push_varint_field(&mut enter_scene, 670, 1); // EnterReason::Login
                let tx_id = format!("3-{}-{}-18402", self.profile.uid, now_ms / 1000);
                wire::push_bytes_field(&mut enter_scene, 1319, tx_id.as_bytes());
                wire::push_varint_field(&mut enter_scene, 1327, 1); // world_type = 1

                // 7. PlayerLoginRsp (29665) sent last to finalize login transition
                let mut login_rsp = Vec::new();
                wire::push_bytes_field(&mut login_rsp, 4, b"hk4e_global");
                wire::push_varint_field(&mut login_rsp, 5, 1_844_674); // ability_hash_code
                wire::push_varint_field(&mut login_rsp, 8, 0); // retcode = 0
                wire::push_varint_field(&mut login_rsp, 14, 1); // is_use_ability_hash

                vec![
                    PacketFrame::with_seq(cmd_v4_0::PLAYER_DATA_NOTIFY, 2, now_ms, player_data),
                    PacketFrame {
                        cmd_id: cmd_v4_0::OPEN_STATE_UPDATE_NOTIFY,
                        header: Vec::new(),
                        body: open_states,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::STORE_WEIGHT_LIMIT_NOTIFY,
                        header: Vec::new(),
                        body: weight_limit,
                    },
                    PacketFrame::with_seq(cmd_v4_0::PLAYER_STORE_NOTIFY, 2, now_ms, store_notify),
                    PacketFrame {
                        cmd_id: cmd_v4_0::AVATAR_DATA_NOTIFY,
                        header: Vec::new(),
                        body: avatar_notify,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::PLAYER_ENTER_SCENE_NOTIFY,
                        header: Vec::new(),
                        body: enter_scene,
                    },
                    PacketFrame::with_seq(
                        cmd_v4_0::PLAYER_LOGIN_RSP,
                        client_seq.max(1),
                        now_ms,
                        login_rsp,
                    ),
                ]
            }
            cmd_v4_0::ENTER_SCENE_READY_REQ => {
                let mut peer_notify = Vec::new();
                wire::push_varint_field(&mut peer_notify, 3, u64::from(self.scene_id));
                wire::push_varint_field(&mut peer_notify, 7, u64::from(self.enter_scene_token));
                wire::push_varint_field(&mut peer_notify, 8, 1); // host_peer_id
                wire::push_varint_field(&mut peer_notify, 14, 1); // peer_id

                let mut ready_rsp = Vec::new();
                wire::push_varint_field(&mut ready_rsp, 2, 0); // retcode = 0
                wire::push_varint_field(&mut ready_rsp, 12, u64::from(self.enter_scene_token));

                vec![
                    PacketFrame {
                        cmd_id: cmd_v4_0::ENTER_SCENE_PEER_NOTIFY,
                        header: Vec::new(),
                        body: peer_notify,
                    },
                    PacketFrame::with_seq(
                        cmd_v4_0::ENTER_SCENE_READY_RSP,
                        client_seq,
                        now_ms,
                        ready_rsp,
                    ),
                ]
            }
            cmd_v4_0::SCENE_INIT_FINISH_REQ => {
                // ServerTimeNotify
                let mut srv_time = Vec::new();
                wire::push_varint_field(&mut srv_time, 1, now_ms);

                // WorldDataNotify (world_level=1, is_mp=2)
                let is_mp = i64::from(self.coop.member_uids.len() > 1);
                let mut world_data = Vec::new();
                wire::push_prop_map_entry(&mut world_data, 12, 1, 1);
                wire::push_prop_map_entry(&mut world_data, 12, 2, is_mp);

                // HostPlayerNotify
                let mut host_notify = Vec::new();
                wire::push_varint_field(&mut host_notify, 7, 1); // host_peer_id
                wire::push_varint_field(&mut host_notify, 8, self.profile.uid);

                // OnlinePlayerInfo + WorldPlayerInfoNotify + ScenePlayerInfoNotify
                let mut online_info = Vec::new();
                wire::push_varint_field(&mut online_info, 1, self.profile.uid);
                wire::push_bytes_field(&mut online_info, 2, self.profile.player_name.as_bytes());
                wire::push_varint_field(&mut online_info, 3, 10);
                wire::push_varint_field(&mut online_info, 4, 10000005);
                wire::push_varint_field(&mut online_info, 5, 2);
                wire::push_varint_field(&mut online_info, 6, self.coop.member_uids.len() as u64);
                wire::push_varint_field(&mut online_info, 7, 1);
                wire::push_varint_field(&mut online_info, 9, 210001);

                let mut world_players = Vec::new();
                wire::push_bytes_field(&mut world_players, 7, &online_info);
                wire::push_varint_field(&mut world_players, 15, self.profile.uid);

                let mut scene_player = Vec::new();
                wire::push_varint_field(&mut scene_player, 1, u64::from(self.scene_id));
                wire::push_varint_field(&mut scene_player, 4, self.profile.uid);
                wire::push_bytes_field(&mut scene_player, 12, &online_info);
                wire::push_bytes_field(&mut scene_player, 13, self.profile.player_name.as_bytes());
                wire::push_varint_field(&mut scene_player, 14, 1); // is_connected
                wire::push_varint_field(&mut scene_player, 15, 1); // peer_id

                let mut scene_players_notify = Vec::new();
                wire::push_bytes_field(&mut scene_players_notify, 9, &scene_player);

                // PlayerEnterSceneInfoNotify
                let team_acb = wire::encode_ability_control_block(&["Ability_Avatar_Dive_Team"]);
                let mut team_enter = Vec::new();
                wire::push_varint_field(&mut team_enter, 5, u64::from(TEAM_ENTITY_ID));
                wire::push_bytes_field(&mut team_enter, 7, &team_acb);
                wire::push_bytes_field(&mut team_enter, 8, &[]);

                let mut mp_level = Vec::new();
                wire::push_varint_field(&mut mp_level, 6, 1); // authority_peer_id
                wire::push_varint_field(&mut mp_level, 7, u64::from(MP_LEVEL_ENTITY_ID));
                wire::push_bytes_field(&mut mp_level, 9, &[]);

                let mut av_enter = Vec::new();
                wire::push_varint_field(&mut av_enter, 1, STARTER_WEAPON_GUID);
                wire::push_varint_field(&mut av_enter, 3, u64::from(STARTER_WEAPON_ENTITY_ID));
                wire::push_varint_field(&mut av_enter, 5, u64::from(STARTER_AVATAR_ENTITY_ID));
                wire::push_bytes_field(&mut av_enter, 8, &[]);
                wire::push_varint_field(&mut av_enter, 9, STARTER_AVATAR_GUID);
                wire::push_bytes_field(&mut av_enter, 15, &[]);

                let mut enter_info_notify = Vec::new();
                wire::push_varint_field(
                    &mut enter_info_notify,
                    6,
                    u64::from(self.enter_scene_token),
                );
                wire::push_bytes_field(&mut enter_info_notify, 8, &mp_level);
                wire::push_bytes_field(&mut enter_info_notify, 9, &team_enter);
                wire::push_bytes_field(&mut enter_info_notify, 10, &av_enter);
                wire::push_varint_field(
                    &mut enter_info_notify,
                    14,
                    u64::from(STARTER_AVATAR_ENTITY_ID),
                );

                // SceneTeamUpdateNotify
                let avatar_acb = wire::encode_ability_control_block(DEFAULT_AVATAR_ABILITIES);
                let scene_entity = wire::encode_scene_avatar_entity(
                    STARTER_AVATAR_ENTITY_ID,
                    self.profile.uid,
                    10000005,
                    STARTER_AVATAR_GUID,
                    2747.0,
                    194.0,
                    -1719.0,
                );
                let mut team_avatar = Vec::new();
                wire::push_bytes_field(&mut team_avatar, 1, &avatar_acb);
                wire::push_varint_field(&mut team_avatar, 2, u64::from(self.scene_id));
                wire::push_varint_field(&mut team_avatar, 3, self.profile.uid);
                wire::push_bytes_field(&mut team_avatar, 4, &scene_entity);
                wire::push_varint_field(&mut team_avatar, 5, STARTER_WEAPON_GUID);
                wire::push_bytes_field(&mut team_avatar, 7, &[]);
                wire::push_varint_field(&mut team_avatar, 8, u64::from(STARTER_WEAPON_ENTITY_ID));
                wire::push_varint_field(&mut team_avatar, 9, u64::from(STARTER_AVATAR_ENTITY_ID));
                wire::push_bytes_field(&mut team_avatar, 11, &[]);
                wire::push_varint_field(&mut team_avatar, 12, STARTER_AVATAR_GUID);
                wire::push_varint_field(&mut team_avatar, 13, 1); // is_on_scene
                wire::push_varint_field(&mut team_avatar, 1765, 1); // is_player_cur_avatar

                let mut scene_team_notify = Vec::new();
                wire::push_varint_field(&mut scene_team_notify, 4, is_mp as u64);
                wire::push_bytes_field(&mut scene_team_notify, 13, &team_avatar);

                // SceneInitFinishRsp (retcode=4, enter_scene_token=13)
                let mut init_rsp = Vec::new();
                wire::push_varint_field(&mut init_rsp, 4, 0);
                wire::push_varint_field(&mut init_rsp, 13, u64::from(self.enter_scene_token));

                vec![
                    PacketFrame {
                        cmd_id: cmd_v4_0::SERVER_TIME_NOTIFY,
                        header: Vec::new(),
                        body: srv_time,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::WORLD_PLAYER_INFO_NOTIFY,
                        header: Vec::new(),
                        body: world_players,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::WORLD_DATA_NOTIFY,
                        header: Vec::new(),
                        body: world_data,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::HOST_PLAYER_NOTIFY,
                        header: Vec::new(),
                        body: host_notify,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::SCENE_PLAYER_INFO_NOTIFY,
                        header: Vec::new(),
                        body: scene_players_notify,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::PLAYER_ENTER_SCENE_INFO_NOTIFY,
                        header: Vec::new(),
                        body: enter_info_notify,
                    },
                    PacketFrame {
                        cmd_id: cmd_v4_0::SCENE_TEAM_UPDATE_NOTIFY,
                        header: Vec::new(),
                        body: scene_team_notify,
                    },
                    PacketFrame::with_seq(
                        cmd_v4_0::SCENE_INIT_FINISH_RSP,
                        client_seq,
                        now_ms,
                        init_rsp,
                    ),
                ]
            }
            cmd_v4_0::COMBAT_INVOCATIONS_NOTIFY | cmd_v4_0::UNION_CMD_NOTIFY => Vec::new(),
            cmd_v4_0::ENTER_SCENE_DONE_REQ => {
                let appear = self.build_appear_packet();
                let mut done_rsp = Vec::new();
                wire::push_varint_field(&mut done_rsp, 12, u64::from(self.enter_scene_token));
                wire::push_varint_field(&mut done_rsp, 15, 0); // retcode = 0
                vec![
                    appear,
                    PacketFrame::with_seq(
                        cmd_v4_0::ENTER_SCENE_DONE_RSP,
                        client_seq,
                        now_ms,
                        done_rsp,
                    ),
                ]
            }
            cmd_v4_0::POST_ENTER_SCENE_REQ => {
                let mut post_rsp = Vec::new();
                wire::push_varint_field(&mut post_rsp, 9, u64::from(self.enter_scene_token));
                wire::push_varint_field(&mut post_rsp, 15, 0); // retcode = 0
                vec![PacketFrame::with_seq(
                    cmd_v4_0::POST_ENTER_SCENE_RSP,
                    client_seq,
                    now_ms,
                    post_rsp,
                )]
            }
            cmd_v4_0::PULL_PRIVATE_CHAT_REQ => {
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 14, 0); // retcode = 0
                let welcome = self.build_chat_notify(
                    CONSOLE_COMPANION_UID,
                    self.profile.uid as u32,
                    &format!(
                        "Teyvat Chronicle [{}] — comandos: /skip, /era, /resetboss",
                        self.profile.phase.label
                    ),
                );
                vec![
                    PacketFrame::with_seq(cmd_v4_0::PULL_PRIVATE_CHAT_RSP, client_seq, now_ms, rsp),
                    welcome,
                ]
            }
            cmd_v4_0::PRIVATE_CHAT_REQ => {
                let bfields = wire::read_bytes_fields(&req.body);
                let text = bfields
                    .iter()
                    .find(|(f, _)| *f == 12)
                    .and_then(|(_, b)| std::str::from_utf8(b).ok())
                    .unwrap_or("")
                    .to_string();

                let mut chat_rsp = Vec::new();
                wire::push_varint_field(&mut chat_rsp, 14, 0); // retcode = 0

                let mut out = vec![PacketFrame::with_seq(
                    cmd_v4_0::PRIVATE_CHAT_RSP,
                    client_seq,
                    now_ms,
                    chat_rsp,
                )];
                if !text.is_empty() {
                    let echo = self.build_chat_notify(
                        self.profile.uid as u32,
                        CONSOLE_COMPANION_UID,
                        &text,
                    );
                    out.push(echo);
                    if text.starts_with('/') {
                        let reply_text = self.execute_console_command(&text);
                        let reply = self.build_chat_notify(
                            CONSOLE_COMPANION_UID,
                            self.profile.uid as u32,
                            &reply_text,
                        );
                        out.push(reply);
                    }
                }
                out
            }
            cmd_v4_0::PLAYER_SET_PAUSE_REQ => {
                let fields = wire::read_varint_fields(&req.body);
                let want_pause = fields
                    .iter()
                    .find(|(f, _)| *f == 11)
                    .map(|(_, v)| *v != 0)
                    .unwrap_or(false);
                if self.coop.member_uids.len() <= 1 {
                    self.is_paused = want_pause;
                } else {
                    self.is_paused = false;
                }
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 3, 0);
                vec![PacketFrame::with_seq(
                    cmd_v4_0::PLAYER_SET_PAUSE_RSP,
                    client_seq,
                    now_ms,
                    rsp,
                )]
            }
            cmd_v4_0::SCENE_TRANS_TO_POINT_REQ => {
                let fields = wire::read_varint_fields(&req.body);
                let scene_id = fields
                    .iter()
                    .find(|(f, _)| *f == 4)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(self.scene_id);
                let point_id = fields
                    .iter()
                    .find(|(f, _)| *f == 12)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(1);

                let allowed = self.profile.phase.is_scene_unlocked(scene_id);
                let mut rsp = Vec::new();
                if allowed {
                    self.scene_id = scene_id;
                    wire::push_varint_field(&mut rsp, 2, 0);
                } else {
                    wire::push_varint_field(&mut rsp, 2, (-1i64) as u64);
                }
                wire::push_varint_field(&mut rsp, 5, u64::from(point_id));
                wire::push_varint_field(&mut rsp, 14, u64::from(scene_id));

                vec![PacketFrame::with_seq(
                    cmd_v4_0::SCENE_TRANS_TO_POINT_RSP,
                    client_seq,
                    now_ms,
                    rsp,
                )]
            }
            cmd_v4_0::GADGET_INTERACT_REQ => {
                let fields = wire::read_varint_fields(&req.body);
                let gadget_id = fields
                    .iter()
                    .find(|(f, _)| *f == 6)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(0);
                let gadget_entity_id = fields
                    .iter()
                    .find(|(f, _)| *f == 11)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(0);
                let op_type = fields
                    .iter()
                    .find(|(f, _)| *f == 13)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(0);

                if let Some(store_arc) = &self.store {
                    if let Ok(store) = store_arc.lock() {
                        let _ = open_chest(
                            &store,
                            self.profile.id,
                            self.scene_id,
                            gadget_id,
                            gadget_entity_id,
                            102,
                            200,
                            "2026-11-28T19:00:00Z",
                        );
                    }
                }

                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 5, u64::from(op_type));
                wire::push_varint_field(&mut rsp, 8, u64::from(gadget_id));
                wire::push_varint_field(&mut rsp, 10, 0);
                wire::push_varint_field(&mut rsp, 12, u64::from(gadget_entity_id));

                vec![PacketFrame::with_seq(
                    cmd_v4_0::GADGET_INTERACT_RSP,
                    client_seq,
                    now_ms,
                    rsp,
                )]
            }
            cmd_v4_0::GET_GACHA_INFO_REQ => {
                let banners = active_banners_for_phase(&self.profile.phase);
                let mut rsp = Vec::new();
                wire::push_varint_field(&mut rsp, 2, 0);
                for b in &banners {
                    let info_bytes = wire::encode_gacha_info(b);
                    wire::push_bytes_field(&mut rsp, 3, &info_bytes);
                }
                vec![PacketFrame::with_seq(
                    cmd_v4_0::GET_GACHA_INFO_RSP,
                    client_seq,
                    now_ms,
                    rsp,
                )]
            }
            cmd_v4_0::DO_GACHA_REQ => {
                let fields = wire::read_varint_fields(&req.body);
                let gacha_type = fields
                    .iter()
                    .find(|(f, _)| *f == 3)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(301);
                let gacha_schedule_id = fields
                    .iter()
                    .find(|(f, _)| *f == 5)
                    .map(|(_, v)| *v as u32)
                    .unwrap_or(1001);
                let gacha_times = fields
                    .iter()
                    .find(|(f, _)| *f == 8)
                    .map(|(_, v)| (*v as u32).clamp(1, 10))
                    .unwrap_or(1);

                let banners = active_banners_for_phase(&self.profile.phase);
                let mut rsp = Vec::new();
                let mut rolled_items = Vec::new();

                let retcode = if let Some(banner) = banners.first() {
                    if let Some(store_arc) = &self.store {
                        if let Ok(store) = store_arc.lock() {
                            for _ in 0..gacha_times {
                                if let Ok(pull) = execute_gacha_pull(
                                    &store,
                                    self.profile.id,
                                    banner,
                                    &mut self.pity,
                                ) {
                                    rolled_items.push(pull.item_id);
                                }
                            }
                        }
                    }
                    0
                } else {
                    (-1i64) as u64
                };

                wire::push_varint_field(&mut rsp, 2, retcode);
                wire::push_varint_field(&mut rsp, 5, u64::from(gacha_times));
                for item_id in rolled_items {
                    let mut gacha_item = Vec::new();
                    let param = wire::encode_item_param(item_id, 1);
                    wire::push_bytes_field(&mut gacha_item, 4, &param);
                    wire::push_bytes_field(&mut rsp, 6, &gacha_item);
                }
                wire::push_varint_field(&mut rsp, 13, u64::from(gacha_schedule_id));
                wire::push_varint_field(&mut rsp, 14, u64::from(gacha_type));

                vec![PacketFrame::with_seq(
                    cmd_v4_0::DO_GACHA_RSP,
                    client_seq,
                    now_ms,
                    rsp,
                )]
            }
            _ => Vec::new(),
        }
    }
}
