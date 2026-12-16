use crate::ProtocolError;

/// Start and end frame magic constants for the wire protocol.
pub const PACKET_HEAD_MAGIC: u16 = 0x4567;
pub const PACKET_TAIL_MAGIC: u16 = 0x89AB;

/// Version 4.0.0 command IDs verified against the 4.0 protocol map.
pub mod cmd_v4_0 {
    pub const WORLD_PLAYER_RTT_NOTIFY: u16 = 421;
    pub const GET_GACHA_INFO_REQ: u16 = 181;
    pub const WORLD_DATA_NOTIFY: u16 = 813;
    pub const PLAYER_SET_PAUSE_RSP: u16 = 1771;
    pub const SCENE_ENTITY_DISAPPEAR_NOTIFY: u16 = 1787;
    pub const PLAYER_DATA_NOTIFY: u16 = 2051;
    pub const WORLD_PLAYER_INFO_NOTIFY: u16 = 2239;
    pub const GET_PLAYER_TOKEN_RSP: u16 = 2407;
    pub const PLAYER_ENTER_SCENE_NOTIFY: u16 = 2783;
    pub const SCENE_FORCE_UNLOCK_NOTIFY: u16 = 3275;
    pub const SCENE_INIT_FINISH_RSP: u16 = 3805;
    pub const PRIVATE_CHAT_RSP: u16 = 4033;
    pub const PLAYER_SET_PAUSE_REQ: u16 = 4448;
    pub const SCENE_TEAM_UPDATE_NOTIFY: u16 = 4509;
    pub const PLAYER_STORE_NOTIFY: u16 = 4667;
    pub const PULL_PRIVATE_CHAT_RSP: u16 = 4681;
    pub const ENTER_SCENE_READY_RSP: u16 = 4744;
    pub const SYNC_SCENE_PLAY_TEAM_ENTITY_NOTIFY: u16 = 4915;
    pub const ENTER_SCENE_READY_REQ: u16 = 5011;
    pub const PING_REQ: u16 = 5285;
    pub const PLAYER_APPLY_ENTER_MP_NOTIFY: u16 = 5296;
    pub const POST_ENTER_SCENE_REQ: u16 = 5606;
    pub const DO_SET_PLAYER_BORN_DATA_NOTIFY: u16 = 5710;
    pub const DO_GACHA_REQ: u16 = 6499;
    pub const SCENE_INIT_FINISH_REQ: u16 = 6923;
    pub const WORLD_PLAYER_LOCATION_NOTIFY: u16 = 7085;
    pub const POST_ENTER_SCENE_RSP: u16 = 7880;
    pub const SET_PLAYER_BORN_DATA_REQ: u16 = 7992;
    pub const PRIVATE_CHAT_REQ: u16 = 8163;
    pub const PING_RSP: u16 = 8231;
    pub const PLAYER_TIME_NOTIFY: u16 = 9057;
    pub const GADGET_INTERACT_REQ: u16 = 9254;
    pub const OPEN_STATE_UPDATE_NOTIFY: u16 = 9279;
    pub const HOST_PLAYER_NOTIFY: u16 = 9459;
    pub const COMBAT_INVOCATIONS_NOTIFY: u16 = 20271;
    pub const ENTER_SCENE_PEER_NOTIFY: u16 = 21053;
    pub const UNION_CMD_NOTIFY: u16 = 21088;
    pub const GET_PLAYER_TOKEN_REQ: u16 = 21228;
    pub const SERVER_TIME_NOTIFY: u16 = 21404;
    pub const PULL_PRIVATE_CHAT_REQ: u16 = 22346;
    pub const STORE_WEIGHT_LIMIT_NOTIFY: u16 = 22706;
    pub const SET_PLAYER_BORN_DATA_RSP: u16 = 22804;
    pub const SCENE_PLAYER_INFO_NOTIFY: u16 = 23510;
    pub const GET_GACHA_INFO_RSP: u16 = 23881;
    pub const SCENE_ENTITY_APPEAR_NOTIFY: u16 = 24016;
    pub const ENTER_SCENE_DONE_RSP: u16 = 24814;
    pub const SYNC_TEAM_ENTITY_NOTIFY: u16 = 25071;
    pub const DO_GACHA_RSP: u16 = 25647;
    pub const PLAYER_LOGIN_REQ: u16 = 25842;
    pub const SCENE_TRANS_TO_POINT_REQ: u16 = 26498;
    pub const PLAYER_ENTER_SCENE_INFO_NOTIFY: u16 = 27063;
    pub const SCENE_TRANS_TO_POINT_RSP: u16 = 28443;
    pub const ENTER_SCENE_DONE_REQ: u16 = 28690;
    pub const PRIVATE_CHAT_NOTIFY: u16 = 29471;
    pub const SCENE_PLAYER_LOCATION_NOTIFY: u16 = 29652;
    pub const PLAYER_LOGIN_RSP: u16 = 29665;
    pub const AVATAR_DATA_NOTIFY: u16 = 29811;
    pub const GADGET_INTERACT_RSP: u16 = 29895;
}

