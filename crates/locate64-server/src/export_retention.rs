//! What the Export cache keeps on disk (see `exports.rs`): one small file per
//! retained Export under `<data_dir>/chunk-lists/`, and `versions.json`, the
//! order in which each Database's Index versions became current.
//!
//! Every write goes through core's `atomic_write` (temporary file, fsync,
//! rename, directory sync). Loading is careful about what it deletes: a file
//! is removed only if it is known to be useless (a temporary file, a file
//! that was read and does not parse, a set of a version that fell out of the
//! last N). A file that cannot be read stays, and a missing or damaged
//! version order is rebuilt, never acted on by deleting.
use locate64_core::ChunkHash;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// (Database, Rule-set identity)
pub(crate) type Key = (String, String);

pub(crate) const VERSIONS_FILE: &str = "versions.json";

/// What the Server keeps of one Export: its Chunk hashes and the stored
/// (compressed) bytes of the Chunks they name.
pub(crate) struct Retained {
    pub hashes: HashSet<ChunkHash>,
    pub bytes: u64,
}

/// The Index versions of each Database, oldest first: the order they became
/// current in (versions are opaque numbers, not increasing).
pub(crate) type Versions = HashMap<String, Vec<u64>>;

/// What an earlier run left.
#[derive(Default)]
pub(crate) struct Loaded {
    pub sets: Vec<(Key, u64, Retained)>,
    pub versions: Versions,
}

pub(crate) struct Retention {
    dir: PathBuf,
    /// Held from taking a snapshot of the version order until it is written,
    /// so that an older snapshot never replaces a newer one.
    writing_versions: Mutex<()>,
}

/// Whether `name` is `<64 lowercase hex digits>.json`, the name of a set file.
fn is_set_file_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|stem| {
        stem.len() == 64 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn parse_set(bytes: &[u8]) -> Option<(Key, u64, Retained)> {
    let v: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let database = v["database"].as_str()?.to_string();
    let identity = v["identity"].as_str()?.to_string();
    let version = v["version"].as_u64()?;
    let bytes = v["bytes"].as_u64()?;
    let hashes = v["hashes"]
        .as_array()?
        .iter()
        .map(|h| ChunkHash::from_hex(h.as_str()?))
        .collect::<Option<HashSet<_>>>()?;
    Some(((database, identity), version, Retained { hashes, bytes }))
}

impl Retention {
    pub fn new(dir: PathBuf) -> Retention {
        Retention {
            dir,
            writing_versions: Mutex::new(()),
        }
    }

    pub fn set_file(&self, key: &Key, version: u64) -> PathBuf {
        let name = blake3::hash(format!("{}\0{}\0{version}", key.0, key.1).as_bytes());
        self.dir.join(format!("{}.json", name.to_hex()))
    }

    pub fn write_set(&self, key: &Key, version: u64, set: &Retained) -> std::io::Result<()> {
        let mut hashes: Vec<String> = set.hashes.iter().map(|h| h.to_hex()).collect();
        hashes.sort();
        let body = serde_json::json!({
            "database": key.0,
            "identity": key.1,
            "version": version,
            "bytes": set.bytes,
            "hashes": hashes,
        });
        std::fs::create_dir_all(&self.dir)?;
        locate64_core::atomic_write(&self.set_file(key, version), body.to_string().as_bytes())
    }

    /// Writes the version order `snapshot` returns. The snapshot is taken
    /// with the writer lock held, so concurrent callers write in the order
    /// they snapshot in and the file ends as the latest snapshot.
    pub fn write_versions(&self, snapshot: impl FnOnce() -> Versions) -> std::io::Result<()> {
        let _writing = self
            .writing_versions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let body = serde_json::to_vec(&snapshot()).map_err(std::io::Error::other)?;
        std::fs::create_dir_all(&self.dir)?;
        locate64_core::atomic_write(&self.dir.join(VERSIONS_FILE), &body)
    }

    pub fn remove(&self, files: &[PathBuf]) {
        for file in files {
            let _ = std::fs::remove_file(file);
        }
    }

    /// The sets and version order earlier runs wrote. Problems go to `log`.
    ///
    /// - A name that is not `<hash>.json` or `versions.json` is a temporary
    ///   file and is deleted.
    /// - A set file that cannot be read is logged and kept; one that was read
    ///   and does not parse is deleted.
    /// - Without a usable `versions.json` nothing is deleted: the order is
    ///   rebuilt from the sets (oldest file first), and the next Update trims
    ///   it.
    /// - With one, a set of a version not among its Database's is deleted.
    pub fn load(&self, log: &dyn Fn(&str)) -> Loaded {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Loaded::default();
        };
        let versions: Option<Versions> = match std::fs::read(self.dir.join(VERSIONS_FILE)) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(v) => Some(v),
                Err(e) => {
                    log(&format!("Export cache: {VERSIONS_FILE} is damaged ({e})"));
                    None
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                log(&format!("Export cache: cannot read {VERSIONS_FILE}: {e}"));
                None
            }
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == VERSIONS_FILE {
                continue;
            }
            if !is_set_file_name(&name) {
                if entry.file_type().is_ok_and(|t| t.is_file()) {
                    let _ = std::fs::remove_file(&path);
                }
                continue;
            }
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) => {
                    log(&format!(
                        "Export cache: cannot read the retained Chunk list {name}: {e}"
                    ));
                    continue;
                }
            };
            match parse_set(&bytes) {
                Some(set) => {
                    let modified = entry.metadata().and_then(|m| m.modified()).ok();
                    found.push((modified, path, set));
                }
                None => {
                    log(&format!(
                        "Export cache: the retained Chunk list {name} is damaged; removed it"
                    ));
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        let rebuilt = versions.is_none();
        let versions = versions.unwrap_or_else(|| {
            found.sort_by_key(|(modified, _, (_, version, _))| (*modified, *version));
            let mut order = Versions::new();
            for (_, _, ((database, _), version, _)) in &found {
                let seen = order.entry(database.clone()).or_default();
                if !seen.contains(version) {
                    seen.push(*version);
                }
            }
            if !found.is_empty() {
                log(&format!(
                    "Export cache: rebuilt the order of the Index versions of {} Databases from {} retained Chunk lists",
                    order.len(),
                    found.len()
                ));
            }
            order
        });
        let mut loaded = Loaded {
            sets: Vec::new(),
            versions,
        };
        for (_, path, (key, version, set)) in found {
            let current = loaded
                .versions
                .get(&key.0)
                .is_some_and(|v| v.contains(&version));
            if current {
                loaded.sets.push((key, version, set));
            } else if !rebuilt {
                let _ = std::fs::remove_file(&path);
            }
        }
        loaded
    }
}
