use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::{CampaignProfile, CoreError, GameRules, TimelinePhase};

/// Current SQLite schema version stored in `PRAGMA user_version` and `.dat` snapshots.
pub const CORE_SCHEMA_VERSION: u32 = 2;

/// Unix timestamp of `2026-01-01T00:00:00Z`.
const EPOCH_2026_SECS: u64 = 1_767_225_600;

/// Deterministic 9-digit UID generator (`100_000_000..=999_999_999`) combining seconds
/// since `2026-01-01T00:00:00Z` with a local entropy `salt` to avoid LAN/Co-op collisions.
pub fn generate_unique_uid(timestamp_secs_since_2026: u64, salt: u32) -> u64 {
    let t = timestamp_secs_since_2026 as u32;
    let raw = ((t ^ salt).wrapping_mul(2_654_435_761)) % 900_000_000;
    100_000_000 + u64::from(raw)
}

/// Generate a 9-digit UID using the current wall-clock time since `2026-01-01T00:00:00Z`
/// and a local salt derived from PID + subsecond nanoseconds + campaign row id.
pub fn generate_local_uid(extra_salt: u32) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let t = now.as_secs().saturating_sub(EPOCH_2026_SECS);
    let salt = std::process::id() ^ now.subsec_nanos() ^ extra_salt.wrapping_mul(0x9E37_79B9);
    generate_unique_uid(t, salt)
}

/// Append-only deterministic core event types indexed by fixed simulation `tick`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CoreEventKind {
    EntitySpawned {
        entity_id: u32,
        entity_kind: String,
        config_id: u32,
    },
    DamageApplied {
        attacker_id: u32,
        target_id: u32,
        damage: f32,
        new_hp: f32,
    },
    ItemCollected {
        item_id: u32,
        count: u32,
    },
    QuestUpdated {
        quest_id: u32,
        state: u8,
    },
    SceneChanged {
        scene_id: u32,
        pos: [f32; 3],
    },
}

impl CoreEventKind {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::EntitySpawned { .. } => "EntitySpawned",
            Self::DamageApplied { .. } => "DamageApplied",
            Self::ItemCollected { .. } => "ItemCollected",
            Self::QuestUpdated { .. } => "QuestUpdated",
            Self::SceneChanged { .. } => "SceneChanged",
        }
    }
}

/// Persisted row in the append-only `event_log` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoreEventRecord {
    pub id: i64,
    pub campaign_id: i64,
    pub tick: u64,
    pub event: CoreEventKind,
    pub created_at: String,
}

/// Persisted avatar record belonging to a campaign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarRecord {
    pub avatar_id: u32,
    pub level: u16,
    pub exp: u32,
    pub ascension: u8,
    pub constellation: u8,
    pub hp: u32,
    pub energy: u32,
    pub skill_levels_json: String,
}

/// Persisted inventory item (weapon, reliquary, or material).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryItemRecord {
    pub guid: i64,
    pub item_id: u32,
    pub item_type: String,
    pub count: u32,
    pub level: u16,
    pub refinement: u8,
    pub equipped_avatar_guid: Option<i64>,
    pub extra_json: String,
}

/// Persisted world object state (chest, gadget, boss, or teleport waypoint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldStateRecord {
    pub scene_id: u32,
    pub group_id: u32,
    pub config_id: u32,
    pub state_kind: String,
    pub opened_at: Option<String>,
    pub respawn_at: Option<String>,
}

/// Persisted quest state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestRecord {
    pub quest_id: u32,
    pub main_quest_id: u32,
    pub state: u8,
    pub progress_json: String,
}

/// Persisted chronological gacha pull record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GachaHistoryRecord {
    pub id: i64,
    pub banner_id: u32,
    pub item_id: u32,
    pub rarity: u8,
    pub pity_4: u16,
    pub pity_5: u16,
    pub created_at: String,
}

/// SQLite (WAL) store for local campaigns and world state.
pub struct CampaignStore {
    conn: Connection,
}

impl CampaignStore {
    /// Open or create a campaign database with WAL mode enabled.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, CoreError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), CoreError> {
        let current_version: u32 = self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?;
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS campaigns (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                player_name TEXT NOT NULL,
                uid INTEGER NOT NULL,
                timeline_major INTEGER NOT NULL,
                timeline_minor INTEGER NOT NULL,
                timeline_label TEXT NOT NULL,
                rules_json TEXT NOT NULL,
                world_seed INTEGER NOT NULL DEFAULT 0,
                last_weekly_reset TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );

