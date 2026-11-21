//! The History file: the Queries the user used, one per line, newest last,
//! next to the config file. The model keeps its own copy; the host loads this
//! at startup and appends what the model asks for.

use locate64_core::search_window::HISTORY_LIMIT;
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
        queries.truncate(HISTORY_LIMIT);
        queries
    }

    /// Adds `query` as the most recent entry: an equal entry is removed and
    /// only the last [`HISTORY_LIMIT`] are kept. A Query that spans lines
    /// cannot be stored and is skipped. The file is replaced atomically.
    pub fn append(&self, query: &str) -> std::io::Result<()> {
        if query.contains(['\n', '\r']) {
            return Ok(());
        }
        let mut queries = self.load();
        queries.reverse();
        queries.retain(|q| q != query);
        queries.push(query.to_string());
        let start = queries.len().saturating_sub(HISTORY_LIMIT);
        let mut text = queries[start..].join("\n");
        text.push('\n');
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}
