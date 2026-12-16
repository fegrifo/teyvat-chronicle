use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::redirect::validate_client_dir;

/// Persistent user configuration for the launcher (stored outside the game directory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherConfig {
    pub client_dir: Option<PathBuf>,
    pub resources_dir: Option<PathBuf>,
    pub wine_prefix: Option<PathBuf>,
    pub linux_runner: Option<String>,
    pub use_gamemode: bool,
    /// Allow other players on the local network to connect when hosting.
    pub lan_mode: bool,
    /// Optional host IP address when joining another player's LAN session.
    pub join_lan_ip: Option<String>,
    /// GitHub `owner/repo` slug or custom release manifest URL for launcher self-updates.
    pub update_repo: Option<String>,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            client_dir: None,
            resources_dir: None,
            wine_prefix: None,
            linux_runner: None,
            use_gamemode: true,
            lan_mode: false,
            join_lan_ip: None,
            update_repo: None,
        }
    }
}

impl LauncherConfig {
    /// Load configuration from `path`, or return defaults if the file does not exist yet.
    pub fn load_or_default<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let p = path.as_ref();
        if !p.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(p).map_err(|e| format!("failed to read config: {e}"))?;
        serde_json::from_str(&raw).map_err(|e| format!("invalid config json: {e}"))
    }

    /// Persist configuration to `path`.
    pub fn save<P: AsRef<Path>>(&self, path: P) -> Result<(), String> {
        let raw = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize config: {e}"))?;
        fs::write(path, raw).map_err(|e| format!("failed to write config: {e}"))
    }

    /// Validate and store the user's selected game directory (read-only check).
    pub fn set_client_dir<P: AsRef<Path>>(&mut self, dir: P) -> Result<PathBuf, String> {
        let exe = validate_client_dir(dir.as_ref())?;
        self.client_dir = Some(dir.as_ref().to_path_buf());
        Ok(exe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_selected_client_dir() {
        let tmp = std::env::temp_dir().join("teyvat_config_test");
        let _ = fs::remove_dir_all(&tmp);
        let client_dir = tmp.join("client");
        fs::create_dir_all(&client_dir).expect("create client dir");
        fs::write(client_dir.join("GenshinImpact.exe"), b"").expect("dummy exe");

        let cfg_path = tmp.join("launcher_config.json");
        let mut cfg = LauncherConfig::load_or_default(&cfg_path).expect("load default");
        cfg.set_client_dir(&client_dir).expect("set client dir");
        cfg.save(&cfg_path).expect("save config");

        let loaded = LauncherConfig::load_or_default(&cfg_path).expect("reload");
        assert_eq!(loaded.client_dir.as_deref(), Some(client_dir.as_path()));

        let _ = fs::remove_dir_all(&tmp);
    }
}