/// Version 7.2.0 command IDs verified against the 7.2.0 `PacketOpcodes` map (Miliastra excluded).
pub mod cmd_v7_2 {
    pub use crate::v7_2_opcodes::*;
    pub const ENTER_SCENE_DONE_RSP: u16 = 298;
    pub const SET_PLAYER_BORN_DATA_RSP: u16 = 414;
    pub const WORLD_PLAYER_LOCATION_NOTIFY: u16 = 486;
    pub const ENTER_SCENE_DONE_REQ: u16 = 1017;
    pub const SCENE_TEAM_UPDATE_NOTIFY: u16 = 1144;
    pub const GET_GACHA_INFO_REQ: u16 = 1481;
    pub const GET_GACHA_INFO_RSP: u16 = 1508;
    pub const SCENE_ENTITY_DISAPPEAR_NOTIFY: u16 = 1530;
    pub const PULL_RECENT_CHAT_REQ: u16 = 1556;
    pub const POST_ENTER_SCENE_REQ: u16 = 1696;
    pub const GADGET_INTERACT_REQ: u16 = 1891;
    pub const PRIVATE_CHAT_REQ: u16 = 2018;
    pub const SCENE_TIME_NOTIFY: u16 = 2094;
    pub const PATHFINDING_ENTER_SCENE_RSP: u16 = 2340;
    pub const PATHFINDING_ENTER_SCENE_REQ: u16 = 2375;
    pub const SCENE_TRANS_TO_POINT_RSP: u16 = 2443;
    pub const PLAYER_GAME_TIME_NOTIFY: u16 = 2518;
    pub const GET_SCENE_POINT_REQ: u16 = 2720;
    pub const SCENE_DATA_NOTIFY: u16 = 3377;
    pub const HOST_PLAYER_NOTIFY: u16 = 3672;
    pub const GET_SCENE_AREA_RSP: u16 = 4256;
    pub const SCENE_ENTITY_APPEAR_NOTIFY: u16 = 4469;
    pub const SCENE_INIT_FINISH_REQ: u16 = 4905;
    pub const DO_SET_PLAYER_BORN_DATA_NOTIFY: u16 = 5008;
    pub const ENTER_SCENE_READY_REQ: u16 = 5046;
    pub const COMBAT_INVOCATIONS_NOTIFY: u16 = 5791;
    pub const OPEN_STATE_UPDATE_NOTIFY: u16 = 5804;
    pub const PLAYER_APPLY_ENTER_MP_NOTIFY: u16 = 5948;
    pub const TO_THE_MOON_ENTER_SCENE_RSP: u16 = 6179;
    pub const TO_THE_MOON_ENTER_SCENE_REQ: u16 = 6191;
    pub const DO_GACHA_RSP: u16 = 6373;
    pub const PLAYER_DATA_NOTIFY: u16 = 7193;
    pub const WORLD_DATA_NOTIFY: u16 = 7828;
    pub const QUEST_LIST_NOTIFY: u16 = 7876;
    pub const DO_GACHA_REQ: u16 = 8150;
    pub const SERVER_TIME_NOTIFY: u16 = 8392;
    pub const SET_PLAYER_BORN_DATA_REQ: u16 = 8541;
    pub const GET_SCENE_AREA_REQ: u16 = 8758;
    pub const PULL_PRIVATE_CHAT_REQ: u16 = 9281;
    pub const ENTER_SCENE_READY_RSP: u16 = 9948;
    pub const AVATAR_DATA_NOTIFY: u16 = 20143;
    pub const GADGET_INTERACT_RSP: u16 = 20297;
    pub const SET_OPEN_STATE_REQ: u16 = 20353;
    pub const SCENE_FORCE_UNLOCK_NOTIFY: u16 = 20389;
    pub const WORLD_PLAYER_INFO_NOTIFY: u16 = 20401;
    pub const SCENE_PLAYER_LOCATION_NOTIFY: u16 = 20584;
    pub const PLAYER_LOGIN_RSP: u16 = 20835;
    pub const PLAYER_STORE_NOTIFY: u16 = 20892;
    pub const SCENE_INIT_FINISH_RSP: u16 = 21392;
    pub const PLAYER_ENTER_SCENE_INFO_NOTIFY: u16 = 21761;
    pub const STORE_WEIGHT_LIMIT_NOTIFY: u16 = 22609;
    pub const PLAYER_LOGIN_REQ: u16 = 23172;
    pub const SET_OPEN_STATE_RSP: u16 = 23367;
    pub const UNION_CMD_NOTIFY: u16 = 24007;
    pub const PRIVATE_CHAT_RSP: u16 = 24603;
    pub const GET_PLAYER_TOKEN_REQ: u16 = 24604;
    pub const PLAYER_SET_PAUSE_RSP: u16 = 24681;
    pub const SYNC_SCENE_PLAY_TEAM_ENTITY_NOTIFY: u16 = 25445;
    pub const PULL_RECENT_CHAT_RSP: u16 = 25574;
    pub const SCENE_AREA_WEATHER_NOTIFY: u16 = 25995;
    pub const PING_RSP: u16 = 25763;
    pub const PING_REQ: u16 = 26605;
    pub const POST_ENTER_SCENE_RSP: u16 = 26760;
    pub const SCENE_TRANS_TO_POINT_REQ: u16 = 26942;
    pub const PLAYER_ENTER_SCENE_NOTIFY: u16 = 27748;
    pub const GET_PLAYER_TOKEN_RSP: u16 = 27808;
    pub const PLAYER_TIME_NOTIFY: u16 = 28073;
    pub const WORLD_PLAYER_RTT_NOTIFY: u16 = 28137;
    pub const PRIVATE_CHAT_NOTIFY: u16 = 28274;
    pub const ENTER_SCENE_PEER_NOTIFY: u16 = 28392;
    pub const SYNC_TEAM_ENTITY_NOTIFY: u16 = 28486;
    pub const GET_SCENE_POINT_RSP: u16 = 28627;
    pub const PLAYER_SET_PAUSE_REQ: u16 = 28734;
    pub const PLAYER_WORLD_SCENE_INFO_LIST_NOTIFY: u16 = 29592;
    pub const SCENE_PLAYER_INFO_NOTIFY: u16 = 29039;
    pub const PULL_PRIVATE_CHAT_RSP: u16 = 29757;
    pub const ALL_WIDGET_DATA_NOTIFY: u16 = 1743;
    pub const WIDGET_GADGET_ALL_DATA_NOTIFY: u16 = 6583;
    pub const CODEX_DATA_FULL_NOTIFY: u16 = 26852;
    pub const FINISHED_PARENT_QUEST_NOTIFY: u16 = 897;
    pub const PLAYER_LEVEL_REWARD_UPDATE_NOTIFY: u16 = 26146;
    pub const GROUP_SUITE_NOTIFY: u16 = 22857;
    pub const ENTER_WORLD_AREA_REQ: u16 = 1142;
    pub const ENTER_WORLD_AREA_RSP: u16 = 2758;
    pub const GET_WIDGET_SLOT_REQ: u16 = 20085;
    pub const GET_WIDGET_SLOT_RSP: u16 = 8352;
    pub const GET_WIDGET_QUICK_SLOT_LIST_REQ: u16 = 6949;
    pub const GET_WIDGET_QUICK_SLOT_LIST_RSP: u16 = 9610;
    pub const REUNION_BRIEF_INFO_REQ: u16 = 4610;
    pub const REUNION_BRIEF_INFO_RSP: u16 = 20945;
    pub const GET_REGION_SEARCH_REQ: u16 = 29966;
    pub const REGION_SEARCH_NOTIFY: u16 = 28985;
    pub const GET_ALL_ACTIVATED_BARGAIN_DATA_REQ: u16 = 26676;
    pub const GET_ALL_ACTIVATED_BARGAIN_DATA_RSP: u16 = 22497;
    pub const QUERY_CODEX_MONSTER_BE_KILLED_NUM_REQ: u16 = 2690;
    pub const QUERY_CODEX_MONSTER_BE_KILLED_NUM_RSP: u16 = 23251;
    pub const SET_CODEX_PUSHTIPS_READ_REQ: u16 = 594;
    pub const SET_CODEX_PUSHTIPS_READ_RSP: u16 = 3881;
    pub const GET_PUSH_TIPS_REWARD_REQ: u16 = 24813;
    pub const GET_PUSH_TIPS_REWARD_RSP: u16 = 9626;
    pub const AVATAR_SKILL_DEPOT_CHANGE_NOTIFY: u16 = 25666;
    pub const QUEST_GLOBAL_VAR_NOTIFY: u16 = 2810;
    pub const COMBINE_DATA_NOTIFY: u16 = 24832;
    pub const FORGE_DATA_NOTIFY: u16 = 27588;
    pub const COOK_DATA_NOTIFY: u16 = 3732;
    pub const COMPOUND_DATA_NOTIFY: u16 = 23233;
    pub const TOWER_BRIEF_DATA_NOTIFY: u16 = 8853;
    pub const HOME_BASIC_INFO_NOTIFY: u16 = 27499;
    pub const PLAYER_HOME_COMP_INFO_NOTIFY: u16 = 25564;
    pub const ACTIVITY_SCHEDULE_INFO_NOTIFY: u16 = 23766;
    pub const DAILY_TASK_DATA_NOTIFY: u16 = 26315;
    pub const WORLD_OWNER_DAILY_TASK_NOTIFY: u16 = 27757;
    pub const BATTLE_PASS_ALL_DATA_NOTIFY: u16 = 8477;
    pub const BEYOND_BATTLE_PASS_ALL_DATA_NOTIFY: u16 = 23745;
    pub const GET_PLAYER_SOCIAL_DETAIL_REQ: u16 = 533;
    pub const GET_PLAYER_SOCIAL_DETAIL_RSP: u16 = 9233;
    pub const GET_SHOP_REQ: u16 = 8825;
    pub const GET_SHOP_RSP: u16 = 6040;
    pub const TOWER_ALL_DATA_REQ: u16 = 22477;
    pub const TOWER_ALL_DATA_RSP: u16 = 5207;
    pub const GET_ACTIVITY_INFO_REQ: u16 = 22947;
    pub const GET_ACTIVITY_INFO_RSP: u16 = 26746;
    pub const NPC_TALK_REQ: u16 = 28616;
    pub const NPC_TALK_RSP: u16 = 20221;
    pub const UNLOCK_TRANS_POINT_REQ: u16 = 20494;
    pub const UNLOCK_TRANS_POINT_RSP: u16 = 6339;
    pub const SCENE_POINT_UNLOCK_NOTIFY: u16 = 9454;
    pub const ADD_QUEST_CONTENT_PROGRESS_REQ: u16 = 6284;
    pub const ADD_QUEST_CONTENT_PROGRESS_RSP: u16 = 816;
    pub const QUERY_PATH_REQ: u16 = 2302;
    pub const QUERY_PATH_RSP: u16 = 2377;
    pub const SCENE_AVATAR_STAMINA_STEP_REQ: u16 = 24614;
    pub const SCENE_AVATAR_STAMINA_STEP_RSP: u16 = 23102;
    pub const GADGET_STATE_NOTIFY: u16 = 4303;
    pub const STORE_ITEM_CHANGE_NOTIFY: u16 = 7608;
    pub const ITEM_ADD_HINT_NOTIFY: u16 = 5662;
    pub const WEAR_EQUIP_REQ: u16 = 126;
    pub const WEAR_EQUIP_RSP: u16 = 2481;
    pub const TAKEOFF_EQUIP_REQ: u16 = 28818;
    pub const TAKEOFF_EQUIP_RSP: u16 = 5674;
    pub const AVATAR_EQUIP_CHANGE_NOTIFY: u16 = 5724;
    pub const PLAYER_PROP_NOTIFY: u16 = 22660;
    pub const AVATAR_ADD_NOTIFY: u16 = 3231;
    pub const PLAYER_LOGOUT_REQ: u16 = 22252;
    pub const QUEST_LIST_UPDATE_NOTIFY: u16 = 24303;
    pub const AVATAR_FIGHT_PROP_UPDATE_NOTIFY: u16 = 6762;
    pub const AVATAR_UPGRADE_REQ: u16 = 25279;
    pub const AVATAR_UPGRADE_RSP: u16 = 29443;
    pub const AVATAR_PROP_NOTIFY: u16 = 561;
    pub const ENTER_TRANS_POINT_REGION_NOTIFY: u16 = 25959;
    pub const EXIT_TRANS_POINT_REGION_NOTIFY: u16 = 3410;
    pub const EVT_DO_SKILL_SUCC_NOTIFY: u16 = 21893;
    pub const ENTITY_AI_SYNC_NOTIFY: u16 = 9308;
    pub const EVT_AI_SYNC_COMBAT_THREAT_INFO_NOTIFY: u16 = 25422;
    pub const ENTITY_FIGHT_PROP_UPDATE_NOTIFY: u16 = 23211;
    pub const ENTITY_FIGHT_PROP_CHANGE_REASON_NOTIFY: u16 = 2257;
    pub const LIFE_STATE_CHANGE_NOTIFY: u16 = 7450;
    pub const AVATAR_LIFE_STATE_CHANGE_NOTIFY: u16 = 21416;
    pub const EVT_BEING_HIT_NOTIFY: u16 = 28582;
    pub const WORLD_PLAYER_DIE_NOTIFY: u16 = 4889;
    pub const WORLD_PLAYER_REVIVE_REQ: u16 = 21369;
    pub const WORLD_PLAYER_REVIVE_RSP: u16 = 22826;
}

