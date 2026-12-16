use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::scene_scripts::SceneGroupSpawns;
use crate::CoreError;

/// Grid cell size (in world units) for O(1) spatial neighborhood lookups.
pub const SPATIAL_CELL_SIZE: f32 = 128.0;

#[inline]
fn cell_coord(v: f32) -> i32 {
    (v / SPATIAL_CELL_SIZE).floor() as i32
}

/// 3D world position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn dist_sq_xz(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dz = self.z - other.z;
        dx * dx + dz * dz
    }
}

/// Two days in seconds for Common / Exquisite / Precious chest respawns.
pub const CHEST_RESPAWN_TWO_DAYS_SECS: u64 = 2 * 86_400;

/// Declarative, clean-room world object kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldObjectKind {
    Monster { monster_id: u32, level: u16 },
    Gadget { gadget_id: u32, level: u16 },
    Chest {
        gadget_id: u32,
        primogems: u16,
        respawn_secs: Option<u64>,
    },
    Npc { npc_id: u32 },
    Waypoint { point_id: u32 },
    EventTrigger { trigger_id: String, quest_id: u32 },
}

/// Classify a Genshin chest `gadget_id` into `(primogems, respawn_secs)` using clock-based respawn rules:
/// - Common / Exquisite / Precious chests start at 5 primogems (2-gem chests abolished) and respawn after 2 days (`172_800` seconds)
/// - 20+ primogem chests and Remarkable (green decoration) chests never respawn (`None`)
pub fn classify_chest_gadget(gadget_id: u32) -> Option<(u16, Option<u64>)> {
    match gadget_id {
        70211101..=70211119 => Some((5, Some(CHEST_RESPAWN_TWO_DAYS_SECS))),
        70211121..=70211129 => Some((10, Some(CHEST_RESPAWN_TWO_DAYS_SECS))),
        // Luxurious (20+ gems) and Remarkable (green decoration) chests never respawn.
        70211131..=70211149 | 70210100..=70210199 => Some((20, None)),
        _ => None,
    }
}

/// Returns true if a chest is available to spawn at `now_unix` given `opened_chests` history.
pub fn is_chest_available(
    chest_uid: u64,
    respawn_secs: Option<u64>,
    now_unix: u64,
    opened_chests: &HashMap<u64, u64>,
) -> bool {
    let Some(&opened_at) = opened_chests.get(&chest_uid) else {
        return true;
    };
    let Some(wait) = respawn_secs else {
        return false;
    };
    now_unix.saturating_sub(opened_at) >= wait
}

/// A spatial object in a scene with precomputed position and activation radius.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldObject {
    pub uid: u64,
    pub group_id: u32,
    pub config_id: u32,
    pub pos: Vec3,
    pub radius_sq: f32,
    pub kind: WorldObjectKind,
}

/// High-performance 2D spatial hash grid for a single scene (`O(1)` cell lookup, zero alloc on query).
#[derive(Debug, Clone, Default)]
pub struct SceneGrid {
    pub scene_id: u32,
    objects: Vec<WorldObject>,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

impl SceneGrid {
    pub fn new(scene_id: u32) -> Self {
        Self {
            scene_id,
            objects: Vec::new(),
            cells: HashMap::new(),
        }
    }

    /// Build a spatial grid directly from parsed `SceneGroupSpawns`.
    pub fn from_groups(scene_id: u32, groups: &[SceneGroupSpawns]) -> Self {
        let total: usize = groups
            .iter()
            .map(|g| g.monsters.len() + g.gadgets.len())
            .sum();
        let mut grid = Self {
            scene_id,
            objects: Vec::with_capacity(total),
            cells: HashMap::with_capacity(total / 4 + 16),
        };
        for g in groups {
            for m in &g.monsters {
                grid.insert(WorldObject {
                    uid: ((u64::from(g.group_id)) << 32) | u64::from(m.config_id),
                    group_id: g.group_id,
                    config_id: m.config_id,
                    pos: Vec3::new(m.x, m.y, m.z),
                    radius_sq: 60.0 * 60.0,
                    kind: WorldObjectKind::Monster {
                        monster_id: m.monster_id,
                        level: m.level,
                    },
                });
            }
            for gd in &g.gadgets {
                grid.insert(WorldObject {
                    uid: ((u64::from(g.group_id)) << 32) | u64::from(gd.config_id),
                    group_id: g.group_id,
                    config_id: gd.config_id,
                    pos: Vec3::new(gd.x, gd.y, gd.z),
                    radius_sq: 60.0 * 60.0,
                    kind: WorldObjectKind::Gadget {
                        gadget_id: gd.gadget_id,
                        level: gd.level,
                    },
                });
            }
        }
        grid
    }

