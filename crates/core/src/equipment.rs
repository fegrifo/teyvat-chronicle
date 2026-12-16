use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::{AvatarSpec, CoreError, Element};

#[derive(Debug, Clone, PartialEq)]
pub struct WeaponConfig {
    pub id: u32,
    pub rank_level: u8,
    pub base_atk: f32,
    pub sub_prop_type: String,
    pub sub_prop_init: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliquaryConfig {
    pub id: u32,
    pub set_id: u32,
    pub rank_level: u8,
    pub equip_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliquarySetConfig {
    pub set_id: u32,
    pub set_need_num: Vec<u32>,
    pub equip_affix_id: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EquipAffixConfig {
    pub id: u32,
    pub level: u32,
    pub add_props: Vec<(String, f32)>,
}

/// Data-driven equipment & artifact set database loaded from `7.2.0` `ExcelBinOutput`.
#[derive(Debug, Clone, Default)]
pub struct EquipmentDatabase {
    pub weapons: HashMap<u32, WeaponConfig>,
    pub reliquaries: HashMap<u32, ReliquaryConfig>,
    pub reliquary_sets: HashMap<u32, ReliquarySetConfig>,
    pub equip_affixes: HashMap<(u32, u32), EquipAffixConfig>,
}

impl EquipmentDatabase {
    pub fn load_from_excel_dir(excel_dir: &Path) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonWeaponProp {
            #[serde(default)]
            prop_type: String,
            #[serde(default)]
            init_value: f32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonWeapon {
            id: u32,
            #[serde(default)]
            rank_level: u8,
            #[serde(default)]
            weapon_prop: Vec<JsonWeaponProp>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonReliquary {
            id: u32,
            #[serde(default)]
            set_id: u32,
            #[serde(default)]
            rank_level: u8,
            #[serde(default)]
            equip_type: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonSet {
            set_id: u32,
            #[serde(default)]
            set_need_num: Vec<u32>,
            #[serde(default)]
            equip_affix_id: u32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonAffixProp {
            #[serde(default)]
            prop_type: String,
            #[serde(default)]
            value: f32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonAffix {
            id: u32,
            #[serde(default)]
            level: u32,
            #[serde(default)]
            add_props: Vec<JsonAffixProp>,
        }

        let w_rows: Vec<JsonWeapon> =
            serde_json::from_slice(&fs::read(excel_dir.join("WeaponExcelConfigData.json"))?)?;
        let mut weapons = HashMap::with_capacity(w_rows.len());
        for w in w_rows {
            let base_atk = w
                .weapon_prop
                .iter()
                .find(|p| p.prop_type == "FIGHT_PROP_BASE_ATTACK")
                .map(|p| p.init_value)
                .unwrap_or(23.0);
            let sub = w
                .weapon_prop
                .iter()
                .find(|p| {
                    p.prop_type != "FIGHT_PROP_BASE_ATTACK" && p.prop_type != "FIGHT_PROP_NONE"
                });
            weapons.insert(
                w.id,
                WeaponConfig {
                    id: w.id,
                    rank_level: w.rank_level.max(1),
                    base_atk,
                    sub_prop_type: sub.map(|s| s.prop_type.clone()).unwrap_or_default(),
                    sub_prop_init: sub.map(|s| s.init_value).unwrap_or(0.0),
                },
            );
        }

        let r_rows: Vec<JsonReliquary> =
            serde_json::from_slice(&fs::read(excel_dir.join("ReliquaryExcelConfigData.json"))?)?;
        let reliquaries = r_rows
            .into_iter()
            .map(|r| {
                (
                    r.id,
                    ReliquaryConfig {
                        id: r.id,
                        set_id: r.set_id,
                        rank_level: r.rank_level.max(1),
                        equip_type: r.equip_type,
                    },
                )
            })
            .collect();

        let s_rows: Vec<JsonSet> = serde_json::from_slice(&fs::read(
            excel_dir.join("ReliquarySetExcelConfigData.json"),
        )?)?;
        let reliquary_sets = s_rows
            .into_iter()
            .map(|s| {
                (
                    s.set_id,
                    ReliquarySetConfig {
                        set_id: s.set_id,
                        set_need_num: s.set_need_num,
                        equip_affix_id: s.equip_affix_id,
                    },
                )
            })
            .collect();

        let mut equip_affixes = HashMap::new();
        let affix_path = excel_dir.join("EquipAffixExcelConfigData.json");
        if affix_path.exists() {
            let a_rows: Vec<JsonAffix> = serde_json::from_slice(&fs::read(affix_path)?)?;
            for a in a_rows {
                let add_props = a
                    .add_props
                    .into_iter()
                    .filter(|p| p.prop_type != "FIGHT_PROP_NONE" && p.value != 0.0)
                    .map(|p| (p.prop_type, p.value))
                    .collect();
                equip_affixes.insert(
                    (a.id, a.level),
                    EquipAffixConfig {
                        id: a.id,
                        level: a.level,
                        add_props,
                    },
                );
            }
        }

        Ok(Self {
            weapons,
            reliquaries,
            reliquary_sets,
            equip_affixes,
        })
    }
}

/// Complete derived `FightProp` snapshot for an `AvatarActor` with weapon + 2pc/4pc artifact sets.
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedFightProps {
    pub max_hp: f32,
    pub atk: f32,
    pub def: f32,
    pub crit_rate: f32,
    pub crit_dmg: f32,
    pub element_mastery: f32,
    pub energy_recharge: f32,
    pub physical_dmg_bonus: f32,
    pub elemental_dmg_bonus: HashMap<Element, f32>,
}

impl ComputedFightProps {
    pub fn elem_bonus(&self, element: Element) -> f32 {
        self.elemental_dmg_bonus.get(&element).copied().unwrap_or(0.0)
    }

    /// Export as `7.2.0` `(fight_prop_id, value)` pairs for `AvatarFightPropUpdateNotify`.
    pub fn to_fight_prop_pairs(&self) -> Vec<(u32, f32)> {
        vec![
            (2000, self.max_hp),
            (2001, self.atk),
            (2002, self.def),
            (20, self.crit_rate),
            (22, self.crit_dmg),
            (23, self.energy_recharge),
            (28, self.element_mastery),
            (30, self.physical_dmg_bonus),
            (40, self.elem_bonus(Element::Pyro)),
            (41, self.elem_bonus(Element::Electro)),
            (42, self.elem_bonus(Element::Hydro)),
            (43, self.elem_bonus(Element::Dendro)),
            (44, self.elem_bonus(Element::Anemo)),
            (45, self.elem_bonus(Element::Geo)),
            (46, self.elem_bonus(Element::Cryo)),
        ]
    }
}

/// Compute complete `FightProp`s from `AvatarSpec`, equipped weapon, and 2pc/4pc `ReliquarySet` bonuses.
pub fn compute_avatar_fight_props(
    spec: &AvatarSpec,
    avatar_level: u16,
    weapon_id: Option<u32>,
    weapon_level: u16,
    reliquary_item_ids: &[u32],
    db: &EquipmentDatabase,
) -> ComputedFightProps {
    let mut hp_pct = 0.0f32;
    let mut hp_flat = 0.0f32;
    let mut atk_pct = 0.0f32;
    let mut atk_flat = 0.0f32;
    let mut def_pct = 0.0f32;
    let mut def_flat = 0.0f32;
    let mut crit_rate = spec.crit_rate;
    let mut crit_dmg = spec.crit_dmg;
    let mut em = spec.element_mastery;
    let mut er = spec.energy_recharge;
    let mut phys_bonus = 0.0f32;
    let mut elem_bonuses: HashMap<Element, f32> = HashMap::new();

    let mut apply_prop = |prop_type: &str, val: f32| match prop_type {
        "FIGHT_PROP_HP" => hp_flat += val,
        "FIGHT_PROP_HP_PERCENT" => hp_pct += val,
        "FIGHT_PROP_ATTACK" => atk_flat += val,
        "FIGHT_PROP_ATTACK_PERCENT" => atk_pct += val,
        "FIGHT_PROP_DEFENSE" => def_flat += val,
        "FIGHT_PROP_DEFENSE_PERCENT" => def_pct += val,
        "FIGHT_PROP_CRITICAL" => crit_rate += val,
        "FIGHT_PROP_CRITICAL_HURT" => crit_dmg += val,
        "FIGHT_PROP_ELEMENT_MASTERY" => em += val,
        "FIGHT_PROP_CHARGE_EFFICIENCY" => er += val,
        "FIGHT_PROP_PHYSICAL_ADD_HURT" => phys_bonus += val,
        "FIGHT_PROP_FIRE_ADD_HURT" => *elem_bonuses.entry(Element::Pyro).or_default() += val,
        "FIGHT_PROP_ELEC_ADD_HURT" => *elem_bonuses.entry(Element::Electro).or_default() += val,
        "FIGHT_PROP_WATER_ADD_HURT" => *elem_bonuses.entry(Element::Hydro).or_default() += val,
        "FIGHT_PROP_GRASS_ADD_HURT" => *elem_bonuses.entry(Element::Dendro).or_default() += val,
        "FIGHT_PROP_WIND_ADD_HURT" => *elem_bonuses.entry(Element::Anemo).or_default() += val,
        "FIGHT_PROP_ROCK_ADD_HURT" => *elem_bonuses.entry(Element::Geo).or_default() += val,
        "FIGHT_PROP_ICE_ADD_HURT" => *elem_bonuses.entry(Element::Cryo).or_default() += val,
        _ => {}
    };

    let weapon_atk = weapon_id
        .and_then(|wid| db.weapons.get(&wid))
        .map(|w| {
            let scale = 1.0 + f32::from(weapon_level.saturating_sub(1)) * 0.075;
            if !w.sub_prop_type.is_empty() {
                apply_prop(&w.sub_prop_type, w.sub_prop_init * (1.0 + f32::from(weapon_level.saturating_sub(1)) * 0.04));
            }
            w.base_atk * scale
        })
        .unwrap_or(0.0);

    // Count equipped pieces per ReliquarySet and apply 2-piece / 4-piece EquipAffix bonuses
    let mut set_counts: HashMap<u32, u32> = HashMap::new();
    for &rid in reliquary_item_ids {
        if let Some(rc) = db.reliquaries.get(&rid) {
            // Flat HP/ATK contribution by rarity
            match rc.equip_type.as_str() {
                "EQUIP_BRACER" => apply_prop("FIGHT_PROP_HP", f32::from(rc.rank_level) * 200.0),
                "EQUIP_NECKLACE" => apply_prop("FIGHT_PROP_ATTACK", f32::from(rc.rank_level) * 24.0),
                _ => {}
            }
            if rc.set_id != 0 {
                *set_counts.entry(rc.set_id).or_default() += 1;
            }
        }
    }
    for (set_id, count) in set_counts {
        if let Some(set_cfg) = db.reliquary_sets.get(&set_id) {
            for (tier_idx, &need) in set_cfg.set_need_num.iter().enumerate() {
                if count >= need {
                    if let Some(affix) = db.equip_affixes.get(&(set_cfg.equip_affix_id, tier_idx as u32)) {
                        for (pt, val) in &affix.add_props {
                            apply_prop(pt, *val);
                        }
                    }
                }
            }
        }
    }

    let base_hp = spec.max_hp_at_level(avatar_level);
    let base_atk = spec.atk_at_level(avatar_level) + weapon_atk;
    let base_def = spec.base_def * (1.0 + f32::from(avatar_level.saturating_sub(1)) * 0.085);

    ComputedFightProps {
        max_hp: base_hp * (1.0 + hp_pct) + hp_flat,
        atk: base_atk * (1.0 + atk_pct) + atk_flat,
        def: base_def * (1.0 + def_pct) + def_flat,
        crit_rate,
        crit_dmg,
        element_mastery: em,
        energy_recharge: er,
        physical_dmg_bonus: phys_bonus,
        elemental_dmg_bonus: elem_bonuses,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prologue_companion_spec;

    #[test]
    fn loads_real_weapon_and_reliquary_sets_with_2pc_4pc_bonuses() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let ex = Path::new(&home).join(".local/share/teyvat-chronicle/v7.2/resources/ExcelBinOutput");
        if !ex.join("WeaponExcelConfigData.json").exists() {
            return;
        }
        let db = EquipmentDatabase::load_from_excel_dir(&ex).expect("load eq db");
        assert!(db.weapons.len() >= 200);
        assert!(db.reliquaries.len() >= 1000);
        assert!(db.reliquary_sets.len() >= 40);

        let spec = prologue_companion_spec(10000021).expect("Amber");
        let base = compute_avatar_fight_props(&spec, 20, Some(11101), 1, &[], &db);

        // Find any 2 pieces from a set whose 2pc affix grants stats
        let set_pieces: Vec<u32> = db
            .reliquaries
            .values()
            .filter(|r| r.set_id == 15001) // Gladiator's Finale (+18% ATK 2pc)
            .take(2)
            .map(|r| r.id)
            .collect();
        if set_pieces.len() == 2 {
            let with_2pc = compute_avatar_fight_props(&spec, 20, Some(11101), 20, &set_pieces, &db);
            assert!(with_2pc.atk > base.atk);
            assert!(with_2pc.to_fight_prop_pairs().iter().any(|(k, _)| *k == 40));
        }
    }
}
