//! Where a native client keeps its Synced indexes: under one directory (the
//! platform cache directory), one Chunk store per Server identity (base URL
//! and pinned certificate) shared by that Server's Databases, and per
//! (User, Database) a small state file holding what is needed to assemble
//! the Synced index again from the Chunk store and to revalidate the Chunk
//! list: the Chunk list, its `ETag`, the Index version, "last synced" and
//! the include-Folded-names choice. Next to it lies the assembled Index
//! file, which is what `search` opens (memory-mapped, like a local Index);
//! the Chunk store is only read to make that file again if it is missing or
//! damaged.
//!
//! Two Servers, or two Users of one Server, never share a state file or see
//! each other's Synced indexes. Users of one Server share its Chunk store:
//! Chunks are named by the hash of their content, and a Synced index only
//! reads the Chunks its own Chunk list names.

use crate::chunk_dir::DirChunkStore;
use crate::chunk_http::{HttpExport, HttpGet};
use crate::chunk_sync::{
    DEFAULT_GC_GRACE, FetchError, SyncError, SyncEvent, SyncOptions, SyncReport, SyncState,
    collect_garbage, sync,
};
use crate::export::{
    AssembleError, ChunkHash, ChunkList, ChunkStore, ChunkStoreError, FoldedNames, SyncedIndex,
    SyncedSource,
};
use crate::fingerprint::Fingerprint;
use crate::fsutil::{atomic_write, with_suffix};
use crate::index::{Index, OpenError};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The state file layout version.
const STATE_FORMAT: u64 = 1;

/// The directory all Synced indexes of one client live in.
#[derive(Clone, Debug)]
pub struct SyncedStorage {
    root: PathBuf,
}

impl SyncedStorage {
    pub fn new(root: impl Into<PathBuf>) -> SyncedStorage {
        SyncedStorage { root: root.into() }
    }

    /// The storage of the Server at `url` (any spelling: it is normalised)
    /// whose certificate is pinned as `pin` (`None` for a certificate the
    /// system roots trust).
    pub fn server(&self, url: &str, pin: Option<&Fingerprint>) -> ServerStorage {
        let source = SyncedSource::new(url, "");
        let identity = format!(
            "{}\n{}",
            source.server(),
            pin.map(|p| p.to_string()).unwrap_or_default()
        );
        ServerStorage {
            dir: self.root.join(key(&identity)),
        }
    }
}

/// A short, file-name-safe name for `text`.
fn key(text: &str) -> String {
    ChunkHash::of(text.as_bytes()).to_hex()[..32].to_string()
}

/// One Server's Chunk store and the state files of its Users.
#[derive(Clone, Debug)]
pub struct ServerStorage {
    dir: PathBuf,
}

impl ServerStorage {
    /// Opens (creating it if need be) the Server's Chunk store.
    pub fn chunks(&self) -> Result<DirChunkStore, ChunkStoreError> {
        DirChunkStore::open(&self.dir.join("chunks"))
    }

    /// The state of `database` for `username`.
    pub fn state(&self, username: &str, database: &str) -> StateFile {
        StateFile {
            path: self
                .dir
                .join("users")
                .join(key(username))
                .join(format!("{database}.json")),
        }
    }

