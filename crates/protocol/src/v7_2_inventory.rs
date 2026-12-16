#![allow(dead_code)]
use crate::packet::{cmd_v7_2, PacketFrame};
use crate::v4_0::wire;
use crate::v7_2::{V72Session, STARTER_AVATAR_ENTITY_ID, STARTER_AVATAR_GUID};

impl V72Session {
    /// Handle `WEAR_EQUIP_REQ` (`equip_guid = 4`, `avatar_guid = 8`).
    pub(crate) fn handle_wear_equip_req(&mut self, body: &[u8], now: u64) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let equip_guid = vars.iter().find(|(f, _)| *f == 4).map(|(_, v)| *v).unwrap_or(0);
        let avatar_guid = vars
            .iter()
            .find(|(f, _)| *f == 8)
            .map(|(_, v)| *v)
            .unwrap_or(STARTER_AVATAR_GUID);

        let mut item_id = 0u32;
        if let Some(eq) = self.owned_equips.iter().find(|e| e.guid == equip_guid).cloned() {
            item_id = eq.item_id;
            if eq.equip_slot != 6 {
                let slot = eq.equip_slot;
                self.equipped_reliquaries.insert(slot, (eq.guid, eq.item_id));
                if let Some(av) = self.world_session.active_avatar_mut() {
                    av.equip_reliquary(slot, eq.guid);
                }
            } else {
                self.equipped_weapon = (eq.guid, eq.item_id);
                if let Some(av) = self.world_session.active_avatar_mut() {
                    av.equip_weapon(eq.guid);
                }
            }
            self.save_world_dat();
        }

        let mut equip_ntf = Vec::with_capacity(32);
        wire::push_varint_field(&mut equip_ntf, 9, u64::from(item_id));
        wire::push_varint_field(&mut equip_ntf, 10, avatar_guid);
        wire::push_varint_field(&mut equip_ntf, 11, equip_guid);

        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 5, equip_guid);
        wire::push_varint_field(&mut rsp, 6, 0); // retcode = 0
        wire::push_varint_field(&mut rsp, 9, avatar_guid);

        vec![
            PacketFrame::with_seq(cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY, 0, now, equip_ntf),
            self.build_fight_prop_update_notify(avatar_guid, now),
            PacketFrame::with_seq(cmd_v7_2::WEAR_EQUIP_RSP, 0, now, rsp),
        ]
    }

    /// Handle `TAKEOFF_EQUIP_REQ` (`slot = 13`, `avatar_guid = 15`).
    pub(crate) fn handle_takeoff_equip_req(&mut self, body: &[u8], now: u64) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let slot = vars.iter().find(|(f, _)| *f == 13).map(|(_, v)| *v as u32).unwrap_or(0);
        let avatar_guid = vars
            .iter()
            .find(|(f, _)| *f == 15)
            .map(|(_, v)| *v)
            .unwrap_or(STARTER_AVATAR_GUID);

        self.equipped_reliquaries.remove(&slot);
        if let Some(av) = self.world_session.active_avatar_mut() {
            av.takeoff_reliquary(slot);
        }
        self.save_world_dat();

        let mut equip_ntf = Vec::with_capacity(24);
        wire::push_varint_field(&mut equip_ntf, 10, avatar_guid);
        wire::push_varint_field(&mut equip_ntf, 12, u64::from(slot));

        let mut rsp = Vec::with_capacity(24);
        wire::push_varint_field(&mut rsp, 4, u64::from(slot));
        wire::push_varint_field(&mut rsp, 5, avatar_guid);

        vec![
            PacketFrame::with_seq(cmd_v7_2::AVATAR_EQUIP_CHANGE_NOTIFY, 0, now, equip_ntf),
            self.build_fight_prop_update_notify(avatar_guid, now),
            PacketFrame::with_seq(cmd_v7_2::TAKEOFF_EQUIP_RSP, 0, now, rsp),
        ]
    }

    /// Handle `USE_ITEM_REQ` (food/healing items).
    pub(crate) fn handle_use_item_req(&mut self, body: &[u8], now: u64) -> Vec<PacketFrame> {
        let vars = wire::read_varint_fields(body);
        let guid = vars.iter().find(|(f, _)| *f == 12).map(|(_, v)| *v).unwrap_or(STARTER_AVATAR_GUID);
        let max_hp = self
            .compute_active_avatar_stats()
            .into_iter()
            .find(|(k, _)| *k == 2000)
            .map(|(_, v)| v)
            .unwrap_or(911.791);
        let mut av = self.active_avatar();
        let new_hp = ((av.hp as f32) + max_hp * 0.25).min(max_hp);
        av.hp = new_hp as u32;
        if let Some(store) = &self.store {
            if let Ok(guard) = store.lock() {
                let _ = guard.upsert_avatar(self.profile.id, &av);
            }
        }
        let mut rsp = Vec::with_capacity(16);
        wire::push_varint_field(&mut rsp, 12, guid);
        vec![
            Self::build_entity_fight_prop_update_notify(STARTER_AVATAR_ENTITY_ID, new_hp, now),
            PacketFrame::with_seq(cmd_v7_2::USE_ITEM_RSP, 0, now, rsp),
        ]
    }
}
