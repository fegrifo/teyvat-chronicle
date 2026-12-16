use serde::{Deserialize, Serialize};

/// Reference safe-city anchor used to compute spatial distance scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SafeCityAnchor {
    pub name: &'static str,
    pub x: f32,
    pub z: f32,
}

/// Canonical safe-city anchors in Teyvat (scene 3 XZ coordinates).
pub const DEFAULT_SAFE_CITIES: &[SafeCityAnchor] = &[
    SafeCityAnchor {
        name: "Mondstadt",
        x: 2260.0,
        z: -800.0,
    },
    SafeCityAnchor {
        name: "Liyue Harbor",
        x: -550.0,
        z: 1050.0,
    },
    SafeCityAnchor {
        name: "Inazuma City",
        x: -4400.0,
        z: -3050.0,
    },
    SafeCityAnchor {
        name: "Sumeru City",
        x: -3600.0,
        z: 2700.0,
    },
    SafeCityAnchor {
        name: "Court of Fontaine",
        x: 4500.0,
        z: 3600.0,
    },
];

/// Manual danger-level override for specific ruins, decimated domains, or group IDs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ZoneOverride {
    Group {
        group_id: u32,
        min_level: u16,
        max_level: u16,
    },
    Circle {
        label: String,
        x: f32,
        z: f32,
        radius: f32,
        min_level: u16,
        max_level: u16,
    },
}

/// Compute dynamic monster/threat level for a scene group based on:
/// 1. Distance to the nearest safe city (`DEFAULT_SAFE_CITIES`)
/// 2. Local chest and elite monster density
/// 3. Optional manual `ZoneOverride` rules (allowing 100+ endgame ruins).
pub fn compute_group_danger_level(
    x: f32,
    z: f32,
    chest_count: usize,
    elite_count: usize,
    group_id: Option<u32>,
    overrides: &[ZoneOverride],
) -> u16 {
    let min_dist = DEFAULT_SAFE_CITIES
        .iter()
        .map(|city| {
            let dx = x - city.x;
            let dz = z - city.z;
            (dx * dx + dz * dz).sqrt()
        })
        .fold(f32::MAX, f32::min);

    // Distance factor: 5 near a city, scaling up to 65 at >= 2500 units away.
    let dist_ratio = (min_dist / 2500.0).clamp(0.0, 1.0);
    let base_level = 5.0 + dist_ratio * 60.0;

    let chest_bonus = (chest_count as u16).saturating_mul(4).min(25);
    let elite_bonus = (elite_count as u16).saturating_mul(6).min(30);

    let mut level = (base_level.round() as u16) + chest_bonus + elite_bonus;

    for ov in overrides {
        match ov {
            ZoneOverride::Group {
                group_id: target_gid,
                min_level,
                max_level,
            } if Some(*target_gid) == group_id => {
                level = level.clamp(*min_level, *max_level);
            }
            ZoneOverride::Circle {
                x: cx,
                z: cz,
                radius,
                min_level,
                max_level,
                ..
            } => {
                let dx = x - cx;
                let dz = z - cz;
                if (dx * dx + dz * dz).sqrt() <= *radius {
                    level = level.clamp(*min_level, *max_level);
                }
            }
            _ => {}
        }
    }

    level.clamp(1, 120)
}
