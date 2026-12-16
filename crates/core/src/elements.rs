use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Elemental types in Teyvat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Element {
    Pyro,
    Hydro,
    Electro,
    Cryo,
    Anemo,
    Geo,
    Dendro,
}

impl Element {
    /// Corresponding `(FIGHT_PROP_MAX_*_ENERGY, FIGHT_PROP_CUR_*_ENERGY)` IDs in `7.2.0`.
    pub fn energy_prop_ids(self) -> (u32, u32) {
        match self {
            Element::Pyro => (70, 1000),
            Element::Electro => (71, 1001),
            Element::Hydro => (72, 1002),
            Element::Dendro => (73, 1003),
            Element::Anemo => (74, 1004),
            Element::Geo => (75, 1005),
            Element::Cryo => (76, 1006),
        }
    }
}

/// Active elemental aura with EGT decay (`1U=190`, `2U=240`, `4U=340` ticks at `20 Hz`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalAura {
    pub element: Element,
    pub gauge: f32,
    pub decay_per_tick: f32,
}

impl ElementalAura {
    pub fn new(element: Element, gauge: f32) -> Self {
        let g = gauge.max(0.0);
        // EGT standard durations at 20 Hz: 1U=9.5s(190t), 2U=12s(240t), 4U=17s(340t)
        let ticks = if g >= 3.5 {
            340.0
        } else if g >= 1.8 {
            240.0
        } else {
            190.0
        };
        Self {
            element,
            gauge: g,
            decay_per_tick: (g / ticks).max(1.0 / 340.0),
        }
    }

    /// Advance aura decay by 1 fixed tick (`50 ms`); returns `true` if still active.
    pub fn tick_decay(&mut self) -> bool {
        self.gauge = (self.gauge - self.decay_per_tick).max(0.0);
        self.gauge > 0.0
    }
}

/// Coexisting aura container supporting Quicken, Frozen + underlying aura, and Burning.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuraSet {
    pub primary: Option<ElementalAura>,
    pub quicken_gauge: f32,
    pub frozen_gauge: f32,
    pub burning_ticks: u32,
}

impl AuraSet {
    pub fn is_frozen(&self) -> bool {
        self.frozen_gauge > 0.0
    }

    pub fn is_quickened(&self) -> bool {
        self.quicken_gauge > 0.0
    }

    /// Decay all coexisting auras by 1 tick (`20 Hz`); returns `Some(burning_dmg)` every `5` ticks (`0.25s`) while Burning.
    pub fn tick_20hz(&mut self, monster_level: u32) -> Option<f32> {
        if let Some(mut a) = self.primary {
            if !a.tick_decay() {
                self.primary = None;
            } else {
                self.primary = Some(a);
            }
        }
        if self.quicken_gauge > 0.0 {
            self.quicken_gauge = (self.quicken_gauge - (1.0 / 220.0)).max(0.0);
        }
        if self.frozen_gauge > 0.0 {
            self.frozen_gauge = (self.frozen_gauge - (1.0 / 80.0)).max(0.0);
        }
        if self.burning_ticks > 0 {
            self.burning_ticks -= 1;
            if self.burning_ticks % 5 == 0 {
                return Some(transformative_damage(0.25, monster_level.max(1), 0.0));
            }
        }
        None
    }
}

/// Standard `2.5s` (`50` ticks) / `3-hit` Internal Cooldown tracker keyed by `(target_eid, icd_tag)`.
#[derive(Debug, Clone, Default)]
pub struct IcdTracker {
    entries: HashMap<(u32, u32), (u64, u32)>,
}

impl IcdTracker {
    pub const STANDARD_ICD_TICKS: u64 = 50; // 2.5s at 20 Hz

    /// Returns `true` if this hit can apply an elemental aura under standard 2.5s / 3-hit ICD.
    pub fn check_and_record(&mut self, target_eid: u32, icd_tag: u32, tick: u64) -> bool {
        let key = (target_eid, icd_tag);
        match self.entries.get_mut(&key) {
            None => {
                self.entries.insert(key, (tick, 1));
                true
            }
            Some((last_tick, hits)) => {
                if tick >= last_tick.saturating_add(Self::STANDARD_ICD_TICKS) {
                    *last_tick = tick;
                    *hits = 1;
                    true
                } else {
                    *hits += 1;
                    (*hits - 1) % 3 == 0
                }
            }
        }
    }
}

