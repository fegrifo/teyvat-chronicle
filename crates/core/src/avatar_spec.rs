use serde::{Deserialize, Serialize};

use crate::Element;

/// Data-driven combat kit for any playable character (official or custom).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombatKit {
    pub element: Element,
    pub normal_mvs: Vec<f32>,
    pub normal_icd_tag: u32,
    pub skill_id: u32,
    pub skill_cd_ticks: u32,
    pub skill_mv: f32,
    pub skill_particles: u32,
    pub skill_icd_tag: u32,
    pub burst_id: u32,
    pub burst_cost: u32,
    pub burst_cd_ticks: u32,
    pub burst_mv: f32,
    pub burst_icd_tag: u32,
}

/// Agnostic character specification loadable from JSON/SQLite for custom or vanilla avatars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvatarSpec {
    pub avatar_id: u32,
    pub name: String,
    pub base_hp: f32,
    pub base_atk: f32,
    pub base_def: f32,
    pub crit_rate: f32,
    pub crit_dmg: f32,
    pub element_mastery: f32,
    pub energy_recharge: f32,
    pub kit: CombatKit,
}

impl AvatarSpec {
    /// Load an [`AvatarSpec`] from a JSON string.
    pub fn from_json_str(json: &str) -> Result<Self, crate::CoreError> {
        Ok(serde_json::from_str(json)?)
    }

    /// Scale base HP cleanly by avatar level (`1..=90`).
    pub fn max_hp_at_level(&self, level: u16) -> f32 {
        let lv = f32::from(level.clamp(1, 90));
        self.base_hp * (1.0 + (lv - 1.0) * 0.085)
    }

    /// Scale base ATK cleanly by avatar level (`1..=90`).
    pub fn atk_at_level(&self, level: u16) -> f32 {
        let lv = f32::from(level.clamp(1, 90));
        self.base_atk * (1.0 + (lv - 1.0) * 0.085)
    }
}
