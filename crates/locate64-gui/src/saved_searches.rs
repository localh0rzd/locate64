//! The local Saved searches file next to the config. The JSON of one entry is
//! the model's (`saved_search_to_json`), shared with the Server and the web UI.

use crate::fsio::write_atomic;
use locate64_core::search_window::{
    SavedSearch, SavedSearchStore, saved_search_from_json, saved_search_to_json,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The local Saved searches: `saved-searches.json` in the config directory,
/// an array of `{name, query, view_settings}` in the order they were first saved.
#[derive(Clone, Debug)]
pub struct LocalSavedSearches {
    path: PathBuf,
}

impl LocalSavedSearches {
    /// The file in `config_dir`, the directory of the config file.
    pub fn in_dir(config_dir: &Path) -> LocalSavedSearches {
        LocalSavedSearches {
            path: config_dir.join("saved-searches.json"),
        }
    }

    /// The raw entries of the file; none when it does not exist.
    fn read_items(&self) -> Result<Vec<Value>, String> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.to_string()),
        };
        let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        match value {
            Value::Array(items) => Ok(items),
            _ => Err("not an array".into()),
        }
    }

    fn understood(items: &[Value]) -> Vec<SavedSearch> {
        items
            .iter()
            .filter_map(|v| saved_search_from_json(SavedSearchStore::Local, v, None))
            .collect()
    }

    /// The stored Saved searches, and how many entries were skipped: those
    /// not understood, or one for a file that cannot be read at all (which
    /// has no Saved searches). A missing file has none and skips none.
    pub fn load(&self) -> (Vec<SavedSearch>, u64) {
        match self.read_items() {
            Ok(items) => {
                let found = Self::understood(&items);
                let skipped = (items.len() - found.len()) as u64;
                (found, skipped)
            }
            Err(_) => (Vec::new(), 1),
        }
    }

    /// Saves `search`: replaces the one with the same name in place, or adds
    /// it at the end. A file that cannot be read, or has an entry that was
    /// not understood, is left alone and the save fails, so it is never
    /// rewritten without something the user stored.
    pub fn upsert(&self, search: &SavedSearch) -> std::io::Result<()> {
        let items = self.read_items().map_err(std::io::Error::other)?;
        let mut all = Self::understood(&items);
        if all.len() != items.len() {
            return Err(std::io::Error::other(
                "the Saved searches file has an entry that is not understood",
            ));
        }
        match all.iter_mut().find(|s| s.name == search.name) {
            Some(existing) => *existing = search.clone(),
            None => all.push(search.clone()),
        }
        let items: Vec<Value> = all.iter().map(saved_search_to_json).collect();
        write_atomic(&self.path, Value::Array(items).to_string().as_bytes())
    }
}