/// Spawned Dendro Core (`Bloom`) with a `6.0s` (`120` ticks) fuse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DendroCore {
    pub id: u32,
    pub remaining_ticks: u32,
    pub attacker_level: u32,
    pub element_mastery: f32,
    pub lunar: bool,
}

/// Natlan / Nod-Krai Nightsoul & Phlogiston state on an `AvatarActor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightsoulState {
    pub active: bool,
    pub points: f32,
    pub max_points: f32,
    pub phlogiston: f32,
}

impl Default for NightsoulState {
    fn default() -> Self {
        Self {
            active: false,
            points: 0.0,
            max_points: 100.0,
            phlogiston: 100.0,
        }
    }
}

/// Full 7.2.0 elemental reaction matrix (1.0 -> 7.2 Nod-Krai Lunar variants).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ElementalReaction {
    Vaporize { amp: f32 },
    Melt { amp: f32 },
    Overloaded,
    Superconduct,
    ElectroCharged,
    Frozen,
    Shatter,
    Swirl { swirled: Element },
    Crystallize { shard: Element },
    Burning,
    Quicken,
    Aggravate,
    Spread,
    Bloom,
    Hyperbloom,
    Burgeon,
    LunarCharged,
    LunarBloom,
    LunarCrystallize,
    Stellar { variant: &'static str },
}

impl ElementalReaction {
    /// Exact internal 7.2.0 reaction name from `ExcelBinOutput` (where present).
    pub fn mihoyo_name(self) -> &'static str {
        match self {
            ElementalReaction::Vaporize { .. } => "REACTION_STEAM",
            ElementalReaction::Melt { .. } => "REACTION_MELT",
            ElementalReaction::Overloaded => "REACTION_EXPLODE",
            ElementalReaction::Superconduct => "REACTION_SUPERCONDUCTOR",
            ElementalReaction::ElectroCharged => "REACTION_SHOCK",
            ElementalReaction::Frozen => "REACTION_FROZEN",
            ElementalReaction::Shatter => "REACTION_SHATTER",
            ElementalReaction::Swirl { .. } => "REACTION_SWIRL",
            ElementalReaction::Crystallize { .. } => "REACTION_CRYSTALLIZE",
            ElementalReaction::Burning => "REACTION_BURNING",
            ElementalReaction::Quicken => "REACTION_OVERDOSE",
            ElementalReaction::Aggravate => "REACTION_OVERDOSEELECTRIC",
            ElementalReaction::Spread => "REACTION_OVERDOSEGRASS",
            ElementalReaction::Bloom => "REACTION_OVERGROW",
            ElementalReaction::Hyperbloom => "REACTION_OVERGROWMUSHROOMELECTRIC",
            ElementalReaction::Burgeon => "REACTION_OVERGROWMUSHROOMFIRE",
            ElementalReaction::LunarCharged => "REACTION_MOONSHOCK",
            ElementalReaction::LunarBloom => "REACTION_MOONOVERGROW",
            ElementalReaction::LunarCrystallize => "REACTION_MOONCRYSTALLIZE",
            ElementalReaction::Stellar { variant } => variant,
        }
    }
}

/// Data-driven reaction rule entry in [`ReactionRegistry`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReactionRule {
    pub aura: Element,
    pub incoming: Element,
    pub mihoyo_name: &'static str,
    pub coeff: f32,
    pub gauge_cost_ratio: f32,
}

/// Extensible data-driven reaction table loaded for `7.2.0` (and custom rules).
#[derive(Debug, Clone, Default)]
pub struct ReactionRegistry {
    pub rules: Vec<ReactionRule>,
}