    /// The Databases `username` has a state for, in name order.
    pub fn databases(&self, username: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join("users").join(key(username)))
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".json").map(str::to_string))
            .collect();
        names.sort();
        names
    }

    /// Removes the Chunks of this Server's store that no state file of any of
    /// its Users needs and that were untouched for `grace`
    /// ([`collect_garbage`]); returns how many. Does nothing when a state
    /// file cannot be read (it may need Chunks); one that is not a valid
    /// state needs none.
    pub fn collect_garbage(&self, grace: Duration) -> usize {
        let Ok(live) = self.live_hashes() else {
            return 0;
        };
        let Ok(mut store) = self.chunks() else {
            return 0;
        };
        collect_garbage(&mut store, live, grace)
    }

    /// Forgets the Synced index of `database` for `username`: deletes its
    /// state and its assembled Index file, then removes, at once, the Chunks
    /// its state named that no other state of the Server names. Everything
    /// else in the store is left to [`ServerStorage::collect_garbage`] with
    /// its grace period, so Chunks a sync running in another process has just
    /// written are not touched. Returns how many Chunks it removed; none when
    /// a state cannot be read (it may need Chunks). Fine when there is no
    /// Synced index.
    ///
    /// One race remains: a first sync of another Database, running in another
    /// process, may reuse a Chunk this removes before it has saved its state.
    /// That sync then fails once (the Chunk is missing when it finishes) and
    /// the next run repairs it.
    pub fn forget(&self, username: &str, database: &str) -> Result<usize, StateError> {
        let file = self.state(username, database);
        let own = match file.load() {
            Ok(state) => state.map(|s| s.live_hashes()).unwrap_or_default(),
            // what it needed is unknown: the normal collection decides later
            Err(StateError::Damaged | StateError::Unsupported) => BTreeSet::new(),
            Err(e) => return Err(e),
        };
        file.delete().map_err(StateError::Io)?;
        let Ok(live) = self.live_hashes() else {
            return Ok(0);
        };
        let Ok(mut store) = self.chunks() else {
            return Ok(0);
        };
        let mut removed = 0;
        for hash in own.difference(&live) {
            if store.has(hash).unwrap_or(false) && store.delete(hash).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// The Chunks every stored Synced index of this Server needs.
    fn live_hashes(&self) -> std::io::Result<BTreeSet<ChunkHash>> {
        let mut live = BTreeSet::new();
        let users = match std::fs::read_dir(self.dir.join("users")) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(live),
            Err(e) => return Err(e),
        };
        for user in users {
            let user = user?.path();
            if !user.is_dir() {
                continue;
            }
            for file in std::fs::read_dir(&user)? {
                let file = file?.path();
                if file.extension().is_some_and(|e| e == "json") {
                    match (StateFile { path: file }).load() {
                        Ok(Some(state)) => live.extend(state.live_hashes()),
                        Ok(None) | Err(StateError::Damaged) => {}
                        Err(StateError::Io(e)) => return Err(e),
                        // from a build that may name Chunks this one cannot see
                        Err(e @ StateError::Unsupported) => {
                            return Err(std::io::Error::other(e.to_string()));
                        }
                    }
                }
            }
        }
        Ok(live)
    }
}

/// Why a state file could not be used.
#[derive(Debug)]
pub enum StateError {
    Io(std::io::Error),
    /// The file is not a state of the format this build writes (not JSON, or
    /// not a valid state, and not of a newer format): it names no Chunks.
    Damaged,
    /// The file is a state of a newer format than this build reads. It may
    /// name Chunks this build cannot see.
    Unsupported,
}

impl std::fmt::Display for StateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StateError::Io(e) => e.fmt(f),
            StateError::Damaged => f.write_str("the state file is damaged"),
            StateError::Unsupported => {
                f.write_str("the state file is of a format this version does not read")
            }
        }
    }
}

impl std::error::Error for StateError {}

/// What is kept of one Synced index between runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedState {
    pub list: ChunkList,
    /// The `ETag` the Server sent with `list`, if it sent one.
    pub etag: Option<String>,
    /// Unix seconds.
    pub last_synced: u64,
    pub folded_names: FoldedNames,
}

impl SavedState {
    pub fn index_version(&self) -> u64 {
        self.list.header().index_version
    }

    /// The Chunks the Synced index needs (those of the Folded-name stream
    /// only if it was synced with it).
    pub fn live_hashes(&self) -> BTreeSet<ChunkHash> {
        let folded = match (self.folded_names, self.list.folded()) {
            (FoldedNames::Include, Some(refs)) => refs,
            _ => &[],
        };
        self.list
            .main()
            .iter()
            .chain(folded)
            .map(|c| c.hash)
            .collect()
    }

    /// The Synced index of this state, assembled from `store`.
    pub fn assemble(
        &self,
        source: SyncedSource,
        store: &DirChunkStore,
    ) -> Result<SyncedIndex, AssembleError> {
        SyncedIndex::assemble_with(source, &self.list, store, self.folded_names)
    }
}

/// Why the assembled Index file of a Synced index could not be made or opened.
#[derive(Debug)]
pub enum IndexFileError {
    Assemble(AssembleError),
    Io(std::io::Error),
    Open(OpenError),
}