            CREATE TABLE IF NOT EXISTS avatars (
                campaign_id INTEGER NOT NULL,
                avatar_id INTEGER NOT NULL,
                level INTEGER NOT NULL DEFAULT 1,
                exp INTEGER NOT NULL DEFAULT 0,
                ascension INTEGER NOT NULL DEFAULT 0,
                constellation INTEGER NOT NULL DEFAULT 0,
                hp INTEGER NOT NULL DEFAULT 1000,
                energy INTEGER NOT NULL DEFAULT 0,
                skill_levels_json TEXT NOT NULL DEFAULT '{}',
                PRIMARY KEY (campaign_id, avatar_id),
                FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS inventory_items (
                campaign_id INTEGER NOT NULL,
                guid INTEGER NOT NULL,
                item_id INTEGER NOT NULL,
                item_type TEXT NOT NULL,
                count INTEGER NOT NULL DEFAULT 1,
                level INTEGER NOT NULL DEFAULT 1,
                refinement INTEGER NOT NULL DEFAULT 0,
                equipped_avatar_guid INTEGER,
                extra_json TEXT NOT NULL DEFAULT '{}',
                PRIMARY KEY (campaign_id, guid),
                FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS world_state (
                campaign_id INTEGER NOT NULL,
                scene_id INTEGER NOT NULL,
                group_id INTEGER NOT NULL,
                config_id INTEGER NOT NULL,
                state_kind TEXT NOT NULL,
                opened_at TEXT,
                respawn_at TEXT,
                PRIMARY KEY (campaign_id, scene_id, group_id, config_id),
                FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS quests (
                campaign_id INTEGER NOT NULL,
                quest_id INTEGER NOT NULL,
                main_quest_id INTEGER NOT NULL,
                state INTEGER NOT NULL,
                progress_json TEXT NOT NULL DEFAULT '{}',
                PRIMARY KEY (campaign_id, quest_id),
                FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS gacha_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                campaign_id INTEGER NOT NULL,
                banner_id INTEGER NOT NULL,
                item_id INTEGER NOT NULL,
                rarity INTEGER NOT NULL,
                pity_4 INTEGER NOT NULL,
                pity_5 INTEGER NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
            );",
        )?;
        if current_version < 2 {
            self.conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS event_log (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    campaign_id INTEGER NOT NULL,
                    tick INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')),
                    FOREIGN KEY (campaign_id) REFERENCES campaigns(id) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_event_log_campaign_tick
                    ON event_log (campaign_id, tick);",
            )?;
            self.conn
                .pragma_update(None, "user_version", CORE_SCHEMA_VERSION)?;
        }
        Ok(())
    }

    /// Return the current SQLite `PRAGMA user_version` schema version.
    pub fn schema_version(&self) -> Result<u32, CoreError> {
        self.conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(CoreError::from)
    }

    /// Create a new local campaign starting at the 1.0 era.
    pub fn create_campaign(&self, player_name: &str) -> Result<CampaignProfile, CoreError> {
        let phase = TimelinePhase::launch_1_0();
        let rules = GameRules::default();
        let rules_json = serde_json::to_string(&rules)?;
        let uid = 100_000_001_u64;

        self.conn.execute(
            "INSERT INTO campaigns (player_name, uid, timeline_major, timeline_minor, timeline_label, rules_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                player_name,
                uid as i64,
                phase.major,
                phase.minor,
                phase.label,
                rules_json
            ],
        )?;

        let id = self.conn.last_insert_rowid();
        let assigned_uid = generate_local_uid(id as u32);
        self.conn.execute(
            "UPDATE campaigns SET uid = ?1 WHERE id = ?2",
            params![assigned_uid as i64, id],
        )?;

        Ok(CampaignProfile {
            id,
            uid: assigned_uid,
            player_name: player_name.to_string(),
            phase,
            rules,
        })
    }

    /// Update the `TimelinePhase` of an existing campaign (e.g. advancing from 1.0 -> 1.1).
    pub fn set_campaign_phase(
        &self,
        campaign_id: i64,
        phase: &TimelinePhase,
    ) -> Result<(), CoreError> {
        self.conn.execute(
            "UPDATE campaigns SET timeline_major = ?1, timeline_minor = ?2, timeline_label = ?3 WHERE id = ?4",
            params![phase.major, phase.minor, phase.label, campaign_id],
        )?;
        Ok(())
    }

