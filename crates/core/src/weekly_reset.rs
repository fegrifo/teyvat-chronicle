use crate::{CampaignStore, CoreError};

/// State kinds eligible for periodic reset when `GameRules::weekly_reset` is enabled.
pub const WEEKLY_RESET_KINDS: &[&str] = &["chest", "boss", "endgame"];

/// Optional Primogem cost to immediately reset a weekly boss without waiting 48h.
pub const WEEKLY_BOSS_INSTANT_RESET_PRIMOGEMS: u32 = 60;

/// Chest/world-object respawn tier in hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RespawnTier {
    /// Simple/Common chests: 2 days (48 hours).
    SimpleChest,
    /// Advanced chests (Exquisite, Precious, Luxurious): 5 days (120 hours).
    AdvancedChest,
    /// Weekly bosses: 2 days (48 hours), or instant reset for 60 Primogems.
    WeeklyBoss,
    /// Endgame challenges (e.g. Spiral Abyss): 7 days (168 hours).
    EndgameCycle,
}

impl RespawnTier {
    /// Return the configured respawn duration in hours.
    pub const fn hours(self) -> u64 {
        match self {
            Self::SimpleChest | Self::WeeklyBoss => 48,
            Self::AdvancedChest => 120,
            Self::EndgameCycle => 168,
        }
    }

    /// Infer chest respawn tier from a gadget ID (`7021xxxx`).
    pub fn from_chest_gadget_id(gadget_id: u32) -> Self {
        let suffix = gadget_id % 1000;
        if suffix < 110 {
            Self::SimpleChest
        } else {
            Self::AdvancedChest
        }
    }
}

/// Summary of a periodic world reset pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeeklyResetSummary {
    pub objects_reset: usize,
}

/// Reset all periodic world objects (`chest`, `boss`, `endgame`) for a campaign
/// whose `weekly_reset` rule is active.
pub fn run_weekly_reset(
    store: &CampaignStore,
    campaign_id: i64,
) -> Result<WeeklyResetSummary, CoreError> {
    let profile = store
        .get_campaign(campaign_id)?
        .ok_or(CoreError::CampaignNotFound(campaign_id))?;

    if !profile.rules.weekly_reset {
        return Ok(WeeklyResetSummary { objects_reset: 0 });
    }

    let states = store.list_world_states(campaign_id)?;
    let mut reset_count = 0;
    for mut st in states {
        if WEEKLY_RESET_KINDS.contains(&st.state_kind.as_str()) && st.opened_at.is_some() {
            st.opened_at = None;
            st.respawn_at = None;
            store.upsert_world_state(campaign_id, &st)?;
            reset_count += 1;
        }
    }

    Ok(WeeklyResetSummary {
        objects_reset: reset_count,
    })
}

/// Immediately reset a specific weekly boss reward state for `60` Primogems.
/// Returns `Ok(true)` if the boss was reset, or `Ok(false)` if Primogems are insufficient.
pub fn instant_reset_boss_with_primogems(
    store: &CampaignStore,
    campaign_id: i64,
    scene_id: u32,
    group_id: u32,
    config_id: u32,
    available_primogems: &mut u32,
) -> Result<bool, CoreError> {
    if *available_primogems < WEEKLY_BOSS_INSTANT_RESET_PRIMOGEMS {
        return Ok(false);
    }

    let states = store.list_world_states(campaign_id)?;
    let Some(mut target) = states.into_iter().find(|s| {
        s.scene_id == scene_id
            && s.group_id == group_id
            && s.config_id == config_id
            && s.state_kind == "boss"
    }) else {
        return Ok(false);
    };

    *available_primogems -= WEEKLY_BOSS_INSTANT_RESET_PRIMOGEMS;
    target.opened_at = None;
    target.respawn_at = None;
    store.upsert_world_state(campaign_id, &target)?;
    Ok(true)
}
