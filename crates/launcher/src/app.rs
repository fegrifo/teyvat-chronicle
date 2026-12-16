use std::path::Path;
use teyvat_core::{
    export_campaign_dat, import_campaign_dat, skip_active_quest, CampaignProfile, CampaignStore,
    CoreError, TimelinePhase,
};

/// High-level state controller backing both CLI and future GUI (`egui`/`iced`) frontends.
pub struct LauncherAppState {
    pub store: CampaignStore,
    pub active_campaign_id: Option<i64>,
    pub lan_mode: bool,
}

impl LauncherAppState {
    /// Open or initialize the launcher state from a SQLite WAL database path.
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self, CoreError> {
        let store = CampaignStore::open(db_path)?;
        let active_campaign_id = store.list_campaigns()?.first().map(|c| c.id);
        Ok(Self {
            store,
            active_campaign_id,
            lan_mode: false,
        })
    }

    /// Create a new campaign and select it as active.
    pub fn new_campaign(&mut self, player_name: &str) -> Result<CampaignProfile, CoreError> {
        let created = self.store.create_campaign(player_name)?;
        self.active_campaign_id = Some(created.id);
        Ok(created)
    }

    /// Delete the currently active campaign and select the next available one, if any.
    pub fn delete_active_campaign(&mut self) -> Result<bool, CoreError> {
        let Some(id) = self.active_campaign_id else {
            return Ok(false);
        };
        let deleted = self.store.delete_campaign(id)?;
        if deleted {
            self.active_campaign_id = self.store.list_campaigns()?.first().map(|c| c.id);
        }
        Ok(deleted)
    }

    /// Trigger the dialogue/quest skip hotkey (`F9` / `/skip`) on the active campaign.
    pub fn trigger_skip_hotkey(&self) -> Result<Option<u32>, CoreError> {
        let Some(id) = self.active_campaign_id else {
            return Ok(None);
        };
        skip_active_quest(&self.store, id)
    }

    /// Export the active campaign to a portable `.dat` file.
    pub fn export_active_dat<P: AsRef<Path>>(&self, out_path: P) -> Result<(), CoreError> {
        let id = self
            .active_campaign_id
            .ok_or(CoreError::CampaignNotFound(0))?;
        export_campaign_dat(&self.store, id, out_path)
    }

    /// Import a `.dat` snapshot and set it as the active campaign.
    pub fn import_dat<P: AsRef<Path>>(&mut self, in_path: P) -> Result<i64, CoreError> {
        let id = import_campaign_dat(&self.store, in_path)?;
        self.active_campaign_id = Some(id);
        Ok(id)
    }

    /// Advance the active campaign to the next chronological `TimelinePhase` in the catalog.
    pub fn advance_active_phase(&self) -> Result<Option<TimelinePhase>, CoreError> {
        let Some(id) = self.active_campaign_id else {
            return Ok(None);
        };
        let Some(profile) = self.store.get_campaign(id)? else {
            return Ok(None);
        };
        let catalog = TimelinePhase::catalog();
        let cur_ord = profile.phase.ordinal();
        let Some(next) = catalog.into_iter().find(|p| p.ordinal() > cur_ord) else {
            return Ok(None);
        };
        self.store.set_campaign_phase(id, &next)?;
        Ok(Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use teyvat_core::QuestRecord;

    #[test]
    fn launcher_app_state_manages_campaigns_skip_and_dat() {
        let tmp = std::env::temp_dir().join("teyvat_launcher_app_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create dir");

        let db_path = tmp.join("campaigns.db");
        let dat_path = tmp.join("save.dat");

        let mut app = LauncherAppState::open(&db_path).expect("open app");
        let profile = app.new_campaign("Aether").expect("new campaign");
        app.store
            .upsert_quest(
                profile.id,
                &QuestRecord {
                    quest_id: 35102,
                    main_quest_id: 351,
                    state: 2,
                    progress_json: "{}".to_string(),
                },
            )
            .expect("upsert quest");

        assert_eq!(app.trigger_skip_hotkey().expect("skip"), Some(35102));
        app.export_active_dat(&dat_path).expect("export dat");
        let imported_id = app.import_dat(&dat_path).expect("import dat");
        assert_eq!(app.active_campaign_id, Some(imported_id));

        let _ = fs::remove_dir_all(&tmp);
    }
}
