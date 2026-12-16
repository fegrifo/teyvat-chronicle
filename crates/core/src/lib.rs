pub mod actors;
pub mod avatar_spec;
pub mod combat;
pub mod coop;
pub mod db;
pub mod elements;
pub mod equipment;
pub mod events;
pub mod gacha;
pub mod lua_runtime;
pub mod object_world;
pub mod progression;
pub mod prologue_campaign;
pub mod quest_orchestrator;
pub mod resources;
pub mod save_dat;
pub mod scene_scripts;
pub mod timeline;
pub mod weekly_reset;
pub mod world;
pub mod world_importer;
pub mod zone_danger;

pub use actors::{
    AvatarActor, AvatarDamageResult, FixedTickClock, GadgetActor, GadgetInteractOutcome,
    MonsterActor, MonsterDamageResult, SpawnedWorldEntity, WorldSession, FIXED_DT_MS,
    FIXED_DT_SECS,
};
pub use avatar_spec::{AvatarSpec, CombatKit};
pub use combat::{
    calculate_physical_damage, grant_monster_loot, is_valid_player_hit_target, loot_for_monster,
    MonsterDatabase, MonsterDropEntry, MonsterLoot, MonsterStats,
};
pub use coop::{CoopSession, MAX_COOP_PLAYERS};
pub use db::{
    generate_local_uid, generate_unique_uid, AvatarRecord, CampaignStore, CoreEventKind,
    CoreEventRecord, GachaHistoryRecord, InventoryItemRecord, QuestRecord, WorldStateRecord,
    CORE_SCHEMA_VERSION,
};
pub use elements::{
    apply_element_to_aura, apply_element_to_aura_set, AuraSet, DendroCore, Element, ElementalAura,
    ElementalReaction, IcdTracker, NightsoulState, ReactionContext, ReactionOutcome,
    ReactionRegistry, ReactionRule,
};
pub use equipment::{
    compute_avatar_fight_props, ComputedFightProps, EquipAffixConfig, EquipmentDatabase,
    ReliquaryConfig, ReliquarySetConfig, WeaponConfig,
};
pub use events::{events_for_phase, HistoricalEvent};
pub use gacha::{
    active_banners_for_phase, claim_standard_5_star_selector, execute_banner_ten_pull,
    execute_gacha_pull, BannerKind, ChronologicalBanner, FullGachaState, GachaPityState,
    GachaPoolConfig, GachaPullResult, STANDARD_5_STAR_SELECTOR_POOL,
};
pub use lua_runtime::{
    event_type, GroupRuntimeSnapshot, LuaEventData, SceneGroupInstance, SceneLuaManager,
    WorldCommand,
};
pub use object_world::{
    classify_chest_gadget, is_chest_available, ObjectWorld, PlayerRuntimeObject, SceneGrid, Vec3,
    WorldObject, WorldObjectKind, CHEST_RESPAWN_TWO_DAYS_SECS,
};
pub use progression::{upgrade_avatar, upgrade_avatar_talent, upgrade_weapon};
pub use prologue_campaign::{
    grant_reward_to_store, load_mondstadt_prologue_engine, prologue_companion_spec,
    unlock_companion_in_store, ActiveDomainRun, AdventureRankState, DungeonConfig, DungeonTable,
    PlayerLevelConfig, PlayerLevelTable, RewardEntry, RewardItem, RewardTable,
};
pub use quest_orchestrator::{
    QuestCondRule, QuestEngineTickResult, QuestEventInput, QuestEventTrigger, QuestFinishEffect,
    QuestOrchestrator, QuestStageStatus, RealQuestEngine, RealSubQuest,
};
pub use resources::{ResourceIndex, ResourceIndexSummary};
pub use save_dat::{export_campaign_dat, import_campaign_dat, CampaignSnapshot};
pub use scene_scripts::{
    load_scene_groups_from_dir, parse_group_lua, GroupGadgetSpawn, GroupMonsterSpawn,
    SceneGroupSpawns,
};
pub use timeline::Region;
pub use world_importer::{
    apply_anemoculus_offering, extract_lua_group_regions, fauna_drop_for_monster,
    import_scene_world_into_store, is_anemoculus_gadget, GatherTable, LuaRegionDef,
    ScenePointEntry, ScenePointRegistry, WorldImportSummary,
};
pub use weekly_reset::{
    instant_reset_boss_with_primogems, run_weekly_reset, RespawnTier, WeeklyResetSummary,
    WEEKLY_BOSS_INSTANT_RESET_PRIMOGEMS,
};
pub use world::{claim_farm_reward, open_chest, skip_active_quest, RewardClaimResult};
pub use zone_danger::{compute_group_danger_level, ZoneOverride};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by the core campaign engine and SQLite persistence layer.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("campaign {0} not found")]
    CampaignNotFound(i64),
    #[error("invalid .dat file: {0}")]
    InvalidDat(String),
}