impl ReactionRegistry {
    pub fn default_v72() -> Self {
        Self {
            rules: vec![
                ReactionRule { aura: Element::Pyro, incoming: Element::Hydro, mihoyo_name: "REACTION_STEAM", coeff: 2.0, gauge_cost_ratio: 2.0 },
                ReactionRule { aura: Element::Hydro, incoming: Element::Pyro, mihoyo_name: "REACTION_STEAM", coeff: 1.5, gauge_cost_ratio: 0.5 },
                ReactionRule { aura: Element::Cryo, incoming: Element::Pyro, mihoyo_name: "REACTION_MELT", coeff: 2.0, gauge_cost_ratio: 2.0 },
                ReactionRule { aura: Element::Pyro, incoming: Element::Cryo, mihoyo_name: "REACTION_MELT", coeff: 1.5, gauge_cost_ratio: 0.5 },
                ReactionRule { aura: Element::Pyro, incoming: Element::Electro, mihoyo_name: "REACTION_EXPLODE", coeff: 2.0, gauge_cost_ratio: 1.0 },
                ReactionRule { aura: Element::Cryo, incoming: Element::Electro, mihoyo_name: "REACTION_SUPERCONDUCTOR", coeff: 0.5, gauge_cost_ratio: 1.0 },
                ReactionRule { aura: Element::Hydro, incoming: Element::Electro, mihoyo_name: "REACTION_SHOCK", coeff: 1.2, gauge_cost_ratio: 0.4 },
                ReactionRule { aura: Element::Hydro, incoming: Element::Cryo, mihoyo_name: "REACTION_FROZEN", coeff: 0.0, gauge_cost_ratio: 1.0 },
                ReactionRule { aura: Element::Pyro, incoming: Element::Dendro, mihoyo_name: "REACTION_BURNING", coeff: 0.25, gauge_cost_ratio: 0.4 },
                ReactionRule { aura: Element::Electro, incoming: Element::Dendro, mihoyo_name: "REACTION_OVERDOSE", coeff: 0.0, gauge_cost_ratio: 1.0 },
                ReactionRule { aura: Element::Dendro, incoming: Element::Hydro, mihoyo_name: "REACTION_OVERGROW", coeff: 2.0, gauge_cost_ratio: 0.5 },
                ReactionRule { aura: Element::Hydro, incoming: Element::Electro, mihoyo_name: "REACTION_MOONSHOCK", coeff: 1.65, gauge_cost_ratio: 0.4 },
                ReactionRule { aura: Element::Dendro, incoming: Element::Hydro, mihoyo_name: "REACTION_MOONOVERGROW", coeff: 2.4, gauge_cost_ratio: 0.5 },
            ],
        }
    }

    pub fn find_rule(&self, aura: Element, incoming: Element) -> Option<&ReactionRule> {
        self.rules.iter().find(|r| r.aura == aura && r.incoming == incoming)
    }
}

/// Options controlling a hit's reaction resolution (heavy/shatter & 7.2 Lunar blessing).
#[derive(Debug, Clone, Copy, Default)]
pub struct ReactionContext {
    pub is_heavy_or_geo: bool,
    pub lunar_blessing: bool,
}

/// Full combat outcome of applying an elemental hit onto an actor's [`AuraSet`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReactionOutcome {
    pub reaction: Option<ElementalReaction>,
    pub amplifying_mult: f32,
    pub additive_flat_bonus: f32,
    pub bonus_aoe_damage: f32,
    pub apply_superconduct_debuff: bool,
    pub freeze_ticks: u32,
    pub electro_charged_ticks: u32,
    pub spawn_dendro_core: bool,
    pub trigger_cores: Option<ElementalReaction>,
    pub shield_hp: f32,
    pub knockback: bool,
}

impl Default for ReactionOutcome {
    fn default() -> Self {
        Self {
            reaction: None,
            amplifying_mult: 1.0,
            additive_flat_bonus: 0.0,
            bonus_aoe_damage: 0.0,
            apply_superconduct_debuff: false,
            freeze_ticks: 0,
            electro_charged_ticks: 0,
            spawn_dendro_core: false,
            trigger_cores: None,
            shield_hp: 0.0,
            knockback: false,
        }
    }
}