impl std::fmt::Display for IndexFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexFileError::Assemble(e) => e.fmt(f),
            IndexFileError::Io(e) => e.fmt(f),
            IndexFileError::Open(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for IndexFileError {}

/// A Synced index opened from its Index file.
pub struct OpenedIndex {
    pub index: SyncedIndex,
    /// The file was missing, damaged or of another version, and was made
    /// again from the Chunk store.
    pub reassembled: bool,
}

/// The file holding one (User, Database)'s [`SavedState`].
#[derive(Clone, Debug)]
pub struct StateFile {
    path: PathBuf,
}

impl StateFile {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved state; `None` when there is none.
    pub fn load(&self) -> Result<Option<SavedState>, StateError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StateError::Io(e)),
        };
        parse_state(&bytes).map(Some)
    }

    /// Replaces the state atomically.
    pub fn save(&self, state: &SavedState) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let value = json!({
            "format": STATE_FORMAT,
            "etag": state.etag,
            "last_synced": state.last_synced,
            "folded_names": state.folded_names == FoldedNames::Include,
            "chunk_list": state.list.to_json(),
        });
        atomic_write(&self.path, value.to_string().as_bytes())
    }

    /// Deletes the state and the assembled Index file; fine when there are
    /// none. The Index file goes first: a state without its file is made
    /// whole again by [`StateFile::open_index`].
    pub fn delete(&self) -> std::io::Result<()> {
        let index = self.index_path();
        for path in [with_suffix(&index, ".totals"), index, self.path.clone()] {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// The assembled Index file next to the state.
    pub fn index_path(&self) -> PathBuf {
        self.path.with_extension("index")
    }

    /// Writes the Index file of `state` atomically, assembled from `store`.
    /// Do it before [`StateFile::save`], so a state never lacks its file.
    pub fn store_index(
        &self,
        state: &SavedState,
        store: &DirChunkStore,
    ) -> Result<(), IndexFileError> {
        let bytes = SyncedIndex::index_file_bytes(&state.list, store, state.folded_names)
            .map_err(IndexFileError::Assemble)?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(IndexFileError::Io)?;
        }
        atomic_write(&self.index_path(), &bytes).map_err(IndexFileError::Io)
    }

    /// Opens the Synced index of `state` from its Index file. The Chunk
    /// store of `server` is touched only for a file that is missing, damaged
    /// or not that of `state`: it is made again from the Chunks (once: the
    /// next open finds it whole), which `reassembled` tells.
    pub fn open_index(
        &self,
        server: &ServerStorage,
        state: &SavedState,
        source: SyncedSource,
    ) -> Result<OpenedIndex, IndexFileError> {
        let opened = Index::open(self.index_path()).ok().and_then(|index| {
            SyncedIndex::from_index(
                source.clone(),
                state.list.header(),
                index,
                state.folded_names,
            )
            .ok()
        });
        if let Some(index) = opened {
            return Ok(OpenedIndex {
                index,
                reassembled: false,
            });
        }
        let store = server
            .chunks()
            .map_err(|e| IndexFileError::Io(std::io::Error::other(e.to_string())))?;
        self.store_index(state, &store)?;
        let index = Index::open(self.index_path()).map_err(IndexFileError::Open)?;
        let index = SyncedIndex::from_index(source, state.list.header(), index, state.folded_names)
            .map_err(IndexFileError::Assemble)?;
        Ok(OpenedIndex {
            index,
            reassembled: true,
        })
    }
}

fn parse_state(bytes: &[u8]) -> Result<SavedState, StateError> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| StateError::Damaged)?;
    if v.get("format")
        .and_then(Value::as_u64)
        .is_some_and(|f| f > STATE_FORMAT)
    {
        return Err(StateError::Unsupported);
    }
    read_state(&v).ok_or(StateError::Damaged)
}

fn read_state(v: &Value) -> Option<SavedState> {
    if v.get("format")?.as_u64()? != STATE_FORMAT {
        return None;
    }
    Some(SavedState {
        list: ChunkList::from_json(v.get("chunk_list")?)?,
        etag: match v.get("etag")? {
            Value::Null => None,
            other => Some(other.as_str()?.to_string()),
        },
        last_synced: v.get("last_synced")?.as_u64()?,
        folded_names: v.get("folded_names")?.as_bool()?.into(),
    })
}