/// Historical patch era simulated by a campaign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelinePhase {
    pub major: u16,
    pub minor: u16,
    pub label: String,
}

impl TimelinePhase {
    /// Initial launch era (1.0 — Mondstadt & Liyue).
    pub fn launch_1_0() -> Self {
        Self {
            major: 1,
            minor: 0,
            label: "1.0-launch".to_string(),
        }
    }
}

/// Core campaign gameplay rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameRules {
    /// Remove resin cost for farming domains and bosses.
    pub free_resin: bool,
    /// Reset chests, world/weekly bosses, and endgame rewards weekly.
    pub weekly_reset: bool,
    /// Allow local LAN co-op connections.
    pub lan_coop_enabled: bool,
    /// Allow co-op guests to unlock statues, open shared chests, and enter domains/events.
    #[serde(default = "default_true")]
    pub coop_shared_progression: bool,
    /// Allow instant skip of the currently active dialogue/sub-quest via hotkey (`F9` / `/skip`).
    #[serde(default = "default_true")]
    pub allow_dialogue_skip_hotkey: bool,
    /// Permanent project invariant: Miliastra is never enabled or required.
    pub allow_miliastra: bool,
}

fn default_true() -> bool {
    true
}

impl Default for GameRules {
    fn default() -> Self {
        Self {
            free_resin: true,
            weekly_reset: true,
            lan_coop_enabled: true,
            coop_shared_progression: true,
            allow_dialogue_skip_hotkey: true,
            allow_miliastra: false,
        }
    }
}

