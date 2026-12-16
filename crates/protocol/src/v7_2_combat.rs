use crate::packet::{cmd_v7_2, PacketFrame};
use crate::v4_0::wire;
use crate::v7_2::{
    V72Session, AMBER_AVATAR_ENTITY_ID, AMBER_AVATAR_GUID, AMBER_AVATAR_ID,
    STARTER_AVATAR_ENTITY_ID, STARTER_AVATAR_GUID, STARTER_WEAPON_ENTITY_ID,
};

impl V72Session {
    /// Handle `ABILITY_INVOCATIONS_NOTIFY (20121)`: echo `ForwardType::All | AllExceptSelf` (1 | 4)
    /// and record structured ability telemetry without falling into `unhandled_rx`.
    pub(crate) fn handle_ability_invocations_notify(
        &mut self,
        body: &[u8],
        now: u64,
    ) -> Vec<PacketFrame> {
        let mut forward_entries = Vec::new();
        for (field, bytes) in wire::read_bytes_fields(body) {
            if field != 14 {
                continue;
            }
            let vars = wire::read_varint_fields(&bytes);
            let fwd = vars
                .iter()
                .find(|(f, _)| *f == 11)
                .map(|(_, v)| *v)
                .unwrap_or(0);
            if fwd == 1 || fwd == 4 {
                wire::push_bytes_field(&mut forward_entries, 14, &bytes);
            }
        }
        if forward_entries.is_empty() {
            Vec::new()
        } else {
            vec![PacketFrame::with_seq(
                cmd_v7_2::ABILITY_INVOCATIONS_NOTIFY,
                0,
                now,
                forward_entries,
            )]
        }
    }

    /// Handle `CHANGE_AVATAR_REQ` (`guid = 7`, `skill_id = 6`).
    pub(crate) fn handle_change_avatar_req(&mut self, body: &[u8], now: u64) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let guid = vars
            .iter()
            .find(|(f, _)| *f == 7)
            .map(|(_, v)| *v)
            .unwrap_or(STARTER_AVATAR_GUID);
        let skill_id = vars
            .iter()
            .find(|(f, _)| *f == 6)
            .map(|(_, v)| *v as u32)
            .unwrap_or(0);

        self.world_session.switch_avatar(guid);

        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 1, guid); // cur_guid
        wire::push_varint_field(&mut rsp, 8, u64::from(skill_id));
        wire::push_varint_field(&mut rsp, 9, 0); // retcode = 0

        let (_, _, scene_entity) = self.build_scene_avatar_payloads();
        let mut appear = Vec::with_capacity(280);
        wire::push_bytes_field(&mut appear, 2, &scene_entity);
        wire::push_varint_field(&mut appear, 9, 1); // VISION_BORN

        vec![
            PacketFrame::with_seq(cmd_v7_2::SCENE_ENTITY_APPEAR_NOTIFY, 0, now, appear),
            Self::build_entity_fight_prop_update_notify(
                STARTER_AVATAR_ENTITY_ID,
                self.active_avatar().hp as f32,
                now,
            ),
            PacketFrame::with_seq(cmd_v7_2::CHANGE_AVATAR_RSP, 0, now, rsp),
        ]
    }

    /// Handle `SET_UP_AVATAR_TEAM_REQ (28691)` (`team_id = 6`, `cur_avatar_guid = 13`, `avatar_team_guid_list = 15`).
    pub(crate) fn handle_set_up_avatar_team_req(
        &mut self,
        body: &[u8],
        now: u64,
    ) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let team_id = vars.iter().find(|(f, _)| *f == 6).map(|(_, v)| *v as u32).unwrap_or(1);
        let cur_guid = vars
            .iter()
            .find(|(f, _)| *f == 13)
            .map(|(_, v)| *v)
            .unwrap_or(STARTER_AVATAR_GUID);

        let mut guids = Vec::new();
        for (f, bytes) in wire::read_bytes_fields(body) {
            if f == 15 {
                let mut pos = 0usize;
                while pos < bytes.len() {
                    if let Some((val, len)) = wire::read_varint(&bytes[pos..]) {
                        if val != 0 {
                            guids.push(val);
                        }
                        pos += len;
                    } else {
                        break;
                    }
                }
            }
        }
        if guids.is_empty() {
            guids.push(STARTER_AVATAR_GUID);
        }

        let (_, traveler_scene_avatar, _) = self.build_scene_avatar_payloads();
        let mut team_update = Vec::with_capacity(256);
        for &guid in &guids {
            let (entity_id, scene_av) = if guid == AMBER_AVATAR_GUID {
                let mut amber_scene = Vec::with_capacity(64);
                wire::push_varint_field(&mut amber_scene, 1, u64::from(self.profile.uid));
                wire::push_varint_field(&mut amber_scene, 2, u64::from(AMBER_AVATAR_ID));
                wire::push_varint_field(&mut amber_scene, 3, guid);
                wire::push_varint_field(&mut amber_scene, 4, 1); // peer_id
                wire::push_varint_field(&mut amber_scene, 7, 1); // skill_depot_id fallback
                (AMBER_AVATAR_ENTITY_ID, amber_scene)
            } else {
                (STARTER_AVATAR_ENTITY_ID, traveler_scene_avatar.clone())
            };
            let mut sta = Vec::with_capacity(128);
            wire::push_varint_field(&mut sta, 2, u64::from(self.profile.uid));
            wire::push_bytes_field(&mut sta, 3, &scene_av);
            wire::push_varint_field(&mut sta, 4, guid);
            wire::push_varint_field(&mut sta, 5, u64::from(self.scene_id));
            wire::push_varint_field(&mut sta, 7, u64::from(entity_id));
            wire::push_varint_field(&mut sta, 8, u64::from(STARTER_WEAPON_ENTITY_ID));
            wire::push_varint_field(&mut sta, 10, if guid == cur_guid { 1 } else { 0 });
            wire::push_bytes_field(&mut team_update, 5, &sta);
        }
        wire::push_varint_field(&mut team_update, 13, 0); // is_in_mp = false

        let mut packed_guids = Vec::with_capacity(guids.len() * 10);
        for &g in &guids {
            wire::push_varint(&mut packed_guids, g);
        }
        let mut rsp = Vec::with_capacity(48);
        wire::push_varint_field(&mut rsp, 2, u64::from(team_id));
        wire::push_varint_field(&mut rsp, 9, cur_guid);
        wire::push_varint_field(&mut rsp, 12, 0); // retcode = 0
        wire::push_bytes_field(&mut rsp, 15, &packed_guids);

        vec![
            PacketFrame::with_seq(cmd_v7_2::SCENE_TEAM_UPDATE_NOTIFY, 0, now, team_update),
            PacketFrame::with_seq(cmd_v7_2::SET_UP_AVATAR_TEAM_RSP, 0, now, rsp),
        ]
    }
}
