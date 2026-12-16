use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::CoreError;

#[derive(Debug, Clone, PartialEq)]
pub struct MonsterStats {
    pub monster_id: u32,
    pub level: u32,
    pub max_hp: f32,
    pub atk: f32,
    pub def: f32,
    pub physical_res: f32,
}

#[derive(Debug, Clone)]
struct MonsterBaseConfig {
    hp_base: f32,
    attack_base: f32,
    defense_base: f32,
    physical_sub_hurt: f32,
    hp_curve: String,
    atk_curve: String,
    def_curve: String,
}

#[derive(Debug, Clone, Default)]
pub struct MonsterDatabase {
    monsters: HashMap<u32, MonsterBaseConfig>,
    curves: HashMap<u32, HashMap<String, (String, f32)>>,
    max_curve_level: u32,
    traveler_normal_mvs: Vec<f32>,
}

impl MonsterDatabase {
    pub fn load_from_excel_dir(excel_dir: &Path) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonGrowCurve {
            #[serde(default, rename = "type")]
            prop_type: String,
            #[serde(default)]
            grow_curve: String,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonMonster {
            id: u32,
            #[serde(default)]
            hp_base: f32,
            #[serde(default)]
            attack_base: f32,
            #[serde(default)]
            defense_base: f32,
            #[serde(default)]
            physical_sub_hurt: f32,
            #[serde(default)]
            prop_grow_curves: Vec<JsonGrowCurve>,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonCurveInfo {
            #[serde(default, rename = "type")]
            curve_type: String,
            #[serde(default)]
            arith: String,
            #[serde(default)]
            value: f32,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonCurveLevel {
            level: u32,
            #[serde(default)]
            curve_infos: Vec<JsonCurveInfo>,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonProudSkill {
            #[serde(default)]
            proud_skill_group_id: u32,
            #[serde(default)]
            level: u32,
            #[serde(default)]
            param_list: Vec<f32>,
        }

        let monster_bytes = fs::read(excel_dir.join("MonsterExcelConfigData.json"))?;
        let monster_rows: Vec<JsonMonster> = serde_json::from_slice(&monster_bytes)?;
        let mut monsters = HashMap::with_capacity(monster_rows.len());
        for m in monster_rows {
            let mut hp_curve = "GROW_CURVE_HP".to_string();
            let mut atk_curve = "GROW_CURVE_ATTACK".to_string();
            let mut def_curve = "GROW_CURVE_DEFENSE".to_string();
            for gc in m.prop_grow_curves {
                match gc.prop_type.as_str() {
                    "FIGHT_PROP_BASE_HP" if !gc.grow_curve.is_empty() => hp_curve = gc.grow_curve,
                    "FIGHT_PROP_BASE_ATTACK" if !gc.grow_curve.is_empty() => {
                        atk_curve = gc.grow_curve
                    }
                    "FIGHT_PROP_BASE_DEFENSE" if !gc.grow_curve.is_empty() => {
                        def_curve = gc.grow_curve
                    }
                    _ => {}
                }
            }
            monsters.insert(
                m.id,
                MonsterBaseConfig {
                    hp_base: m.hp_base,
                    attack_base: m.attack_base,
                    defense_base: m.defense_base,
                    physical_sub_hurt: m.physical_sub_hurt,
                    hp_curve,
                    atk_curve,
                    def_curve,
                },
            );
        }

        let curve_bytes = fs::read(excel_dir.join("MonsterCurveExcelConfigData.json"))?;
        let curve_rows: Vec<JsonCurveLevel> = serde_json::from_slice(&curve_bytes)?;
        let mut curves = HashMap::with_capacity(curve_rows.len());
        let mut max_curve_level = 1u32;
        for row in curve_rows {
            max_curve_level = max_curve_level.max(row.level);
            let mut map = HashMap::with_capacity(row.curve_infos.len());
            for info in row.curve_infos {
                map.insert(info.curve_type, (info.arith, info.value));
            }
            curves.insert(row.level, map);
        }

        let mut traveler_normal_mvs = vec![0.44462, 0.43430, 0.52976, 0.58308, 0.70778];
        let proud_path = excel_dir.join("ProudSkillExcelConfigData.json");
        if proud_path.is_file() {
            if let Ok(proud_bytes) = fs::read(proud_path) {
                if let Ok(proud_rows) = serde_json::from_slice::<Vec<JsonProudSkill>>(&proud_bytes)
                {
                    if let Some(row) = proud_rows
                        .into_iter()
                        .find(|p| p.proud_skill_group_id == 731 && p.level == 1)
                    {
                        if row.param_list.len() >= 5 {
                            traveler_normal_mvs = row.param_list[..5].to_vec();
                        }
                    }
                }
            }
        }

        Ok(Self {
            monsters,
            curves,
            max_curve_level,
            traveler_normal_mvs,
        })
    }

    pub fn stats_for(&self, monster_id: u32, level: u32) -> Option<MonsterStats> {
        let base = self.monsters.get(&monster_id)?;
        let clamped_level = level.clamp(1, self.max_curve_level.max(1));
        let curve_map = self.curves.get(&clamped_level);
        let apply = |val: f32, curve_name: &str| -> f32 {
            if let Some((arith, factor)) = curve_map.and_then(|m| m.get(curve_name)) {
                match arith.as_str() {
                    "ARITH_ADD" => val + *factor,
                    _ => val * *factor,
                }
            } else {
                val
            }
        };
        Some(MonsterStats {
            monster_id,
            level: clamped_level,
            max_hp: apply(base.hp_base, &base.hp_curve).max(1.0),
            atk: apply(base.attack_base, &base.atk_curve).max(0.0),
            def: apply(base.defense_base, &base.def_curve).max(0.0),
            physical_res: base.physical_sub_hurt,
        })
    }

    pub fn traveler_normal_mv(&self, hit_index: usize) -> f32 {
        if self.traveler_normal_mvs.is_empty() {
            return 0.44462;
        }
        self.traveler_normal_mvs[hit_index % self.traveler_normal_mvs.len()]
    }
}

/// Official Genshin Impact physical damage formula:
/// `ATQ * MV * (1 + DmgBonus) * CritMult * DefMult * ResMult`
pub fn calculate_physical_damage(
    attacker_atk: f32,
    attacker_level: u32,
    motion_value: f32,
    dmg_bonus: f32,
    crit_dmg: f32,
    is_crit: bool,
    target_level: u32,
    target_physical_res: f32,
) -> f32 {
    let atk_lv = attacker_level.max(1) as f32 + 100.0;
    let tgt_lv = target_level.max(1) as f32 + 100.0;
    let def_mult = atk_lv / (atk_lv + tgt_lv);
    let res_mult = if target_physical_res < 0.0 {
        1.0 - target_physical_res / 2.0
    } else if target_physical_res < 0.75 {
        1.0 - target_physical_res
    } else {
        1.0 / (4.0 * target_physical_res + 1.0)
    };
    let crit_mult = if is_crit { 1.0 + crit_dmg } else { 1.0 };
    (attacker_atk * motion_value * (1.0 + dmg_bonus) * crit_mult * def_mult * res_mult).max(1.0)
}

/// Validates that a player hit never applies self-damage or friendly fire to avatars.
/// Only living Monsters (`0x02...`) or destructible Gadgets (`0x04...`) are valid targets,
/// and blocked elemental skills (`10067`/`10068`) before Statue `[3, 7]` (`!has_anemo`) are rejected.
pub fn is_valid_player_hit_target(
    attacker_entity_id: u32,
    target_entity_id: u32,
    target_alive: bool,
    target_hp: f32,
    last_skill_id: Option<u32>,
    has_anemo: bool,
) -> bool {
    if target_entity_id == 0
        || attacker_entity_id == 0
        || target_entity_id == attacker_entity_id
    {
        return false;
    }
    let prefix = target_entity_id >> 24;
    // Reject any player avatar entity_id (0x01... or 0x08... from (0x01 << 27))
    if prefix == 0x01 || prefix == 0x08 {
        return false;
    }
    // Only Monster (0x02) or destructible Gadget (0x04)
    if prefix != 0x02 && prefix != 0x04 {
        return false;
    }
    if !target_alive || target_hp <= 0.0 {
        return false;
    }
    if !has_anemo && matches!(last_skill_id, Some(10067 | 10068)) {
        return false;
    }
    true
}

/// Single material drop entry from defeating a monster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonsterDropEntry {
    pub item_id: u32,
    pub count: u32,
}

/// Structured combat loot & elemental particle yield on monster defeat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonsterLoot {
    pub mora: u32,
    pub adventure_exp: u32,
    pub particles: u32,
    pub particle_element: crate::Element,
    pub items: Vec<MonsterDropEntry>,
}

/// Resolve structured loot, Mora, Adventure EXP, and elemental particles for `(monster_id, level)`.
pub fn loot_for_monster(monster_id: u32, level: u32) -> MonsterLoot {
    let lv = level.max(1);
    let (particle_element, mat_id) = match monster_id / 10_000 {
        2001 => {
            // Slimes: Hydro (200110xx), Pyro (200112xx), Electro (200105/06xx), Cryo (200108xx), Anemo (200101xx)
            let el = match (monster_id / 100) % 100 {
                12 | 13 => crate::Element::Pyro,
                10 | 11 => crate::Element::Hydro,
                5 | 6 | 7 => crate::Element::Electro,
                8 | 9 => crate::Element::Cryo,
                1 | 2 => crate::Element::Anemo,
                _ => crate::Element::Geo,
            };
            (el, 112002) // Slime Condensate
        }
        2101 => (crate::Element::Pyro, 112005), // Hilichurl -> Damaged Mask
        2102 | 2201 => (crate::Element::Pyro, 112014), // Mitachurl / Abyss -> Heavy Horn
        2401 => (crate::Element::Anemo, 112023), // Ruin Guard -> Chaos Device
        _ => (crate::Element::Anemo, 112002),
    };
    let is_elite = matches!(monster_id / 10_000, 2102 | 2201 | 2401);
    MonsterLoot {
        mora: if is_elite { 120 + lv * 12 } else { 24 + lv * 4 },
        adventure_exp: if is_elite { 25 } else { 10 },
        particles: if is_elite { 3 } else { 2 },
        particle_element,
        items: vec![MonsterDropEntry {
            item_id: mat_id,
            count: if is_elite { 2 } else { 1 },
        }],
    }
}

/// Persist monster loot (`Mora` `202`, `AdventureExp` `102`, and drop materials) to `CampaignStore`
/// and append `CoreEventKind::ItemCollected` entries to `event_log`.
pub fn grant_monster_loot(
    store: &crate::CampaignStore,
    campaign_id: i64,
    loot: &MonsterLoot,
    tick: u64,
) -> Result<(), CoreError> {
    let existing = store.list_inventory_items(campaign_id)?;
    let add_item = |item_id: u32, delta: u32| -> Result<(), CoreError> {
        if delta == 0 {
            return Ok(());
        }
        let existing_rec = existing.iter().find(|i| i.item_id == item_id);
        let cur = existing_rec.map(|i| i.count).unwrap_or(0);
        let guid = existing_rec
            .map(|i| i.guid)
            .unwrap_or_else(|| 10_000_000 + i64::from(item_id));
        store.upsert_inventory_item(
            campaign_id,
            &crate::InventoryItemRecord {
                guid,
                item_id,
                item_type: if item_id == 202 || item_id == 102 {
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
            &crate::CoreEventKind::ItemCollected {
                item_id,
                count: delta,
            },
        )?;
        Ok(())
    };
    add_item(202, loot.mora)?;
    add_item(102, loot.adventure_exp)?;
    for drop in &loot.items {
        add_item(drop.item_id, drop.count)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn loads_hydro_slime_real_stats_and_computes_physical_damage() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let excel_dir = PathBuf::from(home).join(".local/share/teyvat-chronicle/v7.2/resources/ExcelBinOutput");
        if !excel_dir.join("MonsterExcelConfigData.json").is_file() {
            return;
        }
        let db = MonsterDatabase::load_from_excel_dir(&excel_dir).expect("load monster db");
        let slime = db.stats_for(20011001, 2).expect("hydro slime lv2");
        assert!((slime.max_hp - 74.1024).abs() < 0.1, "hp={}", slime.max_hp);
        assert!((slime.def - 510.0).abs() < 0.1, "def={}", slime.def);
        assert!((slime.physical_res - 0.1).abs() < 0.001);

        let mv0 = db.traveler_normal_mv(0);
        assert!((mv0 - 0.44462).abs() < 0.0001);

        let dmg = calculate_physical_damage(
            41.0,
            1,
            mv0,
            0.0,
            0.5,
            false,
            slime.level,
            slime.physical_res,
        );
        // 41 * 0.44462 * (101/203) * 0.9 = ~8.16
        assert!((dmg - 8.163).abs() < 0.1, "dmg={dmg}");
    }
}