fn level_multiplier(level: u32) -> f32 {
    let lv = level.clamp(1, 90) as f32;
    17.1656 + 0.35 * lv * lv * 0.25 + lv * 1.4
}

pub fn transformative_damage(base_coeff: f32, attacker_level: u32, element_mastery: f32) -> f32 {
    let em = element_mastery.max(0.0);
    let em_bonus = 1.0 + (16.0 * em) / (em + 2000.0);
    base_coeff * level_multiplier(attacker_level) * em_bonus
}

fn additive_quicken_bonus(coeff: f32, attacker_level: u32, element_mastery: f32) -> f32 {
    let em = element_mastery.max(0.0);
    let em_bonus = 1.0 + (5.0 * em) / (em + 1200.0);
    coeff * level_multiplier(attacker_level) * em_bonus
}

/// Apply `incoming` element (`gauge` U) to `auras` (`AuraSet`), resolving all 7.2.0 reactions,
/// aura coexistence (`Quicken`, `Frozen`), Dendro cores (`Bloom`/`Hyperbloom`/`Burgeon`), and `Lunar` variants.
pub fn apply_element_to_aura_set(
    auras: &mut AuraSet,
    incoming: Element,
    gauge: f32,
    attacker_level: u32,
    element_mastery: f32,
    ctx: ReactionContext,
) -> ReactionOutcome {
    let g = gauge.max(0.1);
    let mut out = ReactionOutcome::default();

    // Shatter: Heavy / Geo hit on Frozen target
    if auras.is_frozen() && ctx.is_heavy_or_geo {
        auras.frozen_gauge = 0.0;
        out.reaction = Some(ElementalReaction::Shatter);
        out.bonus_aoe_damage = transformative_damage(1.5, attacker_level, element_mastery);
        return out;
    }

    // Hyperbloom / Burgeon triggers on existing Dendro Cores
    if matches!(incoming, Element::Electro | Element::Pyro) {
        out.trigger_cores = Some(if incoming == Element::Electro {
            ElementalReaction::Hyperbloom
        } else {
            ElementalReaction::Burgeon
        });
    }

    // Coexisting Quicken: Electro -> Aggravate, Dendro -> Spread (does NOT wipe Quicken)
    if auras.is_quickened() && matches!(incoming, Element::Electro | Element::Dendro) {
        if incoming == Element::Electro {
            out.reaction = Some(ElementalReaction::Aggravate);
            out.additive_flat_bonus = additive_quicken_bonus(1.15, attacker_level, element_mastery);
        } else {
            out.reaction = Some(ElementalReaction::Spread);
            out.additive_flat_bonus = additive_quicken_bonus(1.25, attacker_level, element_mastery);
        }
        auras.primary = Some(ElementalAura::new(incoming, g * 0.8));
        return out;
    }

    let Some(existing) = auras.primary.as_mut() else {
        if !matches!(incoming, Element::Anemo | Element::Geo) {
            auras.primary = Some(ElementalAura::new(incoming, g * 0.8));
        }
        return out;
    };

    if existing.element == incoming {
        existing.gauge = existing.gauge.max(g * 0.8);
        return out;
    }

    let consume = match (existing.element, incoming) {
        (Element::Pyro, Element::Hydro) => {
            out.reaction = Some(ElementalReaction::Vaporize { amp: 2.0 });
            out.amplifying_mult = 2.0;
            g * 2.0
        }
        (Element::Hydro, Element::Pyro) => {
            out.reaction = Some(ElementalReaction::Vaporize { amp: 1.5 });
            out.amplifying_mult = 1.5;
            g * 0.5
        }
        (Element::Cryo, Element::Pyro) => {
            out.reaction = Some(ElementalReaction::Melt { amp: 2.0 });
            out.amplifying_mult = 2.0;
            g * 2.0
        }
        (Element::Pyro, Element::Cryo) => {
            out.reaction = Some(ElementalReaction::Melt { amp: 1.5 });
            out.amplifying_mult = 1.5;
            g * 0.5
        }
        (Element::Pyro, Element::Electro) | (Element::Electro, Element::Pyro) => {
            out.reaction = Some(ElementalReaction::Overloaded);
            out.bonus_aoe_damage = transformative_damage(2.0, attacker_level, element_mastery);
            out.knockback = true;
            g
        }
        (Element::Cryo, Element::Electro) | (Element::Electro, Element::Cryo) => {
            out.reaction = Some(ElementalReaction::Superconduct);
            out.bonus_aoe_damage = transformative_damage(0.5, attacker_level, element_mastery);
            out.apply_superconduct_debuff = true;
            g
        }
        (Element::Hydro, Element::Electro) | (Element::Electro, Element::Hydro) => {
            out.reaction = Some(if ctx.lunar_blessing {
                ElementalReaction::LunarCharged
            } else {
                ElementalReaction::ElectroCharged
            });
            let coeff = if ctx.lunar_blessing { 1.65 } else { 1.2 };
            out.bonus_aoe_damage = transformative_damage(coeff, attacker_level, element_mastery);
            out.electro_charged_ticks = 60;
            g * 0.4
        }
        (Element::Hydro, Element::Cryo) | (Element::Cryo, Element::Hydro) => {
            out.reaction = Some(ElementalReaction::Frozen);
            out.freeze_ticks = 60;
            auras.frozen_gauge = g.min(2.0);
            g
        }
        (Element::Pyro, Element::Dendro) | (Element::Dendro, Element::Pyro) => {
            out.reaction = Some(ElementalReaction::Burning);
            auras.burning_ticks = 40; // 2.0s Burning window refreshed
            g * 0.4
        }
        (Element::Electro, Element::Dendro) | (Element::Dendro, Element::Electro) => {
            out.reaction = Some(ElementalReaction::Quicken);
            auras.quicken_gauge = g.min(existing.gauge).max(0.8);
            g
        }
        (Element::Hydro, Element::Dendro) | (Element::Dendro, Element::Hydro) => {
            out.reaction = Some(if ctx.lunar_blessing {
                ElementalReaction::LunarBloom
            } else {
                ElementalReaction::Bloom
            });
            out.spawn_dendro_core = true;
            if existing.element == Element::Dendro {
                g * 0.5
            } else {
                g * 2.0
            }
        }
        (base @ (Element::Pyro | Element::Hydro | Element::Electro | Element::Cryo), Element::Anemo) => {
            out.reaction = Some(ElementalReaction::Swirl { swirled: base });
            out.bonus_aoe_damage = transformative_damage(0.6, attacker_level, element_mastery);
            g * 0.5
        }
        (base @ (Element::Pyro | Element::Hydro | Element::Electro | Element::Cryo), Element::Geo) => {
            out.reaction = Some(if ctx.lunar_blessing {
                ElementalReaction::LunarCrystallize
            } else {
                ElementalReaction::Crystallize { shard: base }
            });
            out.shield_hp = 90.0 + (attacker_level as f32) * 18.0 + element_mastery * 0.45;
            g * 0.5
        }
        _ => {
            auras.primary = Some(ElementalAura::new(incoming, g * 0.8));
            return out;
        }
    };

    existing.gauge -= consume;
    if existing.gauge <= 0.001 {
        auras.primary = None;
    }
    out
}

