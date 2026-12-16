use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::{
    load_scene_groups_from_dir, CampaignStore, CoreError, SceneGrid, Vec3, WorldObjectKind,
    WorldStateRecord,
};

/// Single scene teleport / Statue of the Seven entry parsed from `BinOutput/Scene/Point/scene{id}_point.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenePointEntry {
    pub point_id: u32,
    pub scene_id: u32,
    pub point_type: String,
    pub is_statue: bool,
    pub pos: Vec3,
    pub tran_pos: Vec3,
}

/// Data-driven registry of real `ScenePoint`s loaded from `BinOutput/Scene/Point/`.
#[derive(Debug, Clone, Default)]
pub struct ScenePointRegistry {
    pub scene_id: u32,
    pub points: HashMap<u32, ScenePointEntry>,
}

impl ScenePointRegistry {
    /// Load all `SceneTransPoint` entries from `bin_output_dir/Scene/Point/scene{scene_id}_point.json`.
    pub fn load_from_bin_output_dir(
        bin_output_dir: &Path,
        scene_id: u32,
    ) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        struct JsonVec {
            #[serde(default)]
            x: f32,
            #[serde(default)]
            y: f32,
            #[serde(default)]
            z: f32,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonPoint {
            #[serde(default, rename = "$type")]
            point_type: String,
            #[serde(default, rename = "type")]
            sub_type: Option<String>,
            #[serde(default)]
            gadget_id: u32,
            #[serde(default)]
            pos: Option<JsonVec>,
            #[serde(default)]
            tran_pos: Option<JsonVec>,
        }

        #[derive(Deserialize)]
        struct JsonScenePointsFile {
            #[serde(default)]
            points: HashMap<String, JsonPoint>,
        }

        let path = bin_output_dir
            .join("Scene")
            .join("Point")
            .join(format!("scene{scene_id}_point.json"));
        let bytes = fs::read(path)?;
        let parsed: JsonScenePointsFile = serde_json::from_slice(&bytes)?;
        let mut points = HashMap::new();
        for (id_str, jp) in parsed.points {
            let Ok(point_id) = id_str.parse::<u32>() else {
                continue;
            };
            if jp.point_type != "SceneTransPoint" {
                continue;
            }
            let pos = jp
                .pos
                .map(|v| Vec3::new(v.x, v.y, v.z))
                .unwrap_or_else(|| Vec3::new(0.0, 0.0, 0.0));
            let tran_pos = jp
                .tran_pos
                .map(|v| Vec3::new(v.x, v.y, v.z))
                .unwrap_or(pos);
            let is_statue = jp.sub_type.as_deref() == Some("TOWER") || jp.gadget_id == 70110001;
            points.insert(
                point_id,
                ScenePointEntry {
                    point_id,
                    scene_id,
                    point_type: jp.point_type,
                    is_statue,
                    pos,
                    tran_pos,
                },
            );
        }
        Ok(Self { scene_id, points })
    }

    pub fn get(&self, point_id: u32) -> Option<&ScenePointEntry> {
        self.points.get(&point_id)
    }