/// Decoded wire packet frame (`0x4567 ... 0x89AB`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketFrame {
    pub cmd_id: u16,
    pub header: Vec<u8>,
    pub body: Vec<u8>,
}

impl PacketFrame {
    /// Build a frame with a `PacketHead` carrying `client_sequence_id = 3` and `sent_ms = 6`.
    pub fn with_seq(cmd_id: u16, client_seq: u32, sent_ms: u64, body: Vec<u8>) -> Self {
        let mut header = Vec::with_capacity(16);
        if client_seq != 0 {
            crate::v4_0::wire::push_varint_field(&mut header, 3, u64::from(client_seq));
        }
        if sent_ms != 0 {
            crate::v4_0::wire::push_varint_field(&mut header, 6, sent_ms);
        }
        Self {
            cmd_id,
            header,
            body,
        }
    }

    /// Extract `PacketHead.client_sequence_id` (`field 3`) from `self.header`, if present.
    pub fn client_sequence_id(&self) -> u32 {
        crate::v4_0::wire::read_varint_fields(&self.header)
            .into_iter()
            .find(|(f, _)| *f == 3)
            .map(|(_, v)| v as u32)
            .unwrap_or(0)
    }

    /// Return `true` if this outgoing command uses the initial dispatch XOR key rather than the session key.
    pub fn uses_dispatch_xor(&self) -> bool {
        matches!(
            self.cmd_id,
            cmd_v4_0::GET_PLAYER_TOKEN_RSP
                | cmd_v4_0::PLAYER_LOGIN_RSP
                | cmd_v7_2::GET_PLAYER_TOKEN_RSP
        )
    }

