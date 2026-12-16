use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::{
    AvatarActor, AvatarRecord, AvatarSpec, CampaignStore, CombatKit, CoreError, CoreEventKind,
    Element, InventoryItemRecord, RealQuestEngine, Vec3,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerLevelConfig {
    pub level: u32,
    pub exp_required: u32,
    pub reward_id: u32,
    pub unlock_world_level: u32,
}

/// Data-driven Adventure Rank progression table loaded from `PlayerLevelExcelConfigData.json`.
#[derive(Debug, Clone, Default)]
pub struct PlayerLevelTable {
    levels: HashMap<u32, PlayerLevelConfig>,
}

impl PlayerLevelTable {
    pub fn load_from_excel_dir(excel_dir: &Path) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Row {
            level: u32,
            #[serde(default)]
            exp: u32,
            #[serde(default)]
            reward_id: u32,
            #[serde(default)]
            unlock_world_level: u32,
        }
        let bytes = fs::read(excel_dir.join("PlayerLevelExcelConfigData.json"))?;
        let rows: Vec<Row> = serde_json::from_slice(&bytes)?;
        let levels = rows
            .into_iter()
            .map(|r| {
                (
                    r.level,
                    PlayerLevelConfig {
                        level: r.level,
                        exp_required: r.exp,
                        reward_id: r.reward_id,
                        unlock_world_level: r.unlock_world_level,
                    },
                )
            })
            .collect();
        Ok(Self { levels })
    }

    pub fn get(&self, level: u32) -> Option<&PlayerLevelConfig> {
        self.levels.get(&level)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardItem {
    pub item_id: u32,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardEntry {
    pub reward_id: u32,
    pub primogems: u32,
    pub mora: u32,
    pub player_exp: u32,
    pub items: Vec<RewardItem>,
}

/// Data-driven reward table loaded from `RewardExcelConfigData.json`.
#[derive(Debug, Clone, Default)]
pub struct RewardTable {
    rewards: HashMap<u32, RewardEntry>,
}

impl RewardTable {
    pub fn load_from_excel_dir(excel_dir: &Path) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonItem {
            #[serde(default)]
            item_id: u32,
            #[serde(default)]
            item_count: u32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Row {
            reward_id: u32,
            #[serde(default)]
            hcoin: u32,
            #[serde(default)]
            scoin: u32,
            #[serde(default)]
            player_exp: u32,
            #[serde(default)]
            reward_item_list: Vec<JsonItem>,
        }
        let bytes = fs::read(excel_dir.join("RewardExcelConfigData.json"))?;
        let rows: Vec<Row> = serde_json::from_slice(&bytes)?;
        let rewards = rows
            .into_iter()
            .map(|r| {
                let items = r
                    .reward_item_list
                    .into_iter()
                    .filter(|i| i.item_id != 0 && i.item_count > 0)
                    .map(|i| RewardItem {
                        item_id: i.item_id,
                        count: i.item_count,
                    })
                    .collect();
                (
                    r.reward_id,
                    RewardEntry {
                        reward_id: r.reward_id,
                        primogems: r.hcoin,
                        mora: r.scoin,
                        player_exp: r.player_exp,
                        items,
                    },
                )
            })
            .collect();
        Ok(Self { rewards })
    }

    pub fn get(&self, reward_id: u32) -> Option<&RewardEntry> {
        self.rewards.get(&reward_id)
    }
}

/// Adventure Rank state (`AR` level, accumulated `AdvExp`, and `WorldLevel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdventureRankState {
    pub level: u32,
    pub exp: u32,
    pub world_level: u32,
}

impl Default for AdventureRankState {
    fn default() -> Self {
        Self {
            level: 1,
            exp: 0,
            world_level: 0,
        }
    }
}

impl AdventureRankState {
    /// Add Adventure EXP and level up using `PlayerLevelExcelConfigData`, returning unlocked `reward_id`s.
    pub fn grant_exp(&mut self, amount: u32, table: &PlayerLevelTable) -> Vec<u32> {
        self.exp = self.exp.saturating_add(amount);
        let mut unlocked_rewards = Vec::new();
        while self.level < 60 {
            let req = table
                .get(self.level)
                .map(|c| c.exp_required)
                .filter(|&e| e > 0)
                .unwrap_or(u32::MAX);
            if self.exp < req {
                break;
            }
            self.exp -= req;
            self.level += 1;
            if let Some(cfg) = table.get(self.level) {
                if cfg.unlock_world_level > self.world_level {
                    self.world_level = cfg.unlock_world_level;
                }
                if cfg.reward_id != 0 {
                    unlocked_rewards.push(cfg.reward_id);
                }
            }
        }
        unlocked_rewards
    }
}

/// Persist a [`RewardEntry`] (Primogems `201`, Mora `202`, AdvExp `102`, and items) to `CampaignStore`.
pub fn grant_reward_to_store(
    store: &CampaignStore,
    campaign_id: i64,
    reward: &RewardEntry,
    tick: u64,
) -> Result<(), CoreError> {
    let existing = store.list_inventory_items(campaign_id)?;
    let add_item = |item_id: u32, delta: u32| -> Result<(), CoreError> {
        if delta == 0 {
            return Ok(());
        }
        let rec = existing.iter().find(|i| i.item_id == item_id);
        let cur = rec.map(|i| i.count).unwrap_or(0);
        let guid = rec
            .map(|i| i.guid)
            .unwrap_or_else(|| 20_000_000 + i64::from(item_id));
        store.upsert_inventory_item(
            campaign_id,
            &InventoryItemRecord {
                guid,
                item_id,
                item_type: if matches!(item_id, 102 | 201 | 202) {
                    "VIRTUAL".to_string()
                } else {
                    "MATERIAL".to_string()
                },
                count: cur.saturating_add(delta),
                level: 1,
                refinement: 1,
                equipped_avatar_guid: None,
                extra_json: "{}".to_string(),
            },
        )?;
        store.append_event_log(
            campaign_id,
            tick,
            &CoreEventKind::ItemCollected {
                item_id,
                count: delta,
            },
        )?;
        Ok(())
    };
    add_item(201, reward.primogems)?;
    add_item(202, reward.mora)?;
    add_item(102, reward.player_exp)?;
    for it in &reward.items {
        add_item(it.item_id, it.count)?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DungeonConfig {
    pub dungeon_id: u32,
    pub scene_id: u32,
    pub dungeon_type: String,
    pub limit_level: u32,
    pub pass_reward_preview_id: u32,
}

/// Data-driven domain registry loaded from `DungeonExcelConfigData.json`.
#[derive(Debug, Clone, Default)]
pub struct DungeonTable {
    dungeons: HashMap<u32, DungeonConfig>,
}

impl DungeonTable {
    pub fn load_from_excel_dir(excel_dir: &Path) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Row {
            id: u32,
            #[serde(default)]
            scene_id: u32,
            #[serde(default, rename = "type")]
            dungeon_type: String,
            #[serde(default)]
            limit_level: u32,
            #[serde(default, rename = "passRewardPreviewID")]
            pass_reward_preview_id: u32,
        }
        let bytes = fs::read(excel_dir.join("DungeonExcelConfigData.json"))?;
        let rows: Vec<Row> = serde_json::from_slice(&bytes)?;
        let dungeons = rows
            .into_iter()
            .map(|r| {
                (
                    r.id,
                    DungeonConfig {
                        dungeon_id: r.id,
                        scene_id: r.scene_id,
                        dungeon_type: r.dungeon_type,
                        limit_level: r.limit_level.max(1),
                        pass_reward_preview_id: r.pass_reward_preview_id,
                    },
                )
            })
            .collect();
        Ok(Self { dungeons })
    }

    pub fn get(&self, dungeon_id: u32) -> Option<&DungeonConfig> {
        self.dungeons.get(&dungeon_id)
    }
}

/// Runtime state machine for an active Prologue domain run (Temples of the Four Winds / Stormterror).
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveDomainRun {
    pub dungeon_id: u32,
    pub scene_id: u32,
    pub current_wave: u32,
    pub total_waves: u32,
    pub cleared: bool,
    pub return_scene_id: u32,
    pub return_pos: Vec3,
}

impl ActiveDomainRun {
    pub fn enter(
        cfg: &DungeonConfig,
        total_waves: u32,
        return_scene_id: u32,
        return_pos: Vec3,
    ) -> Self {
        Self {
            dungeon_id: cfg.dungeon_id,
            scene_id: cfg.scene_id,
            current_wave: 1,
            total_waves: total_waves.max(1),
            cleared: false,
            return_scene_id,
            return_pos,
        }
    }

    /// Advance one wave/mechanism; returns `true` when the domain is cleared.
    pub fn advance_wave(&mut self) -> bool {
        if self.cleared {
            return true;
        }
        if self.current_wave >= self.total_waves {
            self.cleared = true;
            return true;
        }
        self.current_wave += 1;
        false
    }
}

/// Build the data-driven [`AvatarSpec`] for Mondstadt Prologue companions (Traveler, Amber, Kaeya, Lisa).
pub fn prologue_companion_spec(avatar_id: u32) -> Option<AvatarSpec> {
    match avatar_id {
        10000007 => Some(AvatarSpec {
            avatar_id,
            name: "Traveler".to_string(),
            base_hp: 912.0,
            base_atk: 18.0,
            base_def: 57.0,
            crit_rate: 0.05,
            crit_dmg: 0.50,
            element_mastery: 0.0,
            energy_recharge: 1.0,
            kit: CombatKit {
                element: Element::Anemo,
                normal_mvs: vec![0.44, 0.43, 0.53, 0.58, 0.71],
                normal_icd_tag: 1,
                skill_id: 10067,
                skill_cd_ticks: 100,
                skill_mv: 1.92,
                skill_particles: 3,
                skill_icd_tag: 2,
                burst_id: 10068,
                burst_cost: 60,
                burst_cd_ticks: 300,
                burst_mv: 3.20,
                burst_icd_tag: 3,
            },
        }),
        10000021 => Some(AvatarSpec {
            avatar_id,
            name: "Amber".to_string(),
            base_hp: 793.0,
            base_atk: 19.0,
            base_def: 50.0,
            crit_rate: 0.05,
            crit_dmg: 0.50,
            element_mastery: 0.0,
            energy_recharge: 1.0,
            kit: CombatKit {
                element: Element::Pyro,
                normal_mvs: vec![0.36, 0.36, 0.46, 0.47, 0.59],
                normal_icd_tag: 11,
                skill_id: 10031,
                skill_cd_ticks: 300,
                skill_mv: 1.23,
                skill_particles: 4,
                skill_icd_tag: 12,
                burst_id: 10032,
                burst_cost: 40,
                burst_cd_ticks: 240,
                burst_mv: 2.80,
                burst_icd_tag: 13,
            },
        }),
        10000015 => Some(AvatarSpec {
            avatar_id,
            name: "Kaeya".to_string(),
            base_hp: 976.0,
            base_atk: 19.0,
            base_def: 66.0,
            crit_rate: 0.05,
            crit_dmg: 0.50,
            element_mastery: 0.0,
            energy_recharge: 1.20,
            kit: CombatKit {
                element: Element::Cryo,
                normal_mvs: vec![0.54, 0.52, 0.65, 0.71, 0.88],
                normal_icd_tag: 21,
                skill_id: 10071,
                skill_cd_ticks: 120,
                skill_mv: 1.91,
                skill_particles: 3,
                skill_icd_tag: 22,
                burst_id: 10072,
                burst_cost: 60,
                burst_cd_ticks: 300,
                burst_mv: 3.10,
                burst_icd_tag: 23,
            },
        }),
        10000006 => Some(AvatarSpec {
            avatar_id,
            name: "Lisa".to_string(),
            base_hp: 802.0,
            base_atk: 19.0,
            base_def: 48.0,
            crit_rate: 0.05,
            crit_dmg: 0.50,
            element_mastery: 24.0,
            energy_recharge: 1.0,
            kit: CombatKit {
                element: Element::Electro,
                normal_mvs: vec![0.40, 0.36, 0.43, 0.55],
                normal_icd_tag: 31,
                skill_id: 10041,
                skill_cd_ticks: 20,
                skill_mv: 3.20,
                skill_particles: 4,
                skill_icd_tag: 32,
                burst_id: 10042,
                burst_cost: 80,
                burst_cd_ticks: 400,
                burst_mv: 3.65,
                burst_icd_tag: 33,
            },
        }),
        _ => None,
    }
}

/// Unlock a Prologue companion into `CampaignStore` and build their [`AvatarActor`] from [`AvatarSpec`].
pub fn unlock_companion_in_store(
    store: &CampaignStore,
    campaign_id: i64,
    avatar_id: u32,
    entity_id: u32,
    guid: u64,
) -> Result<Option<AvatarActor>, CoreError> {
    let Some(spec) = prologue_companion_spec(avatar_id) else {
        return Ok(None);
    };
    let actor = AvatarActor::from_spec(&spec, guid, entity_id, 1, avatar_id % 1000);
    store.upsert_avatar(
        campaign_id,
        &AvatarRecord {
            avatar_id,
            level: 1,
            exp: 0,
            ascension: 0,
            constellation: 0,
            hp: actor.hp as u32,
            energy: 0,
            skill_levels_json: "{}".to_string(),
        },
    )?;
    Ok(Some(actor))
}

/// Load all Mondstadt Prologue quests (`350..=399`) present in `BinOutput/Quest/`.
pub fn load_mondstadt_prologue_engine(bin_output_quest_dir: &Path) -> Result<RealQuestEngine, CoreError> {
    let main_ids: Vec<u32> = (350..=399)
        .filter(|id| bin_output_quest_dir.join(format!("{id}.json")).exists())
        .collect();
    RealQuestEngine::load_from_bin_output_dir(bin_output_quest_dir, &main_ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_real_ar_rewards_dungeons_and_simulates_mondstadt_prologue_acts() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let res_dir = Path::new(&home).join(".local/share/teyvat-chronicle/v7.2/resources");
        let excel_dir = res_dir.join("ExcelBinOutput");
        let quest_dir = res_dir.join("BinOutput/Quest");
        if !excel_dir.join("PlayerLevelExcelConfigData.json").exists() {
            return;
        }

        let levels = PlayerLevelTable::load_from_excel_dir(&excel_dir).expect("levels");
        let rewards = RewardTable::load_from_excel_dir(&excel_dir).expect("rewards");
        let dungeons = DungeonTable::load_from_excel_dir(&excel_dir).expect("dungeons");
        let engine = load_mondstadt_prologue_engine(&quest_dir).expect("prologue quests");
        assert!(engine.subs.len() >= 20);

        // AR progression: 1000 AdvExp levels up AR 1 -> AR 3 and grants AR2 reward
        let mut ar = AdventureRankState::default();
        let unlocked = ar.grant_exp(1000, &levels);
        assert_eq!(ar.level, 3);
        assert!(!unlocked.is_empty());

        let db_path = std::env::temp_dir().join("teyvat_test_prologue_phase2.db");
        let _ = fs::remove_file(&db_path);
        let store = CampaignStore::open(&db_path).expect("db");
        let profile = store.create_campaign("MondstadtHero").expect("campaign");
        for rid in unlocked {
            if let Some(rw) = rewards.get(rid) {
                grant_reward_to_store(&store, profile.id, rw, 10).expect("grant reward");
            }
        }

        // Prologue Domain run (e.g., Dungeon 4 in scene 20007)
        let dg = dungeons.get(4).expect("dungeon 4");
        let mut run = ActiveDomainRun::enter(dg, 2, 3, Vec3::new(2250.0, 210.0, -900.0));
        assert!(!run.advance_wave()); // wave 1 -> 2
        assert!(run.advance_wave());  // wave 2 -> cleared!
        assert!(run.cleared);

        // Unlock Amber (10000021), Kaeya (10000015), Lisa (10000006)
        for (idx, aid) in [10000021u32, 10000015, 10000006].into_iter().enumerate() {
            let actor = unlock_companion_in_store(
                &store,
                profile.id,
                aid,
                0x0100_0010 + idx as u32,
                100 + idx as u64,
            )
            .expect("unlock")
            .expect("spec exists");
            assert!(actor.max_hp > 700.0);
        }
        let avatars = store.list_avatars(profile.id).expect("avatars");
        assert_eq!(avatars.len(), 3);
    }
}
