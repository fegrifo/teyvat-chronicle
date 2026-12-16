use crate::GameRules;

/// Maximum players allowed in a single LAN co-op world.
pub const MAX_COOP_PLAYERS: usize = 4;

/// Local LAN co-op room state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopSession {
    pub host_uid: u64,
    pub member_uids: Vec<u64>,
}

impl CoopSession {
    /// Start a new LAN co-op session hosted by `host_uid`.
    pub fn new(host_uid: u64) -> Self {
        Self {
            host_uid,
            member_uids: vec![host_uid],
        }
    }

    /// Attempt to join a guest player to the LAN world (respecting `lan_coop_enabled` and max 4 players).
    pub fn join_guest(&mut self, guest_uid: u64, rules: &GameRules) -> bool {
        if !rules.lan_coop_enabled {
            return false;
        }
        if self.member_uids.contains(&guest_uid) {
            return true;
        }
        if self.member_uids.len() >= MAX_COOP_PLAYERS {
            return false;
        }
        self.member_uids.push(guest_uid);
        true
    }

    /// Remove a player from the LAN world (host cannot be removed via guest leave).
    pub fn leave_guest(&mut self, guest_uid: u64) {
        if guest_uid != self.host_uid {
            self.member_uids.retain(|&u| u != guest_uid);
        }
    }

    /// Whether a connected player may unlock statues, open shared chests, and enter domains/events.
    pub fn can_progress_world(&self, uid: u64, rules: &GameRules) -> bool {
        if uid == self.host_uid {
            return true;
        }
        self.member_uids.contains(&uid) && rules.coop_shared_progression
    }
}
