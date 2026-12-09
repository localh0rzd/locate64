//! Exports and Chunks for sync (ADR-0004, ADR-0007): the caller's Chunk list
//! at `GET /api/v1/databases/{name}/export` and its Chunks at
//! `GET /api/v1/chunks/{hash}`.
//!
//! An Export is built lazily, once per (Database, Index version, Rule-set
//! identity): concurrent first requests wait on one build, and Users with
//! identical rules share the Chunk list and the stored Chunks.
//!
//! What the Server keeps of an Export is its *retained set*: the hashes of
//! its Chunk list and the stored bytes they stand for. Retained sets are kept
//! for the last N Index versions of each Database, written next to `chunks/`
//! (in `chunk-lists/`, see `export_retention`) and read again at start. A
//! Chunk is served only when it is in a retained set of a Rule set the caller
//! has now on some Database, and garbage collection keeps exactly the Chunks
//! in some retained set (older than a grace period, so a Chunk a build just
//! wrote is safe). The JSON of a Chunk list is a cache on top, rebuilt on
//! request.
//!
//! The cap (`export_cache_bytes`) is on the stored Chunk bytes the retained
//! sets reference, summed over every Rule set's retained versions (a Chunk
//! two versions share counts twice, so the figure over-counts a little).
//! Over it, the least recently used Rule set's Exports are dropped entirely
//! and a collection removes their Chunks at once, so the cap bounds the disk
//! (up to the grace period). A Rule set with a build in flight, or used
//! within the grace period, is never dropped, so with a long grace period and
//! many active Rule sets the Chunk store can exceed the cap for that long. A
//! single Export bigger than the cap stays. The cap is checked after a build,
//! after an Update and at start.
//!
//! A Chunk that is not served is a 404, which does not tell whether it
//! exists. The one exception: a client that names the Chunk list it works
//! from (the `Locate64-Chunk-List` header, the list's own `ETag`) and proves
//! it is the caller's own Rule set (the keyed tag) is told `410 version_gone`
//! if the Server retains that version of none of the Databases the tag
//! matches, so it fetches the current list. (A custom header: `If-Match` is a
//! precondition, which a browser's Fetch makes uncacheable.)
use crate::access::Visibility;
use crate::api::{AppState, Shared};
use crate::auth::AuthUser;
use crate::clock::Clock;
use crate::error::ApiError;
use crate::export_retention::{Key, Loaded, Retained, Retention};
use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use locate64_core::{ChunkHash, ChunkList, ChunkStore, ChunkStoreError, DirChunkStore, RuleSet};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tokio::sync::{OnceCell, RwLock};

/// The header a client names the Chunk list it works from in, on a Chunk
/// request.
const CHUNK_LIST_HEADER: HeaderName = HeaderName::from_static("locate64-chunk-list");

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/databases/{name}/export", get(export))
        .route("/api/v1/chunks/{hash}", get(chunk))
}

/// What a test may hook into the Export service: called with the Database's
/// name.
#[derive(Clone)]
pub struct ExportHook(pub Arc<dyn Fn(&str) + Send + Sync>);

impl std::fmt::Debug for ExportHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExportHook")
    }
}

/// One Export: its Chunk list, and the list's JSON, kept so a repeat request
/// costs no encoding.
struct Built {
    list: ChunkList,
    body: String,
    retained: Arc<Retained>,
}

type Cell = Arc<OnceCell<Arc<Built>>>;

/// One Index version of a Rule set's Export.
#[derive(Default)]
struct Slot {
    retained: Option<Arc<Retained>>,
    cell: Cell,
}

/// The Exports of one Rule set on one Database, by Index version.
#[derive(Default)]
struct Identity {
    slots: BTreeMap<u64, Slot>,
    /// Orders use for the LRU choice.
    used: u64,
    /// Clock seconds of the last use.
    last_used: u64,
    /// Builds in flight.
    building: usize,
}

impl Identity {
    fn bytes(&self) -> u64 {
        self.slots
            .values()
            .filter_map(|s| s.retained.as_ref())
            .map(|r| r.bytes)
            .sum()
    }

    fn retains(&self, version: u64) -> bool {
        self.slots
            .get(&version)
            .is_some_and(|s| s.retained.is_some())
    }
}

#[derive(Default)]
struct State {
    ids: HashMap<Key, Identity>,
    /// The Index versions of each Database, oldest first.
    versions: crate::export_retention::Versions,
}

impl State {
    /// Every retained Export: its key, Index version and set.
    fn retained(&self) -> impl Iterator<Item = (&Key, u64, &Arc<Retained>)> {
        self.ids.iter().flat_map(|(k, id)| {
            id.slots
                .iter()
                .filter_map(move |(v, s)| Some((k, *v, s.retained.as_ref()?)))
        })
    }