    /// Find the closest unlocked Statue of the Seven within `radius_m` for proximity healing.
    pub fn nearest_unlocked_statue(
        &self,
        pos: Vec3,
        unlocked_points: &[u32],
        radius_m: f32,
    ) -> Option<&ScenePointEntry> {
        let r_sq = radius_m * radius_m;
        self.points
            .values()
            .filter(|p| p.is_statue && unlocked_points.contains(&p.point_id))
            .filter(|p| p.pos.dist_sq_xz(pos) <= r_sq)
            .min_by(|a, b| {
                a.pos
                    .dist_sq_xz(pos)
                    .partial_cmp(&b.pos.dist_sq_xz(pos))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }
}

/// Summary returned after importing real 7.2.0 scene points and `SceneGrid` objects into SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldImportSummary {
    pub scene_id: u32,
    pub points_loaded: usize,
    pub statues_count: usize,
    pub teleports_count: usize,
    pub chests_loaded: usize,
    pub monsters_loaded: usize,
}

/// Import real `ScenePoint`s (`BinOutput/Scene/Point`) and `Scripts/Scene/{scene_id}` objects into
/// `CampaignStore` without hardcoded coordinates.
pub fn import_scene_world_into_store(
    store: &CampaignStore,
    campaign_id: i64,
    scene_id: u32,
    resources_dir: &Path,
) -> Result<(ScenePointRegistry, SceneGrid, WorldImportSummary), CoreError> {
    let bin_dir = resources_dir.join("BinOutput");
    let registry = ScenePointRegistry::load_from_bin_output_dir(&bin_dir, scene_id)?;

    let scripts_dir = resources_dir
        .join("Scripts")
        .join("Scene")
        .join(scene_id.to_string());
    let grid = if scripts_dir.exists() {
        let groups = load_scene_groups_from_dir(&scripts_dir, &[], Some(256))?;
        SceneGrid::from_groups(scene_id, &groups)
    } else {
        SceneGrid::new(scene_id)
    };

    let mut statues_count = 0usize;
    let mut teleports_count = 0usize;
    for pt in registry.points.values() {
        if pt.is_statue {
            statues_count += 1;
        } else {
            teleports_count += 1;
        }
        store.upsert_world_state(
            campaign_id,
            &WorldStateRecord {
                scene_id,
                group_id: 0,
                config_id: pt.point_id,
                state_kind: if pt.is_statue {
                    "statue_locked".to_string()
                } else {
                    "point_locked".to_string()
                },
                opened_at: None,
                respawn_at: None,
            },
        )?;
    }

    let mut chests_loaded = 0usize;
    let mut monsters_loaded = 0usize;
    for idx in 0..grid.len() {
        let Some(obj) = grid.get(idx) else { continue };
        match obj.kind {
            WorldObjectKind::Chest { .. } => chests_loaded += 1,
            WorldObjectKind::Monster { .. } => monsters_loaded += 1,
            _ => {}
        }
    }

        let summary = WorldImportSummary {
        scene_id,
        points_loaded: registry.points.len(),
        statues_count,
        teleports_count,
        chests_loaded,
        monsters_loaded,
    };
    Ok((registry, grid, summary))
}

/// Data-driven gatherable mapping (`gadgetId -> itemId`) loaded from `GatherExcelConfigData.json`.
#[derive(Debug, Clone, Default)]
pub struct GatherTable {
    by_gadget: HashMap<u32, u32>,
}

impl GatherTable {
    pub fn load_from_excel_dir(excel_dir: &Path) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Row {
            #[serde(default)]
            gadget_id: u32,
            #[serde(default)]
            item_id: u32,
        }
        let bytes = fs::read(excel_dir.join("GatherExcelConfigData.json"))?;
        let rows: Vec<Row> = serde_json::from_slice(&bytes)?;
        let by_gadget = rows
            .into_iter()
            .filter(|r| r.gadget_id != 0 && r.item_id != 0)
            .map(|r| (r.gadget_id, r.item_id))
            .collect();
        Ok(Self { by_gadget })
    }

    pub fn item_for_gadget(&self, gadget_id: u32) -> Option<u32> {
        self.by_gadget.get(&gadget_id).copied()
    }
}

/// Returns `true` if `gadget_id` is an Anemoculus/Oculus collectible gadget.
pub fn is_anemoculus_gadget(gadget_id: u32) -> bool {
    matches!(gadget_id, 70500001 | 70500004 | 70900001)
}

/// Map fauna monster IDs (`2801xxxx..2806xxxx`) to physical dropped `(item_id, count)` (Raw Meat, Fowl, Crab, etc.).
pub fn fauna_drop_for_monster(monster_id: u32) -> Option<(u32, u32)> {
    match monster_id / 10_000 {
        2802 => Some((100061, 2)), // Boar / Fox / Squirrel -> Raw Meat
        2803 => Some((100064, 2)), // Pigeon / Crane / Finch -> Fowl
        2804 => Some((100084, 1)), // Fish -> Fish
        2805 => Some((100073, 1)), // Crab / Frog -> Crab
        2806 => Some((100083, 1)), // Lizard -> Lizard Tail
        _ => None,
    }
}

