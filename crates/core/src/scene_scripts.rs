use std::fs;
use std::path::Path;

use crate::zone_danger::{compute_group_danger_level, ZoneOverride};
use crate::CoreError;

/// Parsed monster spawn entry from a `scene*_group*.lua` file.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupMonsterSpawn {
    pub config_id: u32,
    pub monster_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub level: u16,
}

/// Parsed gadget/chest spawn entry from a `scene*_group*.lua` file.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupGadgetSpawn {
    pub config_id: u32,
    pub gadget_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub level: u16,
}

/// All parsed spawns for a single scene group.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneGroupSpawns {
    pub group_id: u32,
    pub monsters: Vec<GroupMonsterSpawn>,
    pub gadgets: Vec<GroupGadgetSpawn>,
}

impl SceneGroupSpawns {
    /// Apply dynamic zone danger scaling (`compute_group_danger_level`) to all monsters in this group.
    pub fn apply_dynamic_zone_danger(&mut self, overrides: &[ZoneOverride]) -> u16 {
        if self.monsters.is_empty() && self.gadgets.is_empty() {
            return 1;
        }
        let (sum_x, sum_z, count) = self
            .monsters
            .iter()
            .map(|m| (m.x, m.z))
            .chain(self.gadgets.iter().map(|g| (g.x, g.z)))
            .fold((0.0f32, 0.0f32, 0usize), |(sx, sz, c), (x, z)| {
                (sx + x, sz + z, c + 1)
            });

        let avg_x = sum_x / (count as f32);
        let avg_z = sum_z / (count as f32);

        // Chest gadget IDs in Teyvat typically fall in the 7021xxxx range.
        let chest_count = self
            .gadgets
            .iter()
            .filter(|g| (70_210_000..70_220_000).contains(&g.gadget_id))
            .count();

        // Treat heavy/elite monster families (e.g. Ruin/Lawachurl/Fatui 24xxxxxx+) or every 3rd monster as elite weight.
        let elite_count = self
            .monsters
            .iter()
            .filter(|m| m.monster_id >= 24_000_000)
            .count()
            .max(self.monsters.len() / 3);

        let level = compute_group_danger_level(
            avg_x,
            avg_z,
            chest_count,
            elite_count,
            Some(self.group_id),
            overrides,
        );
        for m in &mut self.monsters {
            m.level = level;
        }
        level
    }
}

fn extract_u32(line: &str, key: &str) -> Option<u32> {
    let needle = format!("{key} = ");
    let idx = line.find(&needle)?;
    let rest = &line[idx + needle.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn extract_pos(line: &str) -> Option<(f32, f32, f32)> {
    let pos_idx = line.find("pos = {")?;
    let rest = &line[pos_idx..];
    let end = rest.find('}')?;
    let block = &rest[..end];
    let x = extract_f32(block, "x")?;
    let y = extract_f32(block, "y")?;
    let z = extract_f32(block, "z")?;
    Some((x, y, z))
}

fn extract_f32(block: &str, key: &str) -> Option<f32> {
    let needle = format!("{key} = ");
    let idx = block.find(&needle)?;
    let rest = &block[idx + needle.len()..];
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    num.parse().ok()
}

/// Parse `group_id`, `monsters`, and `gadgets` from a standard `scene*_group*.lua` script.
pub fn parse_group_lua(lua_src: &str) -> SceneGroupSpawns {
    let mut out = SceneGroupSpawns::default();
    let mut section = "";

    for raw in lua_src.lines() {
        let line = raw.trim();
        if line.starts_with("group_id = ") {
            if let Some(gid) = extract_u32(line, "group_id") {
                out.group_id = gid;
            }
            continue;
        }
        if line.starts_with("monsters = {") {
            section = "monsters";
            continue;
        }
        if line.starts_with("gadgets = {") {
            section = "gadgets";
            continue;
        }
        if line == "}" {
            section = "";
            continue;
        }

        if section == "monsters" && line.starts_with('{') {
            if let (Some(config_id), Some(monster_id), Some((x, y, z))) = (
                extract_u32(line, "config_id"),
                extract_u32(line, "monster_id"),
                extract_pos(line),
            ) {
                let level = extract_u32(line, "level").unwrap_or(1) as u16;
                out.monsters.push(GroupMonsterSpawn {
                    config_id,
                    monster_id,
                    x,
                    y,
                    z,
                    level,
                });
            }
        } else if section == "gadgets" && line.starts_with('{') {
            if let (Some(config_id), Some(gadget_id), Some((x, y, z))) = (
                extract_u32(line, "config_id"),
                extract_u32(line, "gadget_id"),
                extract_pos(line),
            ) {
                let level = extract_u32(line, "level").unwrap_or(1) as u16;
                out.gadgets.push(GroupGadgetSpawn {
                    config_id,
                    gadget_id,
                    x,
                    y,
                    z,
                    level,
                });
            }
        }
    }

    out
}

/// Load up to `max_groups` `scene*_group*.lua` files from a scene script directory,
/// applying dynamic zone danger scaling to each group's monsters.
pub fn load_scene_groups_from_dir<P: AsRef<Path>>(
    dir: P,
    overrides: &[ZoneOverride],
    max_groups: Option<usize>,
) -> Result<Vec<SceneGroupSpawns>, CoreError> {
    let mut entries: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains("group") && n.ends_with(".lua"))
                    .unwrap_or(false)
        })
        .collect();
    entries.sort();

    if let Some(limit) = max_groups {
        entries.truncate(limit);
    }

    let mut groups = Vec::with_capacity(entries.len());
    for path in entries {
        let src = fs::read_to_string(&path)?;
        let mut parsed = parse_group_lua(&src);
        if !parsed.monsters.is_empty() || !parsed.gadgets.is_empty() {
            parsed.apply_dynamic_zone_danger(overrides);
            groups.push(parsed);
        }
    }
    Ok(groups)
}
