use crate::{CampaignStore, CoreError, InventoryItemRecord, WorldStateRecord};

/// Outcome of claiming a domain, ley line, or boss reward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardClaimResult {
    pub resin_spent: u32,
    pub granted_item_id: u32,
    pub granted_count: u32,
}

/// Record a chest opening in `world_state` and grant its reward item.
pub fn open_chest(
    store: &CampaignStore,
    campaign_id: i64,
    scene_id: u32,
    group_id: u32,
    config_id: u32,
    reward_item_id: u32,
    reward_count: u32,
    timestamp_iso: &str,
) -> Result<(), CoreError> {
    store.upsert_world_state(
        campaign_id,
        &WorldStateRecord {
            scene_id,
            group_id,
            config_id,
            state_kind: "chest".to_string(),
            opened_at: Some(timestamp_iso.to_string()),
            respawn_at: None,
        },
    )?;

    let guid = ((scene_id as i64) << 40) ^ ((group_id as i64) << 16) ^ (config_id as i64);
    store.upsert_inventory_item(
        campaign_id,
        &InventoryItemRecord {
            guid,
            item_id: reward_item_id,
            item_type: "MATERIAL".to_string(),
            count: reward_count,
            level: 1,
            refinement: 0,
            equipped_avatar_guid: None,
            extra_json: "{}".to_string(),
        },
    )?;
    Ok(())
}

/// Claim a domain or boss reward, respecting `GameRules::free_resin`.
pub fn claim_farm_reward(
    store: &CampaignStore,
    campaign_id: i64,
    normal_resin_cost: u32,
    reward_item_id: u32,
    reward_count: u32,
) -> Result<RewardClaimResult, CoreError> {
    let profile = store
        .get_campaign(campaign_id)?
        .ok_or(CoreError::CampaignNotFound(campaign_id))?;

    let resin_spent = if profile.rules.free_resin {
        0
    } else {
        normal_resin_cost
    };

    Ok(RewardClaimResult {
        resin_spent,
        granted_item_id: reward_item_id,
        granted_count: reward_count,
    })
}

/// Skip the earliest unfinished quest/dialogue in a campaign when `allow_dialogue_skip_hotkey` is enabled.
/// Returns `Ok(Some(quest_id))` if a quest was skipped, or `Ok(None)` if disabled or none pending.
pub fn skip_active_quest(store: &CampaignStore, campaign_id: i64) -> Result<Option<u32>, CoreError> {
    let profile = store
        .get_campaign(campaign_id)?
        .ok_or(CoreError::CampaignNotFound(campaign_id))?;

    if !profile.rules.allow_dialogue_skip_hotkey {
        return Ok(None);
    }

    let quests = store.list_quests(campaign_id)?;
    let Some(mut active) = quests.into_iter().find(|q| q.state != 3) else {
        return Ok(None);
    };

    active.state = 3; // QUEST_STATE_FINISHED
    store.upsert_quest(campaign_id, &active)?;
    Ok(Some(active.quest_id))
}
