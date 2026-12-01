//! A Chunk store in a directory: one file per Chunk, named by its hash.

use crate::export::{ChunkHash, ChunkStore, ChunkStoreError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// How old a temporary file must be before [`DirChunkStore::open`] treats it
/// as left by a crash rather than as another process's write in progress.
const TEMP_GRACE: Duration = Duration::from_secs(3600);

/// Chunks as files in one directory. A `put` writes a temporary file and
/// renames it into place and syncs the directory, so a file under a hash is
/// never partial. Several processes may share the directory: temporary files
/// and Chunks are only removed once they have been idle for a grace period.
/// `get` does not verify: sync and assembly do.
#[derive(Debug, Clone)]
pub struct DirChunkStore {
    dir: PathBuf,
}

fn io(e: std::io::Error) -> ChunkStoreError {
    ChunkStoreError(e.to_string())
}

impl DirChunkStore {
    /// Opens (creating it if need be) the store in `dir`, and removes the
    /// temporary files an interrupted write left, those idle for an hour (a
    /// younger one may be another process's write in progress).
    pub fn open(dir: &Path) -> Result<DirChunkStore, ChunkStoreError> {
        DirChunkStore::open_with_grace(dir, TEMP_GRACE)
    }

    /// [`DirChunkStore::open`] with another idle time for temporary files: a
    /// hook for tests.
    #[doc(hidden)]
    pub fn open_with_grace(dir: &Path, grace: Duration) -> Result<DirChunkStore, ChunkStoreError> {
        std::fs::create_dir_all(dir).map_err(io)?;
        for entry in std::fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') && name.contains(".tmp.") && idle_for(&entry.path(), grace) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(DirChunkStore {
            dir: dir.to_path_buf(),
        })
    }

    fn path(&self, hash: &ChunkHash) -> PathBuf {
        self.dir.join(hash.to_hex())
    }

    /// The size on disk of the Chunk stored under `hash`, if there is one.
    pub fn stored_size(&self, hash: &ChunkHash) -> Option<u64> {
        std::fs::metadata(self.path(hash))
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
    }

    /// The bytes on disk of every stored Chunk (temporary files and other
    /// names do not count). Reads the directory: not for a request's path.
    pub fn stored_bytes(&self) -> Result<u64, ChunkStoreError> {
        let mut total = 0u64;
        for entry in std::fs::read_dir(&self.dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            if canonical_hash(&entry.file_name()).is_some()
                && let Ok(m) = entry.metadata()
                && m.is_file()
            {
                total += m.len();
            }
        }
        Ok(total)
    }
}

/// The hash a file is named after, if the name is the canonical spelling
/// (another spelling would not be found by `has`).
fn canonical_hash(name: &std::ffi::OsStr) -> Option<ChunkHash> {
    name.to_str()
        .and_then(|n| ChunkHash::from_hex(n).filter(|h| h.to_hex() == n))
}

impl ChunkStore for DirChunkStore {
    /// Whether a file exists under the hash; its content is checked by `get`.
    fn has(&self, hash: &ChunkHash) -> Result<bool, ChunkStoreError> {
        Ok(self.path(hash).is_file())
    }

    fn get(&self, hash: &ChunkHash) -> Result<Option<Vec<u8>>, ChunkStoreError> {
        match std::fs::read(self.path(hash)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e)),
        }
    }

    fn put(&mut self, hash: ChunkHash, compressed: Vec<u8>) -> Result<(), ChunkStoreError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let tmp = self.dir.join(format!(
            ".{}.tmp.{}.{}",
            hash.to_hex(),
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let written = std::fs::File::create(&tmp).and_then(|mut f| {
            f.write_all(&compressed)?;
            f.sync_all()?;
            std::fs::rename(&tmp, self.path(&hash))?;
            // make the rename itself durable
            #[cfg(unix)]
            std::fs::File::open(&self.dir)?.sync_all()?;
            Ok(())
        });
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(io(e));
        }
        Ok(())
    }

    fn delete(&mut self, hash: &ChunkHash) -> Result<(), ChunkStoreError> {
        match std::fs::remove_file(self.path(hash)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(e)),
            _ => Ok(()),
        }
    }

    fn list(&self) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        self.list_idle(Duration::ZERO)
    }

    fn list_idle(&self, idle: Duration) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            if let Some(hash) = canonical_hash(&entry.file_name())
                && idle_for(&entry.path(), idle)
            {
                out.push(hash);
            }
        }
        out.sort();
        Ok(out)
    }
}

/// Whether the file was last modified at least `idle` ago (or its time cannot be read).
fn idle_for(path: &Path, idle: Duration) -> bool {
    idle.is_zero()
        || std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| SystemTime::now().duration_since(t).unwrap_or_default())
            .is_none_or(|age| age >= idle)
}