/// One Database's sync into a [`ServerStorage`]: what [`sync_stored`] needs
/// to know.
pub struct StoredSync<'a> {
    pub storage: &'a ServerStorage,
    /// The User signed in to the Server.
    pub username: &'a str,
    pub database: &'a str,
    pub source: SyncedSource,
    pub folded_names: FoldedNames,
    /// Unix seconds: the "last synced" of a sync that succeeds.
    pub now: u64,
}

/// Why [`sync_stored`] did not bring the stored Synced index up to date.
#[derive(Debug)]
pub enum StoredSyncError {
    /// The stored state was written by a newer build and is left alone.
    NewerBuild,
    /// The sync engine failed; the previous Synced index is kept.
    Sync(SyncError),
    /// The Server no longer lets the User have the Database: the stored
    /// Synced index and the Chunks only it needed (`removed`) are deleted.
    Withdrawn { removed: usize },
    /// The Synced index could not be stored (or deleted).
    Storage(String),
}

impl std::fmt::Display for StoredSyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoredSyncError::NewerBuild => {
                f.write_str("its Synced index was written by a newer locate64")
            }
            StoredSyncError::Sync(e) => e.fmt(f),
            StoredSyncError::Withdrawn { .. } => f.write_str("access withdrawn"),
            StoredSyncError::Storage(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for StoredSyncError {}

/// Syncs the stored Synced index of one (User, Database) with the Server
/// behind `transport`, as `locate64 remote sync` and the GUI do: revalidates
/// the stored Chunk list, fetches the Chunks the Chunk store lacks, writes the
/// assembled Index file and then the state (so the previous Synced index is
/// what readers open until both are in), and collects the Chunks nothing needs
/// any more. `progress` hears the engine's events.
pub fn sync_stored<T: HttpGet>(
    transport: T,
    job: &StoredSync<'_>,
    progress: &mut dyn FnMut(SyncEvent),
) -> Result<SyncReport, StoredSyncError> {
    let file = job.storage.state(job.username, job.database);
    let mut store = job
        .storage
        .chunks()
        .map_err(|e| StoredSyncError::Storage(e.to_string()))?;
    // a state this build cannot read is as good as none, unless a newer build
    // wrote it: that one stays as it is
    let previous = match file.load() {
        Err(StateError::Unsupported) => return Err(StoredSyncError::NewerBuild),
        other => other.ok().flatten(),
    };
    let http = match previous {
        Some(p) => HttpExport::with_held(transport, job.database, p.etag, p.list),
        None => HttpExport::new(transport, job.database),
    };
    let state = SyncState::new(job.source.clone());
    let result = sync(
        &state,
        &http,
        &http,
        &mut store,
        SyncOptions::new().folded_names(job.folded_names),
        job.now,
        progress,
    );
    match result {
        Ok(report) => {
            let (etag, list) = http.held().ok_or_else(|| {
                StoredSyncError::Storage("the Server's Chunk list was not kept".into())
            })?;
            let saved = SavedState {
                list,
                etag,
                last_synced: job.now,
                folded_names: job.folded_names,
            };
            let failed = |e: &dyn std::fmt::Display| {
                StoredSyncError::Storage(format!("cannot store the Synced index: {e}"))
            };
            // the Index file first, so a state never lacks its file
            file.store_index(&saved, &store).map_err(|e| failed(&e))?;
            file.save(&saved).map_err(|e| failed(&e))?;
            job.storage.collect_garbage(DEFAULT_GC_GRACE);
            Ok(report)
        }
        Err(SyncError::Source(FetchError::AccessWithdrawn)) => {
            // `sync` dropped the Synced index from memory; what is kept on
            // disk goes too, with the Chunks only it needed
            let removed = job
                .storage
                .forget(job.username, job.database)
                .map_err(|e| {
                    StoredSyncError::Storage(format!("cannot delete the Synced index: {e}"))
                })?;
            Err(StoredSyncError::Withdrawn { removed })
        }
        Err(e) => Err(StoredSyncError::Sync(e)),
    }
}

/// The time now in Unix seconds (0 before 1970): the "last synced" of a sync.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
