//! The History file: the Queries the user used, one per line, newest last,
//! next to the config file. The model keeps its own copy; the host loads this
//! at startup and appends what the model asks for.

use crate::fsio::write_atomic;
use locate64_core::search_window::HISTORY_LIMIT;
use std::path::{Path, PathBuf};

/// The History file.
#[derive(Clone, Debug)]
pub struct HistoryFile {
    path: PathBuf,
    /// How many Queries are kept (the configured History limit).
    limit: usize,
}

impl HistoryFile {
    /// The `history` file in `config_dir`, the directory of the config file.
    pub fn in_dir(config_dir: &Path) -> HistoryFile {
        HistoryFile {
            path: config_dir.join("history"),
            limit: HISTORY_LIMIT,
        }
    }

    /// The same file, keeping `limit` Queries instead of the default.
    pub fn with_limit(mut self, limit: usize) -> HistoryFile {
        self.limit = limit;
        self
    }

    /// The stored Queries, most recent first. A missing or unreadable file is
    /// empty History.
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
        queries.truncate(self.limit);
        queries
    }

    /// Deletes every stored Query. No file is no History: not an error.
    pub fn clear(&self) -> std::io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Adds `query` as the most recent entry: an equal entry is removed and
    /// only the last `limit` are kept. A Query that spans lines
    /// cannot be stored and is skipped. The file is replaced atomically.
    pub fn append(&self, query: &str) -> std::io::Result<()> {
        if query.contains(['\n', '\r']) {
            return Ok(());
        }
        let mut queries = self.load();
        queries.reverse();
        queries.retain(|q| q != query);
        queries.push(query.to_string());
        let start = queries.len().saturating_sub(self.limit);
        let mut text = queries[start..].join("\n");
        text.push('\n');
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
