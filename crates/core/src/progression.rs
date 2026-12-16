use crate::{AvatarRecord, CampaignStore, CoreError, InventoryItemRecord};

/// Apply EXP/level and optional ascension to an avatar in the campaign store.
pub fn upgrade_avatar(
    store: &CampaignStore,
    campaign_id: i64,
    avatar_id: u32,
    levels_gained: u16,
    ascend: bool,
) -> Result<Option<AvatarRecord>, CoreError> {
    let avatars = store.list_avatars(campaign_id)?;
    let Some(mut av) = avatars.into_iter().find(|a| a.avatar_id == avatar_id) else {
        return Ok(None);
    };

    if ascend && av.ascension < 6 {
        av.ascension += 1;
    }
    let max_level = match av.ascension {
        0 => 20,
        1 => 40,
        2 => 50,
        3 => 60,
        4 => 70,
        5 => 80,
        _ => 90,
    };
    av.level = av.level.saturating_add(levels_gained).min(max_level);
    av.hp = 1000 + u32::from(av.level) * 120;
    store.upsert_avatar(campaign_id, &av)?;
    Ok(Some(av))
}

/// Upgrade a weapon's level and optional refinement rank in `inventory_items`.
pub fn upgrade_weapon(
    store: &CampaignStore,
    campaign_id: i64,
    weapon_guid: i64,
    levels_gained: u16,
    refine: bool,
) -> Result<Option<InventoryItemRecord>, CoreError> {
    let items = store.list_inventory_items(campaign_id)?;
    let Some(mut weapon) = items
        .into_iter()
        .find(|i| i.guid == weapon_guid && i.item_type == "WEAPON")
    else {
        return Ok(None);
    };

    weapon.level = weapon.level.saturating_add(levels_gained).min(90);
    if refine && weapon.refinement < 5 {
        weapon.refinement += 1;
    }
    store.upsert_inventory_item(campaign_id, &weapon)?;
    Ok(Some(weapon))
}

/// Level up a specific talent (`skill_id`) on an avatar and persist `skill_levels_json` in `CampaignStore`.
pub fn upgrade_avatar_talent(
    store: &CampaignStore,
    campaign_id: i64,
    avatar_id: u32,
    skill_id: u32,
) -> Result<Option<u32>, CoreError> {
    let avatars = store.list_avatars(campaign_id)?;
    let Some(mut av) = avatars.into_iter().find(|a| a.avatar_id == avatar_id) else {
        return Ok(None);
    };
    let mut map: std::collections::HashMap<String, u32> =
        serde_json::from_str(&av.skill_levels_json).unwrap_or_default();
    let key = skill_id.to_string();
    let next_lv = map.get(&key).copied().unwrap_or(1).saturating_add(1).min(10);
    map.insert(key, next_lv);
    av.skill_levels_json = serde_json::to_string(&map)?;
    store.upsert_avatar(campaign_id, &av)?;
    Ok(Some(next_lv))
}
