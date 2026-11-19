//! Update: scan a Database and store the new Index on disk.
//!
//! Native only. The Index is written to a temporary file and renamed into
//! place, so readers never see a partial file.

use crate::config::DatabaseDef;
use crate::index::{BuildError, IndexBuilder};
use crate::scanner::{ErrorReport, ScanError, scan};
use std::path::{Path, PathBuf};

/// What an Update did.
#[derive(Debug)]
pub struct UpdateReport {
    entries: usize,
    errors: ErrorReport,
    index_path: PathBuf,
}

impl UpdateReport {
    /// Number of Entries in the new Index.
    pub fn entries(&self) -> usize {
        self.entries
    }

    /// Per-path scan errors (the Update still succeeded).
    pub fn errors(&self) -> &ErrorReport {
        &self.errors
    }

    /// Where the Index was stored; open it with [`crate::Index::open`].
    pub fn index_path(&self) -> &Path {
        &self.index_path
    }
}

/// Why an Update failed. The previous Index, if any, is left in place.
#[derive(Debug)]
pub enum UpdateError {
    Scan(ScanError),
    Build(BuildError),
    Io(std::io::Error),
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::Scan(e) => e.fmt(f),
            UpdateError::Build(e) => write!(f, "cannot build index: {e}"),
            UpdateError::Io(e) => write!(f, "cannot write index: {e}"),
        }
    }
}

impl std::error::Error for UpdateError {}

/// The platform data directory for Index files (`<data dir>/locate64`).
pub fn default_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("locate64"))
}

/// Where a Database's Index lives inside `data_dir`.
pub fn index_path(data_dir: &Path, database: &str) -> PathBuf {
    data_dir.join(format!("{database}.l64"))
}

/// Scans the Database's Roots and stores a new Index in `data_dir`.
pub fn update(db: &DatabaseDef, data_dir: &Path) -> Result<UpdateReport, UpdateError> {
    let scanned = scan(db).map_err(UpdateError::Scan)?;
    let scanned_entries = scanned.entries.len();
    let mut builder = IndexBuilder::new();
    for e in scanned.entries {
        builder.add(e);
    }
    let built = builder.build_report().map_err(UpdateError::Build)?;

    std::fs::create_dir_all(data_dir).map_err(UpdateError::Io)?;
    let final_path = index_path(data_dir, db.name());
    let tmp_path = final_path.with_extension("l64.tmp");
    let write = || {
        std::fs::write(&tmp_path, &built.bytes)?;
        std::fs::rename(&tmp_path, &final_path)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        UpdateError::Io(e)
    })?;

    Ok(UpdateReport {
        entries: scanned_entries - built.dropped_collisions,
        errors: scanned.errors,
        index_path: final_path,
    })
}