    fn total_bytes(&self) -> u64 {
        self.ids.values().map(Identity::bytes).sum()
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Counts a build in flight for its Rule set until dropped.
struct BuildGuard {
    state: Arc<Mutex<State>>,
    key: Key,
}

impl Drop for BuildGuard {
    fn drop(&mut self) {
        if let Some(id) = lock(&self.state).ids.get_mut(&self.key) {
            id.building = id.building.saturating_sub(1);
        }
    }
}

/// What the cache is allowed to keep.
#[derive(Clone, Copy, Debug)]
pub struct ExportLimits {
    /// Stored Chunk bytes the retained sets of all Rule sets reference
    /// together, at least 1.
    pub cache_bytes: u64,
    /// Index versions per Database whose Exports are retained, at least 1.
    pub retained_versions: usize,
    /// How long a Chunk, or a Rule set's Exports, must be untouched before
    /// garbage collection or eviction may remove them.
    pub gc_grace: Duration,
}

impl From<&crate::SearchSettings> for ExportLimits {
    fn from(s: &crate::SearchSettings) -> ExportLimits {
        ExportLimits {
            cache_bytes: s.export_cache_bytes.max(1),
            retained_versions: s.export_retained_versions.max(1),
            gc_grace: s.export_gc_grace,
        }
    }
}

/// What the Export cache tells time by.
#[derive(Clone)]
pub struct ExportEnv {
    pub clock: Arc<dyn Clock>,
    /// Evictions are logged at most this often (seconds of `clock`).
    pub log_interval: u64,
}

/// What the cache holds and has done, for logs and the metrics endpoint.
#[derive(Clone, Copy, Debug)]
pub struct ExportStats {
    pub capacity_bytes: u64,
    /// Retained Exports (one per Rule set, Database and Index version).
    pub entries: usize,
    /// Stored Chunk bytes the retained Exports reference.
    pub bytes: u64,
    pub builds: u64,
    pub evictions: u64,
    pub chunk_store_bytes: u64,
    pub chunks_served: u64,
    pub chunks_collected: u64,
}

#[derive(Default)]
struct Counters {
    builds: AtomicU64,
    evictions: AtomicU64,
    chunks_served: AtomicU64,
    chunks_collected: AtomicU64,
}

/// When evictions were last logged, and how many that report did not cover.
#[derive(Default)]
struct EvictionLog {
    last_logged: Option<u64>,
    unreported: u64,
}

/// The directory Chunk store shared by every Export, opened once. A handle
/// is a cheap copy: each `put` is atomic on disk and `get` only reads, so
/// building an Export and serving a Chunk need no lock.
struct SharedStore {
    dir: PathBuf,
    open: OnceLock<DirChunkStore>,
}

impl SharedStore {
    fn handle(&self) -> Result<DirChunkStore, ChunkStoreError> {
        if let Some(store) = self.open.get() {
            return Ok(store.clone());
        }
        let store = DirChunkStore::open(&self.dir)?;
        Ok(self.open.get_or_init(|| store).clone())
    }
}

fn sub_saturating(counter: &AtomicU64, n: u64) {
    let mut current = counter.load(Ordering::Relaxed);
    while let Err(seen) = counter.compare_exchange_weak(
        current,
        current.saturating_sub(n),
        Ordering::Relaxed,
        Ordering::Relaxed,
    ) {
        current = seen;
    }
}

/// The Chunk store, keeping a running count of the bytes it holds (the
/// metrics and the logs read it, nothing walks the directory for them).
struct CountingStore {
    inner: DirChunkStore,
    bytes: Arc<AtomicU64>,
}

impl ChunkStore for CountingStore {
    fn has(&self, hash: &ChunkHash) -> Result<bool, ChunkStoreError> {
        self.inner.has(hash)
    }

    fn get(&self, hash: &ChunkHash) -> Result<Option<Vec<u8>>, ChunkStoreError> {
        self.inner.get(hash)
    }

    fn put(&mut self, hash: ChunkHash, compressed: Vec<u8>) -> Result<(), ChunkStoreError> {
        let before = self.inner.stored_size(&hash).unwrap_or(0);
        self.inner.put(hash, compressed)?;
        let after = self.inner.stored_size(&hash).unwrap_or(0);
        if after >= before {
            self.bytes.fetch_add(after - before, Ordering::Relaxed);
        } else {
            sub_saturating(&self.bytes, before - after);
        }
        Ok(())
    }

    fn delete(&mut self, hash: &ChunkHash) -> Result<(), ChunkStoreError> {
        let size = self.inner.stored_size(hash);
        self.inner.delete(hash)?;
        if let Some(size) = size {
            sub_saturating(&self.bytes, size);
        }
        Ok(())
    }

    fn list(&self) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        self.inner.list()
    }

    fn list_idle(&self, idle: Duration) -> Result<Vec<ChunkHash>, ChunkStoreError> {
        self.inner.list_idle(idle)
    }
}

/// The Export cache and the Chunk store behind it.
pub struct Exports {
    store: SharedStore,
    /// Bytes the Chunk store holds: counted once at start, then adjusted by
    /// every Chunk a build stores and every one a collection removes.
    store_bytes: Arc<AtomicU64>,
    data_dir: PathBuf,
    /// Where the retained sets and the version order are written.
    retention: Arc<Retention>,
    /// Keys the Rule-set part of an ETag, read (or made) on first use.
    etag_key: OnceLock<[u8; 32]>,
    /// Held while the key is read or made, so that two first requests do
    /// not see a half-written file.
    key_init: Mutex<()>,
    state: Arc<Mutex<State>>,
    /// Builds hold it shared until their retained set is registered; garbage
    /// collection, eviction and forgetting a Database hold it exclusively, so
    /// none of them reads or removes retained sets between a build reusing a
    /// stored Chunk and the set that names it being registered.
    gate: Arc<RwLock<()>>,
    limits: ExportLimits,
    tick: AtomicU64,
    counters: Arc<Counters>,
    eviction_log: Mutex<EvictionLog>,
    env: ExportEnv,
    requested: Option<ExportHook>,
    before_build: Option<ExportHook>,
}

impl Exports {
    pub fn new(
        data_dir: &FsPath,
        limits: ExportLimits,
        env: ExportEnv,
        requested: Option<ExportHook>,
        before_build: Option<ExportHook>,
    ) -> Exports {
        let retention = Arc::new(Retention::new(data_dir.join("chunk-lists")));
        let Loaded { sets, versions } = retention.load();
        let mut state = State {
            versions,
            ..State::default()
        };
        for (key, version, set) in sets {
            state
                .ids
                .entry(key)
                .or_default()
                .slots
                .entry(version)
                .or_default()
                .retained = Some(Arc::new(set));
        }
        Exports {
            store: SharedStore {
                dir: data_dir.join("chunks"),
                open: OnceLock::new(),
            },
            store_bytes: Arc::default(),
            data_dir: data_dir.to_path_buf(),
            retention,
            etag_key: OnceLock::new(),
            key_init: Mutex::new(()),
            state: Arc::new(Mutex::new(state)),
            gate: Arc::default(),
            limits,
            tick: AtomicU64::new(0),
            counters: Arc::default(),
            eviction_log: Mutex::default(),
            env,
            requested,
            before_build,
        }
    }

