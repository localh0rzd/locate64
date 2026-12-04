//! The History file: the Queries the user used, one per line, newest last,
//! next to the config file. The model keeps its own copy; the host loads this
//! at startup and rewrites it with the model's list (`StoreHistory`).

use crate::fsio::write_atomic;
use std::path::{Path, PathBuf};

/// The History file.
#[derive(Clone, Debug)]
pub struct HistoryFile {
    path: PathBuf,
}

impl HistoryFile {
    /// The `history` file in `config_dir`, the directory of the config file.
    pub fn in_dir(config_dir: &Path) -> HistoryFile {
        HistoryFile {
            path: config_dir.join("history"),
        }
    }

    /// The stored Queries, most recent first. A missing or unreadable file is
    /// empty History. The model applies the History limit to what it is given.
    pub fn load(&self) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        let mut queries: Vec<String> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect();
        queries.reverse();
        queries
    }

    /// Deletes every stored Query. No file is no History: not an error.
    pub fn clear(&self) -> std::io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Replaces the file with `entries` (most recent first), exactly as given: the
    /// model's list already honours the History limit. A Query that spans lines
    /// cannot be stored and is skipped. The file is replaced atomically.
    pub fn store(&self, entries: &[String]) -> std::io::Result<()> {
        let mut text = String::new();
        for entry in entries.iter().rev().filter(|q| !q.contains(['\n', '\r'])) {
            text.push_str(entry);
            text.push('\n');
        }
        write_atomic(&self.path, text.as_bytes())
    }
}

/// Clears the History file, then runs `forget` (the open search window drops its own copy).
/// If the file cannot be cleared `forget` does not run, so the window keeps what is still
/// stored, and the reason is returned.
// TODO(fluent)
pub fn clear_history(file: &HistoryFile, forget: impl FnOnce()) -> Result<(), String> {
    file.clear()
        .map_err(|e| format!("The History could not be cleared: {e}"))?;
    forget();
    Ok(())
}
