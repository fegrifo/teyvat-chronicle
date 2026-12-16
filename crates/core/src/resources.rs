use rusqlite::{params, Connection};
use serde_json::Value;
use std::fs;
use std::path::Path;

use crate::CoreError;

const EXCEL_TABLES: &[(&str, &str, &str)] = &[
    ("avatar", "AvatarExcelConfigData.json", "id"),
    ("weapon", "WeaponExcelConfigData.json", "id"),
    ("material", "MaterialExcelConfigData.json", "id"),
    ("reliquary", "ReliquaryExcelConfigData.json", "id"),
    ("scene", "SceneExcelConfigData.json", "id"),
    ("quest", "QuestExcelConfigData.json", "subId"),
    ("monster", "MonsterExcelConfigData.json", "id"),
    ("gadget", "GadgetExcelConfigData.json", "id"),
];

/// Summary of indexed local `ExcelBinOutput` tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceIndexSummary {
    pub tables_indexed: usize,
    pub total_entries: usize,
}

/// Local SQLite-backed index of `ExcelBinOutput` JSONs extracted from the user's resources directory.
pub struct ResourceIndex {
    conn: Connection,
}

impl ResourceIndex {
    /// Open or create the local resource cache database.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, CoreError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let idx = Self { conn };
        idx.init_schema()?;
        Ok(idx)
    }

    fn init_schema(&self) -> Result<(), CoreError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS excel_entries (
                kind TEXT NOT NULL,
                entry_id INTEGER NOT NULL,
                raw_json TEXT NOT NULL,
                PRIMARY KEY (kind, entry_id)
            );",
        )?;
        Ok(())
    }

    /// Index core `ExcelBinOutput` JSON files from a local `Resources` (or `ExcelBinOutput`) directory.
    pub fn index_from_dir<P: AsRef<Path>>(
        &mut self,
        resources_root: P,
    ) -> Result<ResourceIndexSummary, CoreError> {
        let root = resources_root.as_ref();
        let excel_dir = if root.join("ExcelBinOutput").is_dir() {
            root.join("ExcelBinOutput")
        } else {
            root.to_path_buf()
        };

        let tx = self.conn.transaction()?;
        let mut tables_indexed = 0;
        let mut total_entries = 0;

        for (kind, filename, id_key) in EXCEL_TABLES {
            let file_path = excel_dir.join(filename);
            if !file_path.is_file() {
                continue;
            }

            let content = fs::read_to_string(&file_path)?;
            let parsed: Value = serde_json::from_str(&content)?;
            let Some(rows) = parsed.as_array() else {
                continue;
            };

            {
                let mut stmt = tx.prepare(
                    "INSERT OR REPLACE INTO excel_entries (kind, entry_id, raw_json) VALUES (?1, ?2, ?3)",
                )?;
                for row in rows {
                    let Some(entry_id) = row.get(*id_key).and_then(|v| v.as_i64()) else {
                        continue;
                    };
                    let raw_json = serde_json::to_string(row)?;
                    stmt.execute(params![kind, entry_id, raw_json])?;
                    total_entries += 1;
                }
            }
            tables_indexed += 1;
        }

        tx.commit()?;
        Ok(ResourceIndexSummary {
            tables_indexed,
            total_entries,
        })
    }

    /// Look up a single indexed entry by kind (e.g. `"avatar"`, `"quest"`) and numeric ID.
    pub fn get_entry(&self, kind: &str, entry_id: i64) -> Result<Option<Value>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT raw_json FROM excel_entries WHERE kind = ?1 AND entry_id = ?2")?;
        let mut rows = stmt.query(params![kind, entry_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let raw: String = row.get(0)?;
        Ok(Some(serde_json::from_str(&raw)?))
    }
}