    /// Before the Server serves: counts the Chunk store's bytes once (on the
    /// blocking pool) and drops Exports over the cap, as a lower cap than the
    /// last run's may have left them.
    pub async fn start(&self) {
        match self.store.handle() {
            Ok(store) => {
                if let Ok(Ok(bytes)) =
                    crate::task::spawn_blocking(move || store.stored_bytes()).await
                {
                    self.store_bytes.store(bytes, Ordering::Relaxed);
                }
            }
            Err(e) => tracing::warn!("Export cache: cannot open the Chunk store: {e}"),
        }
        self.evict_over_cap(None).await;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Marks the Rule set as just used.
    fn touch(&self, state: &mut State, key: &Key) {
        if let Some(id) = state.ids.get_mut(key) {
            id.used = self.tick.fetch_add(1, Ordering::Relaxed);
            id.last_used = self.env.clock.now();
        }
    }

    /// A built Export, if there is one for the pair.
    fn cached(&self, database: &str, identity: &str, version: u64) -> Option<Arc<Built>> {
        let key = (database.to_string(), identity.to_string());
        let mut state = self.state();
        let built = state
            .ids
            .get(&key)?
            .slots
            .get(&version)?
            .cell
            .get()?
            .clone();
        self.touch(&mut state, &key);
        Some(built)
    }

    /// The Export of `index` for `rules`, built on first request. Callers
    /// asking for the same pair meanwhile wait for that one build; a failed
    /// build is not kept. The build runs in a task of its own, so it
    /// finishes (and is kept) even if every caller has gone.
    async fn get(
        &self,
        database: &str,
        index: Arc<locate64_core::Index>,
        rules: RuleSet,
    ) -> Result<Arc<Built>, ApiError> {
        let identity = rules.identity();
        let version = index.version();
        if let Some(hook) = &self.requested {
            (hook.0)(database);
        }
        if let Some(built) = self.cached(database, &identity, version) {
            tracing::debug!(
                "Export cache: hit for `{database}`, Rule set {}, Index version {version}",
                crate::access::short_identity(&identity)
            );
            return Ok(built);
        }
        let key: Key = (database.to_string(), identity);
        let cell = {
            let mut state = self.state();
            let id = state.ids.entry(key.clone()).or_default();
            id.building += 1;
            let cell = id.slots.entry(version).or_default().cell.clone();
            self.touch(&mut state, &key);
            cell
        };
        let guard = BuildGuard {
            state: self.state.clone(),
            key: key.clone(),
        };
        let store = CountingStore {
            inner: self.store.handle().map_err(|_| ApiError::internal())?,
            bytes: self.store_bytes.clone(),
        };
        let hook = self.before_build.clone();
        let (gate, counters, state) =
            (self.gate.clone(), self.counters.clone(), self.state.clone());
        let retention = self.retention.clone();
        let task_key = key.clone();
        let built = crate::task::spawn(async move {
            let _guard = guard;
            let _building = gate.read_owned().await;
            let name = task_key.0.clone();
            let persist_key = task_key.clone();
            let built = cell
                .get_or_try_init(|| async move {
                    crate::task::spawn_blocking(move || {
                        if let Some(hook) = hook {
                            (hook.0)(&name);
                        }
                        let timer = std::time::Instant::now();
                        let built = build(&index, &rules, store)?;
                        tracing::debug!(
                            "Export cache: built `{}`, Rule set {}, Index version {version} in {} ms",
                            persist_key.0,
                            crate::access::short_identity(&persist_key.1),
                            timer.elapsed().as_millis()
                        );
                        counters.builds.fetch_add(1, Ordering::Relaxed);
                        if let Err(e) = retention.write_set(&persist_key, version, &built.retained)
                        {
                            tracing::warn!("Export cache: cannot write a retained Chunk list: {e}");
                        }
                        Ok::<_, ApiError>(built)
                    })
                    .await
                    .map_err(|_| ApiError::internal())?
                })
                .await
                .cloned()?;
            // from here on its Chunks are protected from collection
            let mut state = lock(&state);
            if let Some(slot) = state
                .ids
                .get_mut(&task_key)
                .and_then(|id| id.slots.get_mut(&version))
            {
                slot.retained = Some(built.retained.clone());
            }
            Ok::<_, ApiError>(built)
        })
        .await
        .map_err(|_| ApiError::internal())??;
        self.evict_over_cap(Some(&key)).await;
        Ok(built)
    }

    /// Drops the Exports of least recently used Rule sets (see
    /// [`Exports::evict_locked`]) if the cap is exceeded, with the gate held
    /// so that no build is registering a set meanwhile, then collects the
    /// Chunks nothing retained names any more.
    async fn evict_over_cap(&self, keep: Option<&Key>) {
        if self.state().total_bytes() <= self.limits.cache_bytes {
            return;
        }
        let collecting = self.gate.write().await;
        let (evicted, files) = {
            let mut state = self.state();
            self.evict_locked(&mut state, keep)
        };
        if evicted == 0 {
            return;
        }
        let removed = self.settle(files, false).await;
        drop(collecting);
        self.note_evicted(evicted);
        self.note_collected(removed);
    }

    /// Removes from `state`, until it fits the cap, the Exports of the least
    /// recently used Rule sets, never `keep`'s, one with a build in flight or
    /// one used within the grace period. Returns how many Rule sets went and
    /// their set files (to remove with the gate still held).
    fn evict_locked(&self, state: &mut State, keep: Option<&Key>) -> (u64, Vec<PathBuf>) {
        let mut total = state.total_bytes();
        if total <= self.limits.cache_bytes {
            return (0, Vec::new());
        }
        let now = self.env.clock.now();
        let grace = self.limits.gc_grace.as_secs();
        // one Export stays however small the cap: the named one, else the
        // most recently used
        let keep = keep.cloned().or_else(|| {
            state
                .ids
                .iter()
                .max_by_key(|(_, id)| id.used)
                .map(|(k, _)| k.clone())
        });
        let mut candidates: Vec<(u64, Key, u64)> = state
            .ids
            .iter()
            .filter(|(k, id)| {
                Some(*k) != keep.as_ref()
                    && id.building == 0
                    && now.saturating_sub(id.last_used) >= grace
            })
            .map(|(k, id)| (id.used, k.clone(), id.bytes()))
            .collect();
        candidates.sort();
        let (mut evicted, mut files) = (0u64, Vec::new());
        for (_, key, bytes) in candidates {
            if total <= self.limits.cache_bytes {
                break;
            }
            if let Some(id) = state.ids.remove(&key) {
                tracing::debug!(
                    "Export cache: evicted Export of `{}`, Rule set {} ({bytes} stored Chunk bytes)",
                    key.0,
                    crate::access::short_identity(&key.1)
                );
                files.extend(id.slots.keys().map(|v| self.retention.set_file(&key, *v)));
            }
            total -= bytes;
            evicted += 1;
        }
        (evicted, files)
    }

    fn note_evicted(&self, evicted: u64) {
        self.counters
            .evictions
            .fetch_add(evicted, Ordering::Relaxed);
        self.report_evictions(evicted);
    }

    fn note_collected(&self, removed: usize) {
        self.counters
            .chunks_collected
            .fetch_add(removed as u64, Ordering::Relaxed);
    }

    /// With the gate held exclusively: removes `files`, optionally writes
    /// the version order, and deletes the Chunks that no retained set of any
    /// Database names and that are older than the grace period. Runs on the
    /// blocking pool; a Chunk store that cannot be opened is logged and does
    /// not stop the rest. Returns how many Chunks it deleted.
    async fn settle(&self, files: Vec<PathBuf>, write_versions: bool) -> usize {
        let live: Vec<ChunkHash> = self
            .state()
            .retained()
            .flat_map(|(_, _, r)| r.hashes.iter().copied())
            .collect();
        let store = self.store.handle();
        let (retention, state, bytes, grace) = (
            self.retention.clone(),
            self.state.clone(),
            self.store_bytes.clone(),
            self.limits.gc_grace,
        );
        crate::task::spawn_blocking(move || {
            retention.remove(&files);
            if write_versions
                && let Err(e) = retention.write_versions(|| lock(&state).versions.clone())
            {
                tracing::warn!("Export cache: cannot write the Index versions kept: {e}");
            }
            match store {
                Ok(inner) => {
                    let mut store = CountingStore { inner, bytes };
                    locate64_core::collect_garbage(&mut store, live, grace)
                }
                Err(e) => {
                    tracing::warn!("Export cache: cannot open the Chunk store to collect: {e}");
                    0
                }
            }
        })
        .await
        .unwrap_or(0)
    }

    /// Logs the evictions since the last report, unless one was logged
    /// within the interval; `new` more have just happened.
    fn report_evictions(&self, new: u64) {
        let mut log = self.eviction_log.lock().unwrap_or_else(|e| e.into_inner());
        log.unreported += new;
        if log.unreported == 0 {
            return;
        }
        let now = self.env.clock.now();
        if log
            .last_logged
            .is_some_and(|t| now.saturating_sub(t) < self.env.log_interval)
        {
            return;
        }
        log.last_logged = Some(now);
        let (entries, bytes) = {
            let state = self.state();
            (state.retained().count(), state.total_bytes())
        };
        tracing::info!(
            "Export cache: evicted the Exports of {} least recently used Rule sets since the last report; {entries} Exports ({bytes} stored Chunk bytes) kept, {} evictions in total",
            log.unreported,
            self.counters.evictions.load(Ordering::Relaxed)
        );
        log.unreported = 0;
    }

    /// Notes that `version` is the current Index version of `database`
    /// (a request found it so), so that it counts among the last N even if
    /// no Update of this process wrote it.
    pub(crate) fn note_current(&self, database: &str, version: u64) {
        {
            let mut state = self.state();
            let seen = state.versions.entry(database.to_string()).or_default();
            if seen.contains(&version) {
                return;
            }
            seen.push(version);
        }
        if let Err(e) = self
            .retention
            .write_versions(|| self.state().versions.clone())
        {
            tracing::warn!("Export cache: cannot write the Index versions kept: {e}");
        }
    }

    /// A Database was deleted: forgets its Exports and versions, files
    /// included (its Chunks go at the next collection).
    pub(crate) async fn forget_database(&self, database: &str) {
        let _gate = self.gate.write().await;
        let files: Vec<PathBuf> = {
            let mut state = self.state();
            let keys: Vec<Key> = state
                .ids
                .keys()
                .filter(|k| k.0 == database)
                .cloned()
                .collect();
            let files = keys
                .iter()
                .filter_map(|k| state.ids.remove(k).map(|id| (k, id)))
                .flat_map(|(k, id)| {
                    id.slots
                        .into_keys()
                        .map(|v| self.retention.set_file(k, v))
                        .collect::<Vec<_>>()
                })
                .collect();
            state.versions.remove(database);
            files
        };
        let (retention, state) = (self.retention.clone(), self.state.clone());
        let _ = crate::task::spawn_blocking(move || {
            retention.remove(&files);
            if let Err(e) = retention.write_versions(|| lock(&state).versions.clone()) {
                tracing::warn!("Export cache: cannot write the Index versions kept: {e}");
            }
        })
        .await;
    }

    /// After an Update of `database` wrote `version`, now its current one:
    /// retains the Exports of the last N versions of the Database, drops
    /// Exports over the cap, then deletes the Chunks that no retained Export
    /// of any Database names and that are older than the grace period. It
    /// waits for builds in progress and holds new ones back while it runs,
    /// which is what keeps it from deleting a Chunk a build is reusing.
    pub async fn after_update(&self, database: &str, version: u64) {
        let collecting = self.gate.write().await;
        let (files, evicted) = {
            let mut state = self.state();
            let seen = state.versions.entry(database.to_string()).or_default();
            seen.retain(|v| *v != version);
            seen.push(version);
            let from = seen.len().saturating_sub(self.limits.retained_versions);
            seen.drain(..from);
            let keep: BTreeSet<u64> = seen.iter().copied().collect();
            let mut files = Vec::new();
            for (key, id) in state.ids.iter_mut().filter(|(k, _)| k.0 == database) {
                id.slots.retain(|v, _| {
                    let kept = keep.contains(v);
                    if !kept {
                        files.push(self.retention.set_file(key, *v));
                    }
                    kept
                });
            }
            state
                .ids
                .retain(|_, id| !id.slots.is_empty() || id.building > 0);
            let (evicted, more) = self.evict_locked(&mut state, None);
            files.extend(more);
            (files, evicted)
        };
        let removed = self.settle(files, true).await;
        drop(collecting);
        self.note_evicted(evicted);
        self.note_collected(removed);
        let s = self.stats();
        tracing::info!(
            "Export cache: Update of `{database}` (Index version {version}) removed {removed} unused Chunks; {} Exports ({} stored Chunk bytes) retained, Chunk store {} bytes; {} Exports built and {} Chunks served so far",
            s.entries,
            s.bytes,
            s.chunk_store_bytes,
            s.builds,
            s.chunks_served
        );
    }

    pub(crate) fn served_chunk(&self) {
        self.counters.chunks_served.fetch_add(1, Ordering::Relaxed);
    }

    /// The numbers for the metrics endpoint and the logs.
    pub fn stats(&self) -> ExportStats {
        self.report_evictions(0);
        let (entries, bytes) = {
            let state = self.state();
            (state.retained().count(), state.total_bytes())
        };
        ExportStats {
            capacity_bytes: self.limits.cache_bytes,
            entries,
            bytes,
            builds: self.counters.builds.load(Ordering::Relaxed),
            evictions: self.counters.evictions.load(Ordering::Relaxed),
            chunk_store_bytes: self.store_bytes.load(Ordering::Relaxed),
            chunks_served: self.counters.chunks_served.load(Ordering::Relaxed),
            chunks_collected: self.counters.chunks_collected.load(Ordering::Relaxed),
        }
    }

    /// The keyed tag of a Rule set's identity: the secret part of an ETag.
    /// The identity alone is an unkeyed hash of the rules' paths, which a
    /// restricted User could use to confirm guesses of hidden folder names,
    /// so it never leaves the Server. The key is a secret in the data
    /// directory, made on first use.
    fn tag(&self, rules: &RuleSet) -> Result<String, ApiError> {
        let key = match self.etag_key.get() {
            Some(key) => *key,
            None => {
                let _init = self.key_init.lock().unwrap_or_else(|e| e.into_inner());
                let key = read_or_make_key(&self.data_dir).map_err(|_| ApiError::internal())?;
                *self.etag_key.get_or_init(|| key)
            }
        };
        Ok(blake3::keyed_hash(&key, rules.identity().as_bytes())
            .to_hex()
            .to_string())
    }

    /// The ETag of an Export: the Index version and the keyed tag.
    fn etag(&self, version: u64, rules: &RuleSet) -> Result<String, ApiError> {
        Ok(format!("\"{version}-{}\"", self.tag(rules)?))
    }

    /// Whether a retained Export for `rules` on `database` holds `hash`.
    fn sees(&self, database: &str, rules: &RuleSet, hash: &ChunkHash) -> bool {
        let key = (database.to_string(), rules.identity());
        let mut state = self.state();
        let found = state.ids.get(&key).is_some_and(|id| {
            id.slots
                .values()
                .filter_map(|s| s.retained.as_ref())
                .any(|r| r.hashes.contains(hash))
        });
        if found {
            self.touch(&mut state, &key);
        }
        found
    }

    /// Whether `list_tag` is the ETag of an Export of the caller's own Rule
    /// set that the Server no longer retains. `visible` is what the caller
    /// has now; the Databases whose Rule-set tag is the ETag's are the ones
    /// it can come from, and it is gone only if none of them retains it.
    fn version_gone(&self, list_tag: &str, visible: &[(String, RuleSet)]) -> bool {
        let Some((version, tag)) = list_tag
            .trim()
            .trim_start_matches("W/")
            .trim_matches('"')
            .split_once('-')
        else {
            return false;
        };
        let Ok(version) = version.parse::<u64>() else {
            return false;
        };
        // the tags first: they may read the key file, not for the state lock
        let candidates: Vec<Key> = visible
            .iter()
            .filter(|(_, rules)| self.tag(rules).is_ok_and(|own| own == tag))
            .map(|(database, rules)| (database.clone(), rules.identity()))
            .collect();
        if candidates.is_empty() {
            return false;
        }
        let state = self.state();
        candidates
            .iter()
            .all(|key| !state.ids.get(key).is_some_and(|id| id.retains(version)))
    }
}

/// The secret that keys ETags, derived from a random seed kept in
/// `export-etag.key` of the data directory (made on first use, readable by
/// the Server's user only). A separate derived key, so the seed is never
/// used raw.
fn read_or_make_key(dir: &std::path::Path) -> std::io::Result<[u8; 32]> {
    use std::io::Write;
    let path = dir.join("export-etag.key");
    let seed = loop {
        match std::fs::read(&path) {
            Ok(bytes) if bytes.len() == 32 => break bytes,
            Ok(_) => return Err(std::io::Error::other("export-etag.key is damaged")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let seed: [u8; 32] = rand::RngExt::random(&mut rand::rng());
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                match options.open(&path) {
                    Ok(mut file) => {
                        file.write_all(&seed)?;
                        file.sync_all()?;
                        break seed.to_vec();
                    }
                    // another thread made it first: read theirs
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        }
    };
    Ok(blake3::derive_key("locate64 export etag v1", &seed))
}

fn build(
    index: &locate64_core::Index,
    rules: &RuleSet,
    mut store: CountingStore,
) -> Result<Arc<Built>, ApiError> {
    let export = index.export(rules).map_err(|_| ApiError::internal())?;
    let list = export.chunk(&mut store).map_err(|_| ApiError::internal())?;
    let hashes = list
        .main()
        .iter()
        .chain(list.folded().unwrap_or_default())
        .map(|c| c.hash)
        .collect();
    let body = list.to_json().to_string();
    let retained = Arc::new(Retained {
        hashes,
        bytes: list.export_size(),
    });
    Ok(Arc::new(Built {
        list,
        body,
        retained,
    }))
}

/// The rules a Visibility stands for; `None` for a Database hidden from the
/// User.
fn rules_of(visibility: &Visibility) -> Option<RuleSet> {
    match visibility {
        Visibility::Hidden => None,
        Visibility::Full => Some(RuleSet::new().allow("/").expect("`/` is a rule path")),
        Visibility::Restricted(rules) => Some(rules.clone()),
    }
}

/// What a request for an Export starts from.
struct Resolved {
    index: Arc<locate64_core::Index>,
    rules: RuleSet,
    etag: String,
}

/// The current Index of `database` and the Rule set `username` has on it, as
/// they are now. A Database that is unknown, hidden from the User (access
/// withdrawn), or never updated is the same 404, which a client takes as
/// "delete this Synced index".
fn resolve(app: &AppState, username: &str, database: &str) -> Result<Resolved, ApiError> {
    let (databases, names) = app.databases()?;
    let visibility = app.visibility_of(username, &names)?;
    let rules = visibility
        .get(database)
        .and_then(rules_of)
        .ok_or_else(ApiError::not_found)?;
    let index = databases
        .indexes()
        .find(|i| i.database() == Some(database))
        .ok_or_else(ApiError::not_found)?
        .clone();
    app.exports.note_current(database, index.version());
    let etag = app.exports.etag(index.version(), &rules)?;
    Ok(Resolved { index, rules, etag })
}

/// [`resolve`] on the blocking pool (it reads the store and maybe a file).
async fn resolve_now(
    app: &Arc<AppState>,
    username: &str,
    database: &str,
) -> Result<Resolved, ApiError> {
    let (app, username, database) = (app.clone(), username.to_string(), database.to_string());
    crate::task::spawn_blocking(move || resolve(&app, &username, &database))
        .await
        .map_err(|_| ApiError::internal())?
}

/// Whether an `If-None-Match` header names `etag` (or `*`), in either its
/// strong or weak form.
fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == etag)
}

fn not_modified(etag: &str, cache_control: &'static str) -> Response {
    let mut r = Response::new(axum::body::Body::empty());
    *r.status_mut() = StatusCode::NOT_MODIFIED;
    r.headers_mut()
        .insert(header::ETAG, HeaderValue::from_str(etag).expect("ascii"));
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    r
}

/// For each Database the User sees whose Export for their Rule set and the
/// current Index version is already built, `(export size, has Folded names)`.
/// Never builds one: the Databases list is on the path of every page load.
pub(crate) fn cached_summaries(
    app: &AppState,
    username: &str,
) -> Result<HashMap<String, (u64, bool)>, ApiError> {
    let (databases, names) = app.databases()?;
    let mut out = HashMap::new();
    for (name, visibility) in app.visibility_of(username, &names)? {
        let (Some(rules), Some(index)) = (
            rules_of(&visibility),
            databases
                .indexes()
                .find(|i| i.database() == Some(name.as_str())),
        ) else {
            continue;
        };
        if let Some(built) = app
            .exports
            .cached(&name, &rules.identity(), index.version())
        {
            out.insert(
                name,
                (built.list.export_size(), built.list.folded().is_some()),
            );
        }
    }
    Ok(out)
}

/// `GET databases/{name}/export`: the Chunk list of the caller's Export of
/// the current Index version, with an `ETag` of that version and a keyed
/// hash of the Rule-set identity. A matching `If-None-Match` is a `304`; if
/// this process has not built that Export yet (after a restart) it is built
/// (or awaited) first, so the Chunks a resumed sync asks for next are
/// served.
async fn export(
    axum::extract::State(app): Shared,
    user: AuthUser,
    Path(database): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    const CACHE: &str = "private, no-cache";
    let Resolved { index, rules, etag } = resolve_now(&app, &user.username, &database).await?;
    let unchanged = matches_etag(&headers, &etag);
    let built = app.exports.get(&database, index, rules).await?;
    if unchanged {
        return Ok(not_modified(&etag, CACHE));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, CACHE.to_string()),
        ],
        built.body.clone(),
    )
        .into_response())
}