/// Local player campaign metadata stored in SQLite WAL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CampaignProfile {
    pub id: i64,
    pub uid: u64,
    pub player_name: String,
    pub phase: TimelinePhase,
    pub rules: GameRules,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn creates_saves_exports_and_reimports_campaign_dat() {
        let tmp_dir = std::env::temp_dir().join("teyvat_phase0_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).expect("create temp dir");

        let db_path = tmp_dir.join("campaigns.db");
        let dat_path = tmp_dir.join("traveler.dat");

        let store = CampaignStore::open(&db_path).expect("open sqlite wal");
        let created = store.create_campaign("Traveler").expect("create campaign");
        assert!(!created.rules.allow_miliastra);

        store
            .upsert_avatar(
                created.id,
                &AvatarRecord {
                    avatar_id: 10000005,
                    level: 20,
                    exp: 1200,
                    ascension: 1,
                    constellation: 0,
                    hp: 3200,
                    energy: 60,
                    skill_levels_json: "{}".to_string(),
                },
            )
            .expect("upsert avatar");

        store
            .upsert_inventory_item(
                created.id,
                &InventoryItemRecord {
                    guid: 1,
                    item_id: 11101,
                    item_type: "WEAPON".to_string(),
                    count: 1,
                    level: 20,
                    refinement: 1,
                    equipped_avatar_guid: None,
                    extra_json: "{}".to_string(),
                },
            )
            .expect("upsert item");

        store
            .upsert_world_state(
                created.id,
                &WorldStateRecord {
                    scene_id: 3,
                    group_id: 133001001,
                    config_id: 1001,
                    state_kind: "chest".to_string(),
                    opened_at: Some("2026-11-28T18:00:00Z".to_string()),
                    respawn_at: None,
                },
            )
            .expect("upsert world state");

        store
            .record_gacha_pull(created.id, 301, 10000022, 5, 1, 76)
            .expect("record gacha");

        export_campaign_dat(&store, created.id, &dat_path).expect("export dat");
        drop(store);
        let _ = fs::remove_file(&db_path);

        let restored_store = CampaignStore::open(&db_path).expect("reopen fresh sqlite");
        let imported_id = import_campaign_dat(&restored_store, &dat_path).expect("import dat");

        let imported = restored_store
            .get_campaign(imported_id)
            .expect("get imported")
            .expect("campaign exists");
        assert_eq!(imported.player_name, "Traveler");
        assert_eq!(
            restored_store
                .list_avatars(imported_id)
                .expect("avatars")
                .len(),
            1
        );
        assert_eq!(
            restored_store
                .list_inventory_items(imported_id)
                .expect("items")
                .len(),
            1
        );
        assert_eq!(
            restored_store
                .list_world_states(imported_id)
                .expect("world")
                .len(),
            1
        );
        assert_eq!(
            restored_store
                .list_gacha_history(imported_id)
                .expect("gacha")
                .len(),
            1
        );

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn indexes_local_excel_json_tables() {
        let tmp_dir = std::env::temp_dir().join("teyvat_resource_index_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        let excel_dir = tmp_dir.join("ExcelBinOutput");
        fs::create_dir_all(&excel_dir).expect("create excel dir");

        fs::write(
            excel_dir.join("AvatarExcelConfigData.json"),
            r#"[{"id": 10000005, "qualityType": "QUALITY_ORANGE"}]"#,
        )
        .expect("write avatar json");
        fs::write(
            excel_dir.join("QuestExcelConfigData.json"),
            r#"[{"subId": 35101, "mainId": 351}]"#,
        )
        .expect("write quest json");

        let mut index = ResourceIndex::open(tmp_dir.join("index.db")).expect("open index");
        let summary = index.index_from_dir(&tmp_dir).expect("index dir");
        assert_eq!(summary.tables_indexed, 2);
        assert_eq!(summary.total_entries, 2);

        let avatar = index
            .get_entry("avatar", 10000005)
            .expect("query avatar")
            .expect("avatar found");
        assert_eq!(avatar["qualityType"], "QUALITY_ORANGE");

        let quest = index
            .get_entry("quest", 35101)
            .expect("query quest")
            .expect("quest found");
        assert_eq!(quest["mainId"], 351);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn enforces_timeline_gacha_free_resin_weekly_reset_and_events() {
        let tmp_dir = std::env::temp_dir().join("teyvat_gameplay_rules_test");
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).expect("create temp dir");

        let store = CampaignStore::open(tmp_dir.join("campaigns.db")).expect("open db");
        let campaign = store.create_campaign("Aether").expect("create campaign");

        // 1.0 launch unlocks Mondstadt/Liyue, but locks Dragonspine/Inazuma/Fontaine
        assert!(campaign.phase.is_region_unlocked(Region::Mondstadt));
        assert!(!campaign.phase.is_region_unlocked(Region::Dragonspine));
        assert!(!campaign.phase.is_region_unlocked(Region::Fontaine));
        assert!(!campaign.phase.is_scene_unlocked(5));

        // Chronological 1.0 banner + hard pity guarantee within 90 pulls
        let banners = active_banners_for_phase(&campaign.phase);
        assert_eq!(banners.len(), 1);
        assert_eq!(banners[0].featured_5_star, 10000022);

        let mut pity = GachaPityState::with_seed(42);
        let mut got_five_star = false;
        for _ in 0..90 {
            let pull =
                execute_gacha_pull(&store, campaign.id, &banners[0], &mut pity).expect("pull");
            if pull.rarity == 5 {
                got_five_star = true;
            }
        }
        assert!(got_five_star);
        assert_eq!(
            store
                .list_gacha_history(campaign.id)
                .expect("history")
                .len(),
            90
        );

        // Free resin reward claim
        let claim = claim_farm_reward(&store, campaign.id, 40, 104001, 2).expect("claim");
        assert_eq!(claim.resin_spent, 0);

        // Open chest and verify weekly reset reopens it
        open_chest(&store, campaign.id, 3, 133001001, 77, 102, 5, "2026-11-28T18:00:00Z")
            .expect("open chest");
        let reset = run_weekly_reset(&store, campaign.id).expect("weekly reset");
        assert_eq!(reset.objects_reset, 1);
        let ws = store.list_world_states(campaign.id).expect("world states");
        assert!(ws[0].opened_at.is_none());

        // Historical events for 1.1
        let phase_1_1 = TimelinePhase::new(1, 1, "1.1-unreconciled-stars");
        let evs = events_for_phase(&phase_1_1);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].title, "Unreconciled Stars");

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn computes_dynamic_zone_danger_levels_with_overrides() {
        // Near Mondstadt city with no chests/elites -> low level
        let near_city = compute_group_danger_level(2270.0, -810.0, 0, 0, None, &[]);
        assert!(near_city <= 10, "expected low level near city, got {near_city}");

        // Remote ruin far from all cities with many chests + elites -> high level (95+)
        let remote_ruin = compute_group_danger_level(0.0, -3500.0, 6, 5, None, &[]);
        assert!(
            remote_ruin >= 95,
            "expected high level for remote ruin, got {remote_ruin}"
        );

        // Manual override pushes a specific decimated domain/ruin to 105+
        let overrides = vec![ZoneOverride::Circle {
            label: "Decimated Ruin".to_string(),
            x: 1500.0,
            z: -1500.0,
            radius: 300.0,
            min_level: 105,
            max_level: 115,
        }];
        let overridden = compute_group_danger_level(1550.0, -1480.0, 2, 1, None, &overrides);
        assert!((105..=115).contains(&overridden));
    }

    #[test]
    fn parses_lua_group_script_applies_danger_and_manages_coop_session() {
        let sample_lua = r#"
local base_info = {
	group_id = 133001999
}
monsters = {
	{ config_id = 1001, monster_id = 24010101, pos = { x = 0.0, y = 200.0, z = -3500.0 }, rot = { x = 0.0, y = 0.0, z = 0.0 }, level = 1 }
}
gadgets = {
	{ config_id = 2001, gadget_id = 70211121, pos = { x = 5.0, y = 200.0, z = -3505.0 }, rot = { x = 0.0, y = 0.0, z = 0.0 }, level = 1 }
}
"#;
        let mut spawns = parse_group_lua(sample_lua);
        assert_eq!(spawns.group_id, 133001999);
        assert_eq!(spawns.monsters.len(), 1);
        assert_eq!(spawns.gadgets.len(), 1);

        let level = spawns.apply_dynamic_zone_danger(&[]);
        assert!(level >= 70, "expected high danger level, got {level}");
        assert_eq!(spawns.monsters[0].level, level);

        assert_eq!(RespawnTier::SimpleChest.hours(), 48);
        assert_eq!(RespawnTier::AdvancedChest.hours(), 120);
        assert_eq!(RespawnTier::WeeklyBoss.hours(), 48);
        assert_eq!(RespawnTier::EndgameCycle.hours(), 168);
        assert_eq!(WEEKLY_BOSS_INSTANT_RESET_PRIMOGEMS, 60);

        let rules = GameRules::default();
        let mut coop = CoopSession::new(100_000_001);
        assert!(coop.join_guest(100_000_002, &rules));
        assert!(coop.join_guest(100_000_003, &rules));
        assert!(coop.join_guest(100_000_004, &rules));
        assert!(!coop.join_guest(100_000_005, &rules)); // 4-player cap
        assert!(coop.can_progress_world(100_000_002, &rules));

        // Quest skip hotkey
        let tmp_db = std::env::temp_dir().join("teyvat_skip_quest_test.db");
        let _ = fs::remove_file(&tmp_db);
        let store = CampaignStore::open(&tmp_db).expect("open db");
        let c = store.create_campaign("Traveler").expect("create campaign");
        store
            .upsert_quest(
                c.id,
                &QuestRecord {
                    quest_id: 35101,
                    main_quest_id: 351,
                    state: 2, // active
                    progress_json: "{}".to_string(),
                },
            )
            .expect("upsert quest");
        let skipped = skip_active_quest(&store, c.id).expect("skip active quest");
        assert_eq!(skipped, Some(35101));
        assert_eq!(store.list_quests(c.id).unwrap()[0].state, 3);

        // Avatar and weapon progression
        store
            .upsert_avatar(
                c.id,
                &AvatarRecord {
                    avatar_id: 10000005,
                    level: 1,
                    exp: 0,
                    ascension: 0,
                    constellation: 0,
                    hp: 1000,
                    energy: 0,
                    skill_levels_json: "{}".to_string(),
                },
            )
            .expect("insert avatar");
        let av = upgrade_avatar(&store, c.id, 10000005, 30, true)
            .expect("upgrade avatar")
            .expect("avatar present");
        assert_eq!(av.ascension, 1);
        assert_eq!(av.level, 31);

        store
            .upsert_inventory_item(
                c.id,
                &InventoryItemRecord {
                    guid: 99,
                    item_id: 11413,
                    item_type: "WEAPON".to_string(),
                    count: 1,
                    level: 1,
                    refinement: 1,
                    equipped_avatar_guid: None,
                    extra_json: "{}".to_string(),
                },
            )
            .expect("insert weapon");
        let wp = upgrade_weapon(&store, c.id, 99, 19, true)
            .expect("upgrade weapon")
            .expect("weapon present");
        assert_eq!(wp.level, 20);
        assert_eq!(wp.refinement, 2);

        let _ = fs::remove_file(&tmp_db);
    }
}