    /// Fetch a campaign by ID.
    pub fn get_campaign(&self, campaign_id: i64) -> Result<Option<CampaignProfile>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, uid, player_name, timeline_major, timeline_minor, timeline_label, rules_json
             FROM campaigns WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![campaign_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(Self::row_to_profile(row)?))
    }

    /// Delete a campaign and all its child records (`ON DELETE CASCADE`).
    pub fn delete_campaign(&self, campaign_id: i64) -> Result<bool, CoreError> {
        let affected = self
            .conn
            .execute("DELETE FROM campaigns WHERE id = ?1", params![campaign_id])?;
        Ok(affected > 0)
    }

    /// List all saved local campaigns.
    pub fn list_campaigns(&self) -> Result<Vec<CampaignProfile>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, uid, player_name, timeline_major, timeline_minor, timeline_label, rules_json
             FROM campaigns ORDER BY id",
        )?;
        let rows = stmt.query_map([], Self::row_to_profile)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    fn row_to_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<CampaignProfile> {
        let rules_json: String = row.get(6)?;
        let rules: GameRules = serde_json::from_str(&rules_json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
        })?;
        Ok(CampaignProfile {
            id: row.get(0)?,
            uid: row.get::<_, i64>(1)? as u64,
            player_name: row.get(2)?,
            phase: TimelinePhase {
                major: row.get(3)?,
                minor: row.get(4)?,
                label: row.get(5)?,
            },
            rules,
        })
    }

    /// Insert or update an avatar in a campaign.
    pub fn upsert_avatar(&self, campaign_id: i64, avatar: &AvatarRecord) -> Result<(), CoreError> {
        self.conn.execute(
            "INSERT INTO avatars (campaign_id, avatar_id, level, exp, ascension, constellation, hp, energy, skill_levels_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(campaign_id, avatar_id) DO UPDATE SET
               level = excluded.level,
               exp = excluded.exp,
               ascension = excluded.ascension,
               constellation = excluded.constellation,
               hp = excluded.hp,
               energy = excluded.energy,
               skill_levels_json = excluded.skill_levels_json",
            params![
                campaign_id,
                avatar.avatar_id,
                avatar.level,
                avatar.exp,
                avatar.ascension,
                avatar.constellation,
                avatar.hp,
                avatar.energy,
                avatar.skill_levels_json
            ],
        )?;
        Ok(())
    }

    /// List avatars belonging to a campaign.
    pub fn list_avatars(&self, campaign_id: i64) -> Result<Vec<AvatarRecord>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT avatar_id, level, exp, ascension, constellation, hp, energy, skill_levels_json
             FROM avatars WHERE campaign_id = ?1 ORDER BY avatar_id",
        )?;
        let rows = stmt.query_map(params![campaign_id], |row| {
            Ok(AvatarRecord {
                avatar_id: row.get(0)?,
                level: row.get(1)?,
                exp: row.get(2)?,
                ascension: row.get(3)?,
                constellation: row.get(4)?,
                hp: row.get(5)?,
                energy: row.get(6)?,
                skill_levels_json: row.get(7)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Insert or update an inventory item.
    pub fn upsert_inventory_item(
        &self,
        campaign_id: i64,
        item: &InventoryItemRecord,
    ) -> Result<(), CoreError> {
        self.conn.execute(
            "INSERT INTO inventory_items (campaign_id, guid, item_id, item_type, count, level, refinement, equipped_avatar_guid, extra_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(campaign_id, guid) DO UPDATE SET
               item_id = excluded.item_id,
               item_type = excluded.item_type,
               count = excluded.count,
               level = excluded.level,
               refinement = excluded.refinement,
               equipped_avatar_guid = excluded.equipped_avatar_guid,
               extra_json = excluded.extra_json",
            params![
                campaign_id,
                item.guid,
                item.item_id,
                item.item_type,
                item.count,
                item.level,
                item.refinement,
                item.equipped_avatar_guid,
                item.extra_json
            ],
        )?;
        Ok(())
    }

    /// List inventory items for a campaign.
    pub fn list_inventory_items(
        &self,
        campaign_id: i64,
    ) -> Result<Vec<InventoryItemRecord>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT guid, item_id, item_type, count, level, refinement, equipped_avatar_guid, extra_json
             FROM inventory_items WHERE campaign_id = ?1 ORDER BY guid",
        )?;
        let rows = stmt.query_map(params![campaign_id], |row| {
            Ok(InventoryItemRecord {
                guid: row.get(0)?,
                item_id: row.get(1)?,
                item_type: row.get(2)?,
                count: row.get(3)?,
                level: row.get(4)?,
                refinement: row.get(5)?,
                equipped_avatar_guid: row.get(6)?,
                extra_json: row.get(7)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Insert or update a world object state.
    pub fn upsert_world_state(
        &self,
        campaign_id: i64,
        state: &WorldStateRecord,
    ) -> Result<(), CoreError> {
        self.conn.execute(
            "INSERT INTO world_state (campaign_id, scene_id, group_id, config_id, state_kind, opened_at, respawn_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(campaign_id, scene_id, group_id, config_id) DO UPDATE SET
               state_kind = excluded.state_kind,
               opened_at = excluded.opened_at,
               respawn_at = excluded.respawn_at",
            params![
                campaign_id,
                state.scene_id,
                state.group_id,
                state.config_id,
                state.state_kind,
                state.opened_at,
                state.respawn_at
            ],
        )?;
        Ok(())
    }

    /// List persisted world states for a campaign.
    pub fn list_world_states(&self, campaign_id: i64) -> Result<Vec<WorldStateRecord>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT scene_id, group_id, config_id, state_kind, opened_at, respawn_at
             FROM world_state WHERE campaign_id = ?1 ORDER BY scene_id, group_id, config_id",
        )?;
        let rows = stmt.query_map(params![campaign_id], |row| {
            Ok(WorldStateRecord {
                scene_id: row.get(0)?,
                group_id: row.get(1)?,
                config_id: row.get(2)?,
                state_kind: row.get(3)?,
                opened_at: row.get(4)?,
                respawn_at: row.get(5)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Insert or update a quest record.
    pub fn upsert_quest(&self, campaign_id: i64, quest: &QuestRecord) -> Result<(), CoreError> {
        self.conn.execute(
            "INSERT INTO quests (campaign_id, quest_id, main_quest_id, state, progress_json)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(campaign_id, quest_id) DO UPDATE SET
               main_quest_id = excluded.main_quest_id,
               state = excluded.state,
               progress_json = excluded.progress_json",
            params![
                campaign_id,
                quest.quest_id,
                quest.main_quest_id,
                quest.state,
                quest.progress_json
            ],
        )?;
        Ok(())
    }

    /// List quests for a campaign.
    pub fn list_quests(&self, campaign_id: i64) -> Result<Vec<QuestRecord>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT quest_id, main_quest_id, state, progress_json
             FROM quests WHERE campaign_id = ?1 ORDER BY quest_id",
        )?;
        let rows = stmt.query_map(params![campaign_id], |row| {
            Ok(QuestRecord {
                quest_id: row.get(0)?,
                main_quest_id: row.get(1)?,
                state: row.get(2)?,
                progress_json: row.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Append a gacha pull to campaign history.
    pub fn record_gacha_pull(
        &self,
        campaign_id: i64,
        banner_id: u32,
        item_id: u32,
        rarity: u8,
        pity_4: u16,
        pity_5: u16,
    ) -> Result<(), CoreError> {
        self.conn.execute(
            "INSERT INTO gacha_history (campaign_id, banner_id, item_id, rarity, pity_4, pity_5)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![campaign_id, banner_id, item_id, rarity, pity_4, pity_5],
        )?;
        Ok(())
    }

    /// List gacha history for a campaign.
    pub fn list_gacha_history(
        &self,
        campaign_id: i64,
    ) -> Result<Vec<GachaHistoryRecord>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, banner_id, item_id, rarity, pity_4, pity_5, created_at
             FROM gacha_history WHERE campaign_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![campaign_id], |row| {
            Ok(GachaHistoryRecord {
                id: row.get(0)?,
                banner_id: row.get(1)?,
                item_id: row.get(2)?,
                rarity: row.get(3)?,
                pity_4: row.get(4)?,
                pity_5: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Import a full campaign snapshot into a new campaign row, preserving all child records.
    pub fn import_snapshot(
        &self,
        profile: &CampaignProfile,
        avatars: &[AvatarRecord],
        items: &[InventoryItemRecord],
        world_states: &[WorldStateRecord],
        quests: &[QuestRecord],
        gacha: &[GachaHistoryRecord],
    ) -> Result<i64, CoreError> {
        let mut rules = profile.rules.clone();
        // Enforce permanent project invariant on import as well.
        rules.allow_miliastra = false;
        let rules_json = serde_json::to_string(&rules)?;

        self.conn.execute(
            "INSERT INTO campaigns (player_name, uid, timeline_major, timeline_minor, timeline_label, rules_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                profile.player_name,
                profile.uid as i64,
                profile.phase.major,
                profile.phase.minor,
                profile.phase.label,
                rules_json
            ],
        )?;
        let campaign_id = self.conn.last_insert_rowid();

        for av in avatars {
            self.upsert_avatar(campaign_id, av)?;
        }
        for it in items {
            self.upsert_inventory_item(campaign_id, it)?;
        }
        for ws in world_states {
            self.upsert_world_state(campaign_id, ws)?;
        }
        for q in quests {
            self.upsert_quest(campaign_id, q)?;
        }
        for g in gacha {
            self.record_gacha_pull(
                campaign_id,
                g.banner_id,
                g.item_id,
                g.rarity,
                g.pity_4,
                g.pity_5,
            )?;
        }

        Ok(campaign_id)
    }

    /// Append a deterministic core event to the `event_log` table indexed by `tick`.
    pub fn append_event_log(
        &self,
        campaign_id: i64,
        tick: u64,
        event: &CoreEventKind,
    ) -> Result<i64, CoreError> {
        let payload_json = serde_json::to_string(event)?;
        self.conn.execute(
            "INSERT INTO event_log (campaign_id, tick, kind, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![campaign_id, tick as i64, event.kind_name(), payload_json],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Query append-only `event_log` entries for a campaign starting at `from_tick`.
    pub fn list_event_log(
        &self,
        campaign_id: i64,
        from_tick: u64,
    ) -> Result<Vec<CoreEventRecord>, CoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, campaign_id, tick, payload_json, created_at
             FROM event_log
             WHERE campaign_id = ?1 AND tick >= ?2
             ORDER BY tick ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![campaign_id, from_tick as i64], |row| {
            let tick_i64: i64 = row.get(2)?;
            let payload: String = row.get(3)?;
            let event: CoreEventKind = serde_json::from_str(&payload).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    3,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?;
            Ok(CoreEventRecord {
                id: row.get(0)?,
                campaign_id: row.get(1)?,
                tick: tick_i64.max(0) as u64,
                event,
                created_at: row.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sqlite_schema_migration_sets_user_version_and_persists_event_log() {
        let dir = std::env::temp_dir().join(format!(
            "teyvat_db_migration_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("campaign.sqlite");

        // Simulate legacy v0/v1 database without event_log table
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE campaigns (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    player_name TEXT NOT NULL,
                    uid INTEGER NOT NULL,
                    timeline_major INTEGER NOT NULL,
                    timeline_minor INTEGER NOT NULL,
                    timeline_label TEXT NOT NULL,
                    rules_json TEXT NOT NULL,
                    world_seed INTEGER NOT NULL DEFAULT 0,
                    last_weekly_reset TEXT,
                    created_at TEXT NOT NULL DEFAULT (datetime('now'))
                );",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1u32).unwrap();
        }

        let store = CampaignStore::open(&db_path).unwrap();
        assert_eq!(store.schema_version().unwrap(), CORE_SCHEMA_VERSION);
        let profile = store.create_campaign("Lumine").unwrap();
        store
            .append_event_log(
                profile.id,
                40,
                &CoreEventKind::EntitySpawned {
                    entity_id: 0x0200_1430,
                    entity_kind: "Monster".to_string(),
                    config_id: 429001,
                },
            )
            .unwrap();
        store
            .append_event_log(
                profile.id,
                42,
                &CoreEventKind::DamageApplied {
                    attacker_id: 0x0800_0003,
                    target_id: 0x0200_1430,
                    damage: 25.5,
                    new_hp: 48.6,
                },
            )
            .unwrap();
        let events = store.list_event_log(profile.id, 41).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].tick, 42);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uid_generator_produces_9_digit_unique_uids_and_persists_in_sqlite() {
        let u1 = generate_unique_uid(30_000_000, 0x1234_5678);
        let u2 = generate_unique_uid(30_000_000, 0x8765_4321);
        let u3 = generate_unique_uid(30_000_001, 0x1234_5678);
        for u in [u1, u2, u3] {
            assert!((100_000_000..=999_999_999).contains(&u));
        }
        assert_ne!(u1, u2);
        assert_ne!(u1, u3);

        let dir = std::env::temp_dir().join(format!(
            "teyvat_uid_persist_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("campaign.sqlite");
        let store = CampaignStore::open(&db_path).unwrap();
        let created = store.create_campaign("Lumine").unwrap();
        assert!((100_000_000..=999_999_999).contains(&created.uid));
        let reloaded = store.get_campaign(created.id).unwrap().unwrap();
        assert_eq!(reloaded.uid, created.uid);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