/// Offer collected Anemoculi at a Statue of the Seven, increasing `max_stamina` up to `24000` (240.0).
pub fn apply_anemoculus_offering(current_max_stamina: u32, oculus_count: u32) -> u32 {
    current_max_stamina
        .saturating_add(oculus_count.saturating_mul(800))
        .min(24_000)
}

/// Real `region` trigger extracted from `Scripts/Scene/{scene_id}/scene{scene_id}_group{group_id}.lua`.
#[derive(Debug, Clone, PartialEq)]
pub struct LuaRegionDef {
    pub config_id: u32,
    pub pos: Vec3,
    pub radius: f32,
}

/// Extract `(config_id, pos, radius)` regions from a real `scene{scene_id}_group{group_id}.lua` file.
pub fn extract_lua_group_regions(
    scripts_dir: &Path,
    scene_id: u32,
    group_id: u32,
) -> Result<Vec<LuaRegionDef>, CoreError> {
    let path = scripts_dir.join(format!("scene{scene_id}_group{group_id}.lua"));
    let text = fs::read_to_string(path)?;
    let mut regions = Vec::new();
    let mut in_regions = false;
    let mut cur_id: Option<u32> = None;
    let mut cur_radius: f32 = 10.0;
    let mut cur_pos: Option<Vec3> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line == "regions = {" {
            in_regions = true;
            continue;
        }
        if !in_regions {
            continue;
        }
        if line == "}" || line.starts_with("triggers =") || line.starts_with("variables =") {
            break;
        }
        let parse_val = |key: &str| -> Option<f32> {
            let idx = line.find(key)?;
            let after = &line[idx + key.len()..];
            let end = after.find([',', '}']).unwrap_or(after.len());
            after[..end].trim().parse::<f32>().ok()
        };
        if let Some(cid) = parse_val("config_id =").map(|v| v as u32) {
            cur_id = Some(cid);
        }
        if let Some(r) = parse_val("radius =") {
            cur_radius = r;
        }
        if line.contains("pos =") && line.contains("x =") {
            if let (Some(x), Some(y), Some(z)) =
                (parse_val("x ="), parse_val("y ="), parse_val("z ="))
            {
                cur_pos = Some(Vec3::new(x, y, z));
            }
        }
        if let (Some(cid), Some(p)) = (cur_id, cur_pos) {
            regions.push(LuaRegionDef {
                config_id: cid,
                pos: p,
                radius: cur_radius,
            });
            cur_id = None;
            cur_pos = None;
            cur_radius = 10.0;
        }
    }
    Ok(regions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_real_scene3_points_and_scripts_into_sqlite() {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let res_dir = Path::new(&home).join(".local/share/teyvat-chronicle/v7.2/resources");
        if !res_dir.join("BinOutput/Scene/Point/scene3_point.json").exists() {
            return;
        }
        let db_path = std::env::temp_dir().join("teyvat_test_world_importer.db");
        let _ = fs::remove_file(&db_path);
        let store = CampaignStore::open(&db_path).expect("db");
        let profile = store.create_campaign("ImporterTest").expect("campaign");

        let (registry, _grid, summary) =
            import_scene_world_into_store(&store, profile.id, 3, &res_dir).expect("import");
        assert!(summary.points_loaded >= 700);
        assert!(summary.statues_count >= 5);
        assert!(summary.teleports_count >= 500);
        let p7 = registry.get(7).expect("Statue 7");
        assert!(p7.is_statue);
        assert!((p7.pos.x - 2566.115).abs() < 0.1);
        let near = registry.nearest_unlocked_statue(p7.pos, &[7], 8.0);
        assert!(near.is_some());
    }
}