/// A hash as written in a URL: 64 lowercase hex digits and nothing else.
fn parse_hash(text: &str) -> Option<ChunkHash> {
    let canonical =
        text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    canonical.then(|| ChunkHash::from_hex(text)).flatten()
}

/// `GET chunks/{hash}`: the stored (zstd) bytes of a Chunk the caller's Rule
/// set can see in a retained Chunk list; any other hash is a 404.
async fn chunk(
    axum::extract::State(app): Shared,
    user: AuthUser,
    Path(text): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    const CACHE: &str = "private, max-age=31536000, immutable";
    let hash = parse_hash(&text).ok_or_else(ApiError::invalid_request)?;
    let etag = format!("\"{hash}\"");
    let revalidating = matches_etag(&headers, &etag);
    let worker = app.clone();
    let username = user.username.clone();
    let chunk_list = headers
        .get(CHUNK_LIST_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    // authorised first, so a Chunk the User may not see is a 404 whatever
    // they send; a revalidation then reads no file
    let bytes = crate::task::spawn_blocking(move || {
        let (_, names) = worker.databases()?;
        let visible: Vec<(String, RuleSet)> = worker
            .visibility_of(&username, &names)?
            .into_iter()
            .filter_map(|(d, v)| rules_of(&v).map(|r| (d, r)))
            .collect();
        if !visible
            .iter()
            .any(|(d, r)| worker.exports.sees(d, r, &hash))
        {
            // 410 only for a client that proves, with its own Rule set's
            // keyed tag, that it works from an Export no longer retained
            let gone = chunk_list
                .as_deref()
                .is_some_and(|tag| worker.exports.version_gone(tag, &visible));
            return Err(if gone {
                ApiError::version_gone()
            } else {
                ApiError::not_found()
            });
        }
        if revalidating {
            return Ok(None);
        }
        match worker.exports.store.handle().map(|s| s.get(&hash)) {
            Ok(Ok(Some(bytes))) => Ok(Some(bytes)),
            Ok(Ok(None)) => Err(ApiError::not_found()),
            _ => Err(ApiError::internal()),
        }
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let Some(bytes) = bytes else {
        return Ok(not_modified(&etag, CACHE));
    };
    app.exports.served_chunk();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, CACHE.to_string()),
        ],
        bytes,
    )
        .into_response())
}