    /// Encode this frame into big-endian wire bytes.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let header_len = u16::try_from(self.header.len())
            .map_err(|_| ProtocolError::FrameTooLarge("header exceeds u16"))?;
        let body_len = u32::try_from(self.body.len())
            .map_err(|_| ProtocolError::FrameTooLarge("body exceeds u32"))?;

        let mut out = Vec::with_capacity(12 + self.header.len() + self.body.len());
        out.extend_from_slice(&PACKET_HEAD_MAGIC.to_be_bytes());
        out.extend_from_slice(&self.cmd_id.to_be_bytes());
        out.extend_from_slice(&header_len.to_be_bytes());
        out.extend_from_slice(&body_len.to_be_bytes());
        out.extend_from_slice(&self.header);
        out.extend_from_slice(&self.body);
        out.extend_from_slice(&PACKET_TAIL_MAGIC.to_be_bytes());
        Ok(out)
    }

    /// Decode a single wire frame from big-endian bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtocolError> {
        if bytes.len() < 12 {
            return Err(ProtocolError::InvalidFrame("frame shorter than 12 bytes"));
        }
        let head = u16::from_be_bytes([bytes[0], bytes[1]]);
        if head != PACKET_HEAD_MAGIC {
            return Err(ProtocolError::InvalidFrame("invalid head magic"));
        }

        let cmd_id = u16::from_be_bytes([bytes[2], bytes[3]]);
        let header_len = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
        let body_len = u32::from_be_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;

        let expected_len = 10 + header_len + body_len + 2;
        if bytes.len() != expected_len {
            return Err(ProtocolError::InvalidFrame("length mismatch"));
        }

        let tail_offset = 10 + header_len + body_len;
        let tail = u16::from_be_bytes([bytes[tail_offset], bytes[tail_offset + 1]]);
        if tail != PACKET_TAIL_MAGIC {
            return Err(ProtocolError::InvalidFrame("invalid tail magic"));
        }

        Ok(Self {
            cmd_id,
            header: bytes[10..10 + header_len].to_vec(),
            body: bytes[10 + header_len..tail_offset].to_vec(),
        })
    }
}

/// Apply symmetric XOR stream cipher in place using the provided key slice.
pub fn xor_crypt(buf: &mut [u8], key: &[u8]) {
    if key.is_empty() {
        return;
    }
    for (idx, byte) in buf.iter_mut().enumerate() {
        *byte ^= key[idx % key.len()];
    }
}
