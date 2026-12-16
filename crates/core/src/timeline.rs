use crate::TimelinePhase;

/// Major map regions unlocked progressively across the campaign timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    Mondstadt,
    Liyue,
    Dragonspine,
    Inazuma,
    Enkanomiya,
    Chasm,
    Sumeru,
    Fontaine,
}

impl TimelinePhase {
    /// Numeric ordering key `(major * 100 + minor)` for era comparisons.
    pub fn ordinal(&self) -> u32 {
        u32::from(self.major) * 100 + u32::from(self.minor)
    }

    /// Canonical chronological phases supported from launch (1.0) to 4.0.
    pub fn catalog() -> Vec<TimelinePhase> {
        vec![
            Self::new(1, 0, "1.0-launch"),
            Self::new(1, 1, "1.1-unreconciled-stars"),
            Self::new(1, 2, "1.2-dragonspine"),
            Self::new(1, 3, "1.3-lantern-rite"),
            Self::new(1, 4, "1.4-windblume"),
            Self::new(1, 6, "1.6-golden-apple"),
            Self::new(2, 0, "2.0-inazuma"),
            Self::new(2, 4, "2.4-enkanomiya"),
            Self::new(2, 6, "2.6-chasm"),
            Self::new(3, 0, "3.0-sumeru"),
            Self::new(4, 0, "4.0-fontaine"),
        ]
    }

    /// Construct a timeline phase.
    pub fn new(major: u16, minor: u16, label: &str) -> Self {
        Self {
            major,
            minor,
            label: label.to_string(),
        }
    }

    /// Check whether a region is unlocked in this campaign era.
    pub fn is_region_unlocked(&self, region: Region) -> bool {
        let ord = self.ordinal();
        match region {
            Region::Mondstadt | Region::Liyue => ord >= 100,
            Region::Dragonspine => ord >= 102,
            Region::Inazuma => ord >= 200,
            Region::Enkanomiya => ord >= 204,
            Region::Chasm => ord >= 206,
            Region::Sumeru => ord >= 300,
            Region::Fontaine => ord >= 400,
        }
    }

    /// Check whether a scene ID is accessible in this campaign era.
    ///
    /// Scene IDs: `3` (Teyvat main world), `5` (Enkanomiya), `6` (The Chasm Underground).
    pub fn is_scene_unlocked(&self, scene_id: u32) -> bool {
        match scene_id {
            3 => true,
            5 => self.is_region_unlocked(Region::Enkanomiya),
            6 => self.is_region_unlocked(Region::Chasm),
            _ => true,
        }
    }
}