    pub fn insert(&mut self, obj: WorldObject) {
        let idx = self.objects.len();
        let cell = (cell_coord(obj.pos.x), cell_coord(obj.pos.z));
        self.objects.push(obj);
        self.cells.entry(cell).or_default().push(idx);
    }

    pub fn len(&self) -> usize {
        self.objects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// Build a spatial grid directly from `Spawns.json` (mobs/animals/bosses) and
    /// `GadgetSpawns.json` (collectibles/fruits/ores/chests) filtered to `scene_id`.
    pub fn from_spawn_json_files(
        scene_id: u32,
        spawns_path: &Path,
        gadget_spawns_path: &Path,
    ) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonPos {
            #[serde(default)]
            x: f32,
            #[serde(default)]
            y: f32,
            #[serde(default)]
            z: f32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonSpawn {
            #[serde(default)]
            monster_id: u32,
            #[serde(default)]
            gadget_id: u32,
            #[serde(default)]
            config_id: u32,
            #[serde(default)]
            level: u16,
            pos: JsonPos,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonGroup {
            #[serde(default)]
            scene_id: u32,
            #[serde(default)]
            group_id: u32,
            #[serde(default)]
            spawns: Vec<JsonSpawn>,
        }

        let mut grid = Self::new(scene_id);
        let mut fallback_seq: u64 = 1;

        for (is_monster, path) in [(true, spawns_path), (false, gadget_spawns_path)] {
            if !path.is_file() {
                continue;
            }
            let bytes = fs::read(path)?;
            let groups: Vec<JsonGroup> = serde_json::from_slice(&bytes)?;
            for g in groups {
                if g.scene_id != scene_id {
                    continue;
                }
                for s in g.spawns {
                    let uid = if s.config_id != 0 {
                        (u64::from(g.group_id) << 32) | u64::from(s.config_id)
                    } else {
                        let id = (1u64 << 62) | fallback_seq;
                        fallback_seq += 1;
                        id
                    };
                    let kind = if is_monster && s.monster_id != 0 {
                        WorldObjectKind::Monster {
                            monster_id: s.monster_id,
                            level: s.level.max(1),
                        }
                    } else if let Some((primogems, respawn_secs)) =
                        classify_chest_gadget(s.gadget_id)
                    {
                        WorldObjectKind::Chest {
                            gadget_id: s.gadget_id,
                            primogems,
                            respawn_secs,
                        }
                    } else {
                        WorldObjectKind::Gadget {
                            gadget_id: s.gadget_id,
                            level: s.level.max(1),
                        }
                    };
                    grid.insert(WorldObject {
                        uid,
                        group_id: g.group_id,
                        config_id: s.config_id,
                        pos: Vec3::new(s.pos.x, s.pos.y, s.pos.z),
                        radius_sq: 80.0 * 80.0,
                        kind,
                    });
                }
            }
        }

        Ok(grid)
    }

    /// Query all objects within `radius` (XZ plane) of `(x, z)` without allocating per cell.
    pub fn query_nearby(&self, x: f32, z: f32, radius: f32, out: &mut Vec<usize>) {
        out.clear();
        let r_sq = radius * radius;
        let query_pos = Vec3::new(x, 0.0, z);
        let min_cx = cell_coord(x - radius);
        let max_cx = cell_coord(x + radius);
        let min_cz = cell_coord(z - radius);
        let max_cz = cell_coord(z + radius);

        for cx in min_cx..=max_cx {
            for cz in min_cz..=max_cz {
                if let Some(indices) = self.cells.get(&(cx, cz)) {
                    for &idx in indices {
                        if self.objects[idx].pos.dist_sq_xz(query_pos) <= r_sq {
                            out.push(idx);
                        }
                    }
                }
            }
        }
    }

    #[inline]
    pub fn get(&self, idx: usize) -> Option<&WorldObject> {
        self.objects.get(idx)
    }
}

/// Live in-memory player runtime object (persisted directly to file, no SQLite required).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerRuntimeObject {
    pub uid: u32,
    pub player_name: String,
    pub scene_id: u32,
    pub pos: Vec3,
    pub stamina: u32,
    pub max_stamina: u32,
    pub active_avatar_id: u32,
    pub unlocked_points: Vec<u32>,
    pub fired_triggers: HashSet<u64>,
}

impl Default for PlayerRuntimeObject {
    fn default() -> Self {
        Self {
            uid: 100_000_001,
            player_name: "Traveler".to_string(),
            scene_id: 3,
            pos: Vec3::new(2747.0, 194.6, -1719.0),
            stamina: 10_000,
            max_stamina: 10_000,
            active_avatar_id: 10000007,
            unlocked_points: vec![7],
            fired_triggers: HashSet::new(),
        }
    }
}

impl PlayerRuntimeObject {
    /// Atomically persist player runtime state to a JSON file (`tmp` -> rename).
    pub fn save_to_file(&self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Load player runtime state from a JSON file.
    pub fn load_from_file(path: &Path) -> Result<Self, CoreError> {
        let bytes = fs::read(path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

/// Object-oriented world runtime combining `PlayerRuntimeObject` and `SceneGrid`.
#[derive(Debug, Default)]
pub struct ObjectWorld {
    pub player: PlayerRuntimeObject,
    pub scenes: HashMap<u32, SceneGrid>,
    scratch_indices: Vec<usize>,
}

impl ObjectWorld {
    pub fn new(player: PlayerRuntimeObject) -> Self {
        Self {
            player,
            scenes: HashMap::new(),
            scratch_indices: Vec::with_capacity(64),
        }
    }

    pub fn insert_scene(&mut self, grid: SceneGrid) {
        self.scenes.insert(grid.scene_id, grid);
    }

    /// Update player position and return newly triggered `WorldObject`s within their activation radius.
    pub fn tick_position(&mut self, pos: Vec3) -> Vec<WorldObject> {
        self.player.pos = pos;
        let Some(grid) = self.scenes.get(&self.player.scene_id) else {
            return Vec::new();
        };
        grid.query_nearby(pos.x, pos.z, 80.0, &mut self.scratch_indices);
        let mut newly_activated = Vec::new();
        for &idx in &self.scratch_indices {
            if let Some(obj) = grid.get(idx) {
                if obj.pos.dist_sq_xz(pos) <= obj.radius_sq
                    && self.player.fired_triggers.insert(obj.uid)
                {
                    newly_activated.push(obj.clone());
                }
            }
        }
        newly_activated
    }

    /// Return up to `limit` nearest objects in the active scene around the player's current position.
    pub fn nearby_snapshot(&mut self, radius: f32, limit: usize) -> Vec<WorldObject> {
        let pos = self.player.pos;
        let Some(grid) = self.scenes.get(&self.player.scene_id) else {
            return Vec::new();
        };
        grid.query_nearby(pos.x, pos.z, radius, &mut self.scratch_indices);
        let mut hits: Vec<(f32, &WorldObject)> = self
            .scratch_indices
            .iter()
            .filter_map(|&idx| grid.get(idx).map(|o| (o.pos.dist_sq_xz(pos), o)))
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits.into_iter().take(limit).map(|(_, o)| o.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_grid_triggers_once_and_saves_atomically() {
        let mut grid = SceneGrid::new(3);
        grid.insert(WorldObject {
            uid: 1001,
            group_id: 133001001,
            config_id: 1,
            pos: Vec3::new(2750.0, 195.0, -1720.0),
            radius_sq: 10.0 * 10.0,
            kind: WorldObjectKind::EventTrigger {
                trigger_id: "paimon_beach_intro".to_string(),
                quest_id: 35104,
            },
        });
        grid.insert(WorldObject {
            uid: 1002,
            group_id: 133001002,
            config_id: 2,
            pos: Vec3::new(100.0, 200.0, 100.0),
            radius_sq: 10.0 * 10.0,
            kind: WorldObjectKind::Monster {
                monster_id: 21010101,
                level: 1,
            },
        });

        let mut world = ObjectWorld::new(PlayerRuntimeObject::default());
        world.insert_scene(grid);

        let first = world.tick_position(Vec3::new(2752.0, 195.0, -1719.0));
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].uid, 1001);

        // Moving inside the same trigger does not re-fire.
        let second = world.tick_position(Vec3::new(2751.0, 195.0, -1720.0));
        assert!(second.is_empty());

        let tmp_dir = std::env::temp_dir().join("teyvat_oo_test");
        let save_path = tmp_dir.join("player_runtime.json");
        world.player.save_to_file(&save_path).unwrap();
        let loaded = PlayerRuntimeObject::load_from_file(&save_path).unwrap();
        assert_eq!(loaded.uid, world.player.uid);
        assert!(loaded.fired_triggers.contains(&1001));
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn chest_respawn_rules_and_spawn_json_loader() {
        // Common/Exquisite/Precious chests start at 5 primogems (2-gem chests abolished) and respawn in 2 days;
        // 20+ and Remarkable (green) chests never respawn.
        assert_eq!(
            classify_chest_gadget(70211101),
            Some((5, Some(CHEST_RESPAWN_TWO_DAYS_SECS)))
        );
        assert_eq!(
            classify_chest_gadget(70211111),
            Some((5, Some(CHEST_RESPAWN_TWO_DAYS_SECS)))
        );
        assert_eq!(
            classify_chest_gadget(70211121),
            Some((10, Some(CHEST_RESPAWN_TWO_DAYS_SECS)))
        );
        assert_eq!(classify_chest_gadget(70211131), Some((20, None)));
        assert_eq!(classify_chest_gadget(70211141), Some((20, None)));

        let mut opened = HashMap::new();
        opened.insert(10, 1_000_000);
        opened.insert(20, 1_000_000);

        // 10-gem chest unavailable before 2 days, available at >= 2 days
        assert!(!is_chest_available(
            10,
            Some(CHEST_RESPAWN_TWO_DAYS_SECS),
            1_000_000 + CHEST_RESPAWN_TWO_DAYS_SECS - 1,
            &opened
        ));
        assert!(is_chest_available(
            10,
            Some(CHEST_RESPAWN_TWO_DAYS_SECS),
            1_000_000 + CHEST_RESPAWN_TWO_DAYS_SECS,
            &opened
        ));
        // 20+ / green chest never respawns
        assert!(!is_chest_available(20, None, u64::MAX / 2, &opened));

        // JSON loader smoke test
        let tmp_dir = std::env::temp_dir().join("teyvat_spawn_json_test");
        let _ = fs::create_dir_all(&tmp_dir);
        let spawns_p = tmp_dir.join("Spawns.json");
        let gadgets_p = tmp_dir.join("GadgetSpawns.json");
        fs::write(
            &spawns_p,
            r#"[{"sceneId":3,"groupId":133003504,"spawns":[{"monsterId":21010101,"configId":504001,"level":5,"pos":{"x":2740.0,"y":194.5,"z":-1720.0}}]}]"#,
        )
        .unwrap();
        fs::write(
            &gadgets_p,
            r#"[{"sceneId":3,"groupId":133003044,"spawns":[{"gadgetId":70211141,"configId":44002,"pos":{"x":2610.0,"y":235.0,"z":-1488.0}}]}]"#,
        )
        .unwrap();

        let grid = SceneGrid::from_spawn_json_files(3, &spawns_p, &gadgets_p).unwrap();
        assert_eq!(grid.len(), 2);
        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