/// Backward-compatible single-aura wrapper around [`apply_element_to_aura_set`].
pub fn apply_element_to_aura(
    aura: &mut Option<ElementalAura>,
    incoming: Element,
    gauge: f32,
    attacker_level: u32,
    element_mastery: f32,
) -> ReactionOutcome {
    let mut set = AuraSet {
        primary: *aura,
        ..Default::default()
    };
    let out = apply_element_to_aura_set(
        &mut set,
        incoming,
        gauge,
        attacker_level,
        element_mastery,
        ReactionContext::default(),
    );
    *aura = set.primary;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_7_2_reactions_icd_quicken_bloom_shatter_and_lunar_work() {
        let mut auras = AuraSet::default();

        // 1. Quicken -> Aggravate & Spread coexistence
        apply_element_to_aura_set(&mut auras, Element::Dendro, 1.0, 20, 150.0, ReactionContext::default());
        let qk = apply_element_to_aura_set(&mut auras, Element::Electro, 1.0, 20, 150.0, ReactionContext::default());
        assert_eq!(qk.reaction, Some(ElementalReaction::Quicken));
        assert!(auras.is_quickened());

        let agg = apply_element_to_aura_set(&mut auras, Element::Electro, 1.0, 20, 150.0, ReactionContext::default());
        assert_eq!(agg.reaction, Some(ElementalReaction::Aggravate));
        assert!(agg.additive_flat_bonus > 0.0);

        let spr = apply_element_to_aura_set(&mut auras, Element::Dendro, 1.0, 20, 150.0, ReactionContext::default());
        assert_eq!(spr.reaction, Some(ElementalReaction::Spread));
        assert!(spr.additive_flat_bonus > agg.additive_flat_bonus);

        // 2. Bloom -> Hyperbloom/Burgeon trigger & Lunar variants
        let mut bloom_auras = AuraSet::default();
        apply_element_to_aura_set(&mut bloom_auras, Element::Dendro, 1.0, 20, 100.0, ReactionContext::default());
        let bl = apply_element_to_aura_set(
            &mut bloom_auras,
            Element::Hydro,
            1.0,
            20,
            100.0,
            ReactionContext { is_heavy_or_geo: false, lunar_blessing: true },
        );
        assert_eq!(bl.reaction, Some(ElementalReaction::LunarBloom));
        assert!(bl.spawn_dendro_core);

        let hb = apply_element_to_aura_set(&mut bloom_auras, Element::Electro, 1.0, 20, 100.0, ReactionContext::default());
        assert_eq!(hb.trigger_cores, Some(ElementalReaction::Hyperbloom));

        // 3. Frozen -> Shatter
        let mut frz_auras = AuraSet::default();
        apply_element_to_aura_set(&mut frz_auras, Element::Hydro, 1.0, 20, 100.0, ReactionContext::default());
        let frz = apply_element_to_aura_set(&mut frz_auras, Element::Cryo, 1.0, 20, 100.0, ReactionContext::default());
        assert_eq!(frz.reaction, Some(ElementalReaction::Frozen));
        let sh = apply_element_to_aura_set(
            &mut frz_auras,
            Element::Geo,
            1.0,
            20,
            100.0,
            ReactionContext { is_heavy_or_geo: true, lunar_blessing: false },
        );
        assert_eq!(sh.reaction, Some(ElementalReaction::Shatter));
        assert!(sh.bonus_aoe_damage > 0.0);
        assert!(!frz_auras.is_frozen());

        // 4. Burning DoT ticks at 20Hz
        let mut burn_auras = AuraSet::default();
        apply_element_to_aura_set(&mut burn_auras, Element::Dendro, 1.0, 10, 0.0, ReactionContext::default());
        let br = apply_element_to_aura_set(&mut burn_auras, Element::Pyro, 1.0, 10, 0.0, ReactionContext::default());
        assert_eq!(br.reaction, Some(ElementalReaction::Burning));
        assert!(burn_auras.burning_ticks > 0);
        let burn_hits: Vec<f32> = (0..10).filter_map(|_| burn_auras.tick_20hz(10)).collect();
        assert_eq!(burn_hits.len(), 2);

        // 5. Standard 2.5s (50 ticks) / 3-hit ICD
        let mut icd = IcdTracker::default();
        assert!(icd.check_and_record(1, 100, 0));   // hit 1 -> applies
        assert!(!icd.check_and_record(1, 100, 10)); // hit 2 -> icd
        assert!(!icd.check_and_record(1, 100, 20)); // hit 3 -> icd
        assert!(icd.check_and_record(1, 100, 30));  // hit 4 (3rd after 1st) -> applies
        assert!(icd.check_and_record(1, 100, 80));  // >= 50 ticks later -> resets & applies
    }
}
