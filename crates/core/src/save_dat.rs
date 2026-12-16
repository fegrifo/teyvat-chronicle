use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

use crate::db::{
    AvatarRecord, CampaignStore, GachaHistoryRecord, InventoryItemRecord, QuestRecord,
    WorldStateRecord, CORE_SCHEMA_VERSION,
};
use crate::{CampaignProfile, CoreError};

const DAT_MAGIC: &[u8; 4] = b"TCDS";
const DAT_FORMAT_VERSION: u16 = 1;

fn default_core_schema_version() -> u32 {
    CORE_SCHEMA_VERSION
}

/// Full portable campaign snapshot stored inside a `.dat` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CampaignSnapshot {
    #[serde(default = "default_core_schema_version")]
    pub core_schema_version: u32,
    pub profile: CampaignProfile,
    pub avatars: Vec<AvatarRecord>,
    pub inventory_items: Vec<InventoryItemRecord>,
    pub world_states: Vec<WorldStateRecord>,
    pub quests: Vec<QuestRecord>,
    pub gacha_history: Vec<GachaHistoryRecord>,
}

/// Export a campaign from SQLite WAL into a versioned `.dat` file with CRC32 integrity check.
///
/// Binary layout: `[4-byte magic "TCDS"][2-byte u16 version LE][4-byte u32 CRC32 LE][UTF-8 JSON payload]`
pub fn export_campaign_dat<P: AsRef<Path>>(
    store: &CampaignStore,
    campaign_id: i64,
    out_path: P,
) -> Result<(), CoreError> {
    let profile = store
        .get_campaign(campaign_id)?
        .ok_or(CoreError::CampaignNotFound(campaign_id))?;

    let snapshot = CampaignSnapshot {
        core_schema_version: store.schema_version()?,
        profile,
        avatars: store.list_avatars(campaign_id)?,
        inventory_items: store.list_inventory_items(campaign_id)?,
        world_states: store.list_world_states(campaign_id)?,
        quests: store.list_quests(campaign_id)?,
        gacha_history: store.list_gacha_history(campaign_id)?,
    };

    let payload = serde_json::to_vec_pretty(&snapshot)?;
    let crc = crc32fast::hash(&payload);

    let mut bytes = Vec::with_capacity(10 + payload.len());
    bytes.extend_from_slice(DAT_MAGIC);
    bytes.extend_from_slice(&DAT_FORMAT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&crc.to_le_bytes());
    bytes.extend_from_slice(&payload);

    fs::write(out_path, bytes)?;
    Ok(())
}

/// Read and verify a `.dat` file, then import the campaign into the SQLite store.
pub fn import_campaign_dat<P: AsRef<Path>>(
    store: &CampaignStore,
    in_path: P,
) -> Result<i64, CoreError> {
    let bytes = fs::read(in_path)?;
    if bytes.len() < 10 || &bytes[0..4] != DAT_MAGIC {
        return Err(CoreError::InvalidDat("invalid magic header".to_string()));
    }

    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != DAT_FORMAT_VERSION {
        return Err(CoreError::InvalidDat(format!(
            "unsupported format version {version}"
        )));
    }

    let expected_crc = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
    let payload = &bytes[10..];
    let actual_crc = crc32fast::hash(payload);
    if expected_crc != actual_crc {
        return Err(CoreError::InvalidDat(format!(
            "CRC32 mismatch (expected {expected_crc:#010x}, got {actual_crc:#010x})"
        )));
    }

    let snapshot: CampaignSnapshot = serde_json::from_slice(payload)?;
    store.import_snapshot(
        &snapshot.profile,
        &snapshot.avatars,
        &snapshot.inventory_items,
        &snapshot.world_states,
        &snapshot.quests,
        &snapshot.gacha_history,
    )
}
