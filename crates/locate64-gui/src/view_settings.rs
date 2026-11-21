//! The view settings the host remembers per Database (search-window/13): one
//! JSON file per Database in `view-settings/` next to the config file. The
//! same JSON shape travels with a Saved search.

use crate::fsio::{file_name_for, write_atomic};
use locate64_core::search_window::{
    SourceId, ViewSettings, view_settings_from_json, view_settings_to_json,
};
use std::path::{Path, PathBuf};

/// The per-Database view settings files.
#[derive(Clone, Debug)]
pub struct ViewSettingsStore {
    dir: PathBuf,
}

impl ViewSettingsStore {
    /// The `view-settings` directory in `config_dir`, the directory of the config file.
    pub fn in_dir(config_dir: &Path) -> ViewSettingsStore {
        ViewSettingsStore {
            dir: config_dir.join("view-settings"),
        }
    }

    fn path(&self, database: &SourceId) -> PathBuf {
        self.dir
            .join(format!("{}.json", file_name_for(database.as_str())))
    }

    /// What is stored for `database`; a missing or unreadable file is `None`.
    pub fn load(&self, database: &SourceId) -> Option<ViewSettings> {
        let text = std::fs::read_to_string(self.path(database)).ok()?;
        view_settings_from_json(&serde_json::from_str(&text).ok()?)
    }

    /// Stores `settings` for `database`, replacing the file atomically.
    pub fn store(&self, database: &SourceId, settings: &ViewSettings) -> std::io::Result<()> {
        let text = view_settings_to_json(settings).to_string();
        write_atomic(&self.path(database), text.as_bytes())
    }
}
