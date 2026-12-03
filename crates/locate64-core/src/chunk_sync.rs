//! The sync engine: brings a client's Synced index up to a Server's Chunk
//! list by fetching only the Chunks its store lacks (ADR-0004).
//!
//! The engine is sans-IO: [`SyncPlan`] decides what is missing, verifies and
//! stores what the caller hands it, assembles and swaps; the caller owns all
//! I/O and concurrency (a thread pool natively, `fetch` promises in a wasm
//! Worker). Nothing here blocks or spawns, so it runs unchanged in WASM.
//! [`sync`] (native) is a convenience driver that fetches with a bounded
//! number of threads.

use crate::export::{
    AssembleError, ChunkHash, ChunkList, ChunkRef, ChunkStore, ChunkStoreError, FoldedNames,
    SyncedIndex, SyncedSource,
};
use crate::message::{Message, MessageArg};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often a Chunk that fails verification is fetched before the sync gives up.
const FETCH_ATTEMPTS: usize = 3;
/// How many times one sync repairs stored Chunks that went bad before it gives up.
pub const REPAIR_ROUNDS: usize = 2;
/// How long a Chunk must have been untouched before [`collect_garbage`] may
/// remove it (see there).
pub const DEFAULT_GC_GRACE: Duration = Duration::from_secs(3600);

/// Why the Server could not be asked, or did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The network failed (no route, timeout, a dropped connection, a 5xx).
    Network(String),
    /// The Server refuses this User the Database or its Export (403, 404 on
    /// the Chunk list): the Synced index should be deleted.
    AccessWithdrawn,
    /// The Index version (or a Chunk of it) is gone from the Server; asking
    /// for the Chunk list again names the current one.
    VersionGone,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Network(why) => write!(f, "fetch: {why}"),
            FetchError::AccessWithdrawn => write!(f, "fetch: access withdrawn"),
            FetchError::VersionGone => write!(f, "fetch: Index version is gone"),
        }
    }
}

impl std::error::Error for FetchError {}

/// Where the current Chunk list comes from (the Server's Export endpoint).
pub trait ChunkListSource {
    fn chunk_list(&self) -> Result<ChunkList, FetchError>;
}

/// Where Chunks come from, for the [`sync`] driver. Called from several
/// threads at once.
pub trait ChunkFetcher: Sync {
    /// The stored (compressed) bytes of the Chunk.
    fn fetch(&self, hash: &ChunkHash) -> Result<Vec<u8>, FetchError>;
}

/// What a sync reports while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncEvent {
    /// First: what the store lacks (to fetch) and has (to reuse), each Chunk
    /// counted once, bytes being compressed lengths.
    Planned {
        needed_chunks: usize,
        needed_bytes: u64,
        reused_chunks: usize,
        reused_bytes: u64,
    },
    /// A Chunk arrived, verified and stored.
    Fetched { bytes: u64 },
    /// A Chunk did not match its hash and is fetched again.
    Rejected { hash: ChunkHash },
    /// Chunks counted as reused turned out damaged and are fetched after all:
    /// they move from the reused to the needed totals.
    Repairing { chunks: usize, bytes: u64 },
    /// The new Synced index replaced the old one.
    Swapped { index_version: u64 },
}

/// The totals of a successful sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncReport {
    pub index_version: u64,
    /// Chunks fetched and stored (repairs included).
    pub fetched_chunks: usize,
    pub fetched_bytes: u64,
    /// Chunks already in the store and still used.
    pub reused_chunks: usize,
    pub reused_bytes: u64,
}

/// Why a sync failed. The previous Synced index is kept in every case.
#[derive(Debug)]
pub enum SyncError {
    /// The Chunk list could not be obtained.
    Source(FetchError),
    /// The Export format is not one this build reads; nothing was fetched.
    UnsupportedFormat { version: u32 },
    /// A fetch failed; Chunks stored so far stay for the next attempt.
    Fetch(FetchError),
    /// A Chunk still did not match its hash after every attempt.
    CorruptChunk(ChunkHash),
    /// The Chunk store failed (an I/O error), not the Chunks in it.
    Store(ChunkStoreError),
    /// The Chunks did not make a loadable Export.
    Assemble(AssembleError),
    /// A caller bug: a Chunk the list does not name was handed to
    /// [`SyncPlan::accept`].
    NotInList(ChunkHash),
    /// A caller bug: the plan was used after it swapped the Synced index.
    Finished,
}

impl SyncError {
    /// The Fluent message the UI renders.
    pub fn message(&self) -> Message {
        let fetch = |e: &FetchError, network: &'static str| match e {
            FetchError::Network(_) => Message::plain(network),
            FetchError::AccessWithdrawn => Message::plain("sync-error-access-withdrawn"),
            FetchError::VersionGone => Message::plain("sync-error-version-gone"),
        };
        match self {
            SyncError::Source(e) => fetch(e, "sync-error-source"),
            SyncError::UnsupportedFormat { version } => Message {
                id: "sync-error-unsupported-format",
                args: vec![("version", MessageArg::Number(u64::from(*version)))],
            },
            SyncError::Fetch(e) => fetch(e, "sync-error-fetch"),
            SyncError::CorruptChunk(_) => Message::plain("sync-error-corrupt-chunk"),
            SyncError::Store(_) => Message::plain("sync-error-store"),
            // caller bugs, not for the user to act on: the generic text
            SyncError::Assemble(_) | SyncError::NotInList(_) | SyncError::Finished => {
                Message::plain("sync-error-export")
            }
        }
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Source(e) | SyncError::Fetch(e) => e.fmt(f),
            SyncError::UnsupportedFormat { version } => {
                write!(f, "unsupported Export format version {version}")
            }
            SyncError::CorruptChunk(h) => write!(f, "chunk {h} stayed corrupt"),
            SyncError::Store(e) => e.fmt(f),
            SyncError::Assemble(e) => e.fmt(f),
            SyncError::NotInList(h) => write!(f, "chunk {h} is not in the Chunk list"),
            SyncError::Finished => write!(f, "the sync already finished"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<AssembleError> for SyncError {
    fn from(e: AssembleError) -> SyncError {
        match e {
            AssembleError::UnsupportedFormat { version } => {
                SyncError::UnsupportedFormat { version }
            }
            AssembleError::Store(e) => SyncError::Store(e),
            other => SyncError::Assemble(other),
        }
    }
}

struct Current {
    index: Arc<SyncedIndex>,
    /// The Chunks this Synced index needs from a store (those of the
    /// Folded-name stream only if it was synced with it).
    live: BTreeSet<ChunkHash>,
    last_synced: u64,
}

/// The Synced index of one Source, replaced atomically by a sync. Readers
/// take an `Arc` with [`SyncState::current`] and keep searching it, however
/// many swaps follow.
pub struct SyncState {
    source: SyncedSource,
    current: Mutex<Option<Current>>,
}

impl SyncState {
    pub fn new(source: SyncedSource) -> SyncState {
        SyncState {
            source,
            current: Mutex::new(None),
        }
    }

    pub fn source(&self) -> &SyncedSource {
        &self.source
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Current>> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The Synced index in force, if a sync has completed.
    pub fn current(&self) -> Option<Arc<SyncedIndex>> {
        self.lock().as_ref().map(|c| Arc::clone(&c.index))
    }

    /// When (the `now` given to the sync) the current one was synced.
    pub fn last_synced(&self) -> Option<u64> {
        self.lock().as_ref().map(|c| c.last_synced)
    }

    /// Deletes the Synced index: the Server no longer lets this User have it.
    /// Readers holding an `Arc` of it keep it until they drop it; the Chunks
    /// it needed are no longer live, so [`collect_garbage`] removes them.
    pub fn withdraw(&self) {
        *self.lock() = None;
    }

    /// The Index version of the current Synced index.
    pub fn index_version(&self) -> Option<u64> {
        self.lock().as_ref().map(|c| c.index.header().index_version)
    }

    /// The Chunks the current Synced index needs: what [`collect_garbage`]
    /// must be told is live (empty before the first sync).
    pub fn live_hashes(&self) -> BTreeSet<ChunkHash> {
        self.lock()
            .as_ref()
            .map(|c| c.live.clone())
            .unwrap_or_default()
    }
}

/// What [`SyncPlan::accept`] made of a Chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accepted {
    /// Verified and stored.
    Stored { bytes: u64 },
    /// Did not match its hash; not stored. Fetch it again (it stays in
    /// [`SyncPlan::missing`]).
    Rejected,
    /// The plan was not waiting for this Chunk (it was stored already, for
    /// instance by an earlier answer): nothing was done with the bytes.
    AlreadyHad,
}

/// How [`SyncPlan::finish`] ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Finished {
    /// The new Synced index is in force.
    Swapped(SyncReport),
    /// These Chunks are still missing: fetch them, `accept` them, finish again.
    Incomplete(Vec<ChunkHash>),
    /// Chunks counted as reused were missing or damaged in the store; they
    /// were dropped and all of them are named here (`bytes` compressed): fetch
    /// them, `accept` them, finish again.
    Repair { hashes: Vec<ChunkHash>, bytes: u64 },
}

/// One sync, step by step, without I/O of its own:
///
/// 1. [`SyncPlan::new`] checks the format and counts what the store has;
/// 2. the caller fetches every hash of [`SyncPlan::missing`], with whatever
///    concurrency it likes, and hands each to [`SyncPlan::accept`] (which
///    verifies and stores it);
/// 3. [`SyncPlan::finish`] assembles and swaps the Synced index into a
///    [`SyncState`], or names Chunks to fetch first.
///
/// Failing at any point leaves the state's previous Synced index in place and
/// the store holding what it received, so a later plan resumes.
pub struct SyncPlan {
    list: ChunkList,
    folded_names: FoldedNames,
    wanted: BTreeMap<ChunkHash, ChunkRef>,
    missing: BTreeSet<ChunkHash>,
    attempts: BTreeMap<ChunkHash, usize>,
    /// Chunks this plan fetched itself (not counted as reused).
    fetched: BTreeSet<ChunkHash>,
    repair_rounds: usize,
    done: bool,
    report: SyncReport,
    planned: SyncEvent,
}

impl SyncPlan {
    /// Plans a sync to `list`. Fails with
    /// [`SyncError::UnsupportedFormat`] before anything is fetched.
    pub fn new(
        list: ChunkList,
        store: &dyn ChunkStore,
        folded_names: FoldedNames,
    ) -> Result<SyncPlan, SyncError> {
        list.check_supported()?;
        let folded = match (folded_names, list.folded()) {
            (FoldedNames::Include, Some(refs)) => refs,
            _ => &[],
        };
        let mut wanted = BTreeMap::new();
        for chunk in list.main().iter().chain(folded) {
            wanted.entry(chunk.hash).or_insert(*chunk);
        }
        let mut report = SyncReport {
            index_version: list.header().index_version,
            fetched_chunks: 0,
            fetched_bytes: 0,
            reused_chunks: 0,
            reused_bytes: 0,
        };
        let mut missing = BTreeSet::new();
        let mut needed_bytes = 0;
        for chunk in wanted.values() {
            if store.has(&chunk.hash).map_err(SyncError::Store)? {
                report.reused_chunks += 1;
                report.reused_bytes += chunk.compressed_len;
            } else {
                needed_bytes += chunk.compressed_len;
                missing.insert(chunk.hash);
            }
        }
        let planned = SyncEvent::Planned {
            needed_chunks: missing.len(),
            needed_bytes,
            reused_chunks: report.reused_chunks,
            reused_bytes: report.reused_bytes,
        };
        Ok(SyncPlan {
            list,
            folded_names,
            wanted,
            missing,
            attempts: BTreeMap::new(),
            fetched: BTreeSet::new(),
            repair_rounds: 0,
            done: false,
            report,
            planned,
        })
    }

    /// The opening [`SyncEvent::Planned`].
    pub fn planned(&self) -> SyncEvent {
        self.planned.clone()
    }

    /// The Chunks still to be fetched, in hash order.
    pub fn missing(&self) -> Vec<ChunkHash> {
        self.missing.iter().copied().collect()
    }

    /// Takes the stored bytes of a Chunk the caller fetched: verifies them
    /// against the hash and length of the Chunk list and stores them. A bad
    /// Chunk is [`Accepted::Rejected`] (fetch it again) until
    /// it has failed three times, then it is [`SyncError::CorruptChunk`].
    pub fn accept(
        &mut self,
        hash: &ChunkHash,
        bytes: Vec<u8>,
        store: &mut dyn ChunkStore,
    ) -> Result<Accepted, SyncError> {
        if self.done {
            return Err(SyncError::Finished);
        }
        let Some(chunk) = self.wanted.get(hash).copied() else {
            return Err(SyncError::NotInList(*hash));
        };
        if !self.missing.contains(hash) {
            return Ok(Accepted::AlreadyHad);
        }
        if chunk.open(&bytes).is_none() {
            let attempts = self.attempts.entry(*hash).or_insert(0);
            *attempts += 1;
            if *attempts >= FETCH_ATTEMPTS {
                return Err(SyncError::CorruptChunk(*hash));
            }
            return Ok(Accepted::Rejected);
        }
        store.put(*hash, bytes).map_err(SyncError::Store)?;
        self.missing.remove(hash);
        self.fetched.insert(*hash);
        self.report.fetched_chunks += 1;
        self.report.fetched_bytes += chunk.compressed_len;
        Ok(Accepted::Stored {
            bytes: chunk.compressed_len,
        })
    }

    /// The totals so far.
    pub fn report(&self) -> &SyncReport {
        &self.report
    }

    /// Assembles the Synced index from the store and swaps it into `state`,
    /// recording `now` (Unix seconds) as "last synced". Does not touch the
    /// store beyond dropping damaged Chunks: removing unreferenced ones is
    /// [`collect_garbage`], for the store's owner.
    pub fn finish(
        &mut self,
        state: &SyncState,
        store: &mut dyn ChunkStore,
        now: u64,
    ) -> Result<Finished, SyncError> {
        if self.done {
            return Err(SyncError::Finished);
        }
        if !self.missing.is_empty() {
            return Ok(Finished::Incomplete(self.missing()));
        }
        let assembled = SyncedIndex::assemble_with(
            state.source.clone(),
            &self.list,
            &*store,
            self.folded_names,
        );
        match assembled {
            Ok(synced) => {
                self.done = true;
                *state.lock() = Some(Current {
                    index: Arc::new(synced),
                    live: self.wanted.keys().copied().collect(),
                    last_synced: now,
                });
                Ok(Finished::Swapped(self.report.clone()))
            }
            Err(e @ (AssembleError::MissingChunk(_) | AssembleError::CorruptChunk(_)))
                if self.repair_rounds < REPAIR_ROUNDS =>
            {
                self.repair_rounds += 1;
                // find every bad stored Chunk now, not one per assembly
                let mut hashes = Vec::new();
                let mut bytes = 0;
                for chunk in self.wanted.values() {
                    let ok = store
                        .get(&chunk.hash)
                        .map_err(SyncError::Store)?
                        .is_some_and(|stored| chunk.open(&stored).is_some());
                    if !ok {
                        store.delete(&chunk.hash).map_err(SyncError::Store)?;
                        hashes.push(chunk.hash);
                        bytes += chunk.compressed_len;
                        self.report.reused_chunks = self.report.reused_chunks.saturating_sub(1);
                        self.report.reused_bytes = self
                            .report
                            .reused_bytes
                            .saturating_sub(chunk.compressed_len);
                    }
                }
                if hashes.is_empty() {
                    return Err(e.into());
                }
                self.missing.extend(hashes.iter().copied());
                for h in &hashes {
                    self.attempts.remove(h);
                }
                Ok(Finished::Repair { hashes, bytes })
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// Removes from `store` the Chunks not among the `live` hashes (those of
/// [`SyncState::live_hashes`] for every Synced index using the store), and that
/// have been untouched for at least `grace`; returns how many it removed.
/// The store's owner calls this after a successful sync, never in the middle of one
/// it is about to start. The grace period (see [`DEFAULT_GC_GRACE`]) protects
/// Chunks another process's sync wrote but has not yet assembled; a store
/// without clock ([`MemoryChunkStore`](crate::MemoryChunkStore)) ignores it.
/// A Chunk that a running sync counted as reused and was collected after all
/// is found missing at `finish` and fetched again. Individual failures to
/// delete are skipped: the next collection retries.
pub fn collect_garbage(
    store: &mut dyn ChunkStore,
    live: impl IntoIterator<Item = ChunkHash>,
    grace: Duration,
) -> usize {
    let keep: BTreeSet<ChunkHash> = live.into_iter().collect();
    let Ok(stored) = store.list_idle(grace) else {
        return 0;
    };
    let mut removed = 0;
    for hash in stored.into_iter().filter(|h| !keep.contains(h)) {
        if store.has(&hash).unwrap_or(false) && store.delete(&hash).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// How the [`sync`] driver runs.
#[derive(Clone, Copy, Debug)]
pub struct SyncOptions {
    max_in_flight: usize,
    folded_names: FoldedNames,
}

impl SyncOptions {
    /// 8 Chunks in flight, Folded names included.
    pub fn new() -> SyncOptions {
        SyncOptions {
            max_in_flight: 8,
            folded_names: FoldedNames::Include,
        }
    }

    /// The most fetches running at once (at least 1).
    pub fn max_in_flight(mut self, n: usize) -> Self {
        self.max_in_flight = n.max(1);
        self
    }

    pub fn folded_names(mut self, folded_names: FoldedNames) -> Self {
        self.folded_names = folded_names;
        self
    }
}

impl Default for SyncOptions {
    fn default() -> Self {
        SyncOptions::new()
    }
}

#[cfg(feature = "native")]
type AcceptFn<'a> = dyn FnMut(&ChunkHash, Vec<u8>) -> Result<Accepted, SyncError> + 'a;

/// Fetches `hashes` on `bound` threads, never more than `bound` requests
/// at a time, and hands each answer to `accept` on the calling thread. After
/// the first failure no new request starts; those running finish and are
/// accepted (so they are kept). Returns the first error.
#[cfg(feature = "native")]
fn fetch_bounded(
    hashes: Vec<ChunkHash>,
    fetcher: &dyn ChunkFetcher,
    bound: usize,
    accept: &mut AcceptFn,
) -> Result<(), SyncError> {
    use std::collections::VecDeque;
    use std::sync::mpsc;
    let mut queue: VecDeque<ChunkHash> = hashes.into();
    let (jobs_tx, jobs_rx) = mpsc::channel::<ChunkHash>();
    let (done_tx, done_rx) = mpsc::channel();
    let jobs_rx = Mutex::new(jobs_rx);
    let mut failure = None;
    std::thread::scope(|scope| {
        for _ in 0..bound.min(queue.len()) {
            let (jobs_rx, done_tx) = (&jobs_rx, done_tx.clone());
            scope.spawn(move || {
                loop {
                    let next = jobs_rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(hash) = next else { return };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        fetcher.fetch(&hash)
                    }))
                    .unwrap_or_else(|_| Err(FetchError::Network("fetcher panicked".into())));
                    if done_tx.send((hash, result)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(done_tx);
        let mut in_flight = 0;
        loop {
            while in_flight < bound && failure.is_none() {
                let Some(hash) = queue.pop_front() else { break };
                let _ = jobs_tx.send(hash);
                in_flight += 1;
            }
            if in_flight == 0 {
                break;
            }
            let Ok((hash, result)) = done_rx.recv() else {
                break;
            };
            in_flight -= 1;
            let outcome = match result {
                Ok(bytes) => match accept(&hash, bytes) {
                    Ok(Accepted::Rejected) => {
                        queue.push_back(hash);
                        Ok(())
                    }
                    Ok(Accepted::Stored { .. } | Accepted::AlreadyHad) => Ok(()),
                    Err(e) => Err(e),
                },
                Err(e) => Err(SyncError::Fetch(e)),
            };
            if let Err(e) = outcome {
                failure.get_or_insert(e);
            }
        }
        drop(jobs_tx);
    });
    failure.map_or(Ok(()), Err)
}

/// How often one [`sync`] asks for the Chunk list again because a Chunk of it
/// was gone from the Server.
#[cfg(feature = "native")]
const LIST_RETRIES: usize = 2;

/// Brings `state` up to the Server's current Chunk list, fetching with at
/// most `max_in_flight` concurrent requests ([`SyncPlan`] is the same without
/// threads). A Chunk the Server no longer has ([`FetchError::VersionGone`])
/// makes it ask for the Chunk list again and continue, a few times at most;
/// a 403 or 404 on the Chunk list itself (not on a Chunk) deletes the Synced index ([`SyncState::withdraw`]).
/// Garbage collection is separate ([`collect_garbage`]).
#[cfg(feature = "native")]
pub fn sync(
    state: &SyncState,
    source: &dyn ChunkListSource,
    fetcher: &dyn ChunkFetcher,
    store: &mut dyn ChunkStore,
    opts: SyncOptions,
    now: u64,
    progress: &mut dyn FnMut(SyncEvent),
) -> Result<SyncReport, SyncError> {
    let mut retries = 0;
    loop {
        let result = sync_list(state, source, fetcher, store, opts, now, progress);
        match result {
            Err(SyncError::Fetch(FetchError::VersionGone)) if retries < LIST_RETRIES => {
                retries += 1;
            }
            Err(SyncError::Source(FetchError::AccessWithdrawn)) => {
                state.withdraw();
                return result;
            }
            other => return other,
        }
    }
}

/// One attempt of [`sync`] against one Chunk list.
#[cfg(feature = "native")]
fn sync_list(
    state: &SyncState,
    source: &dyn ChunkListSource,
    fetcher: &dyn ChunkFetcher,
    store: &mut dyn ChunkStore,
    opts: SyncOptions,
    now: u64,
    progress: &mut dyn FnMut(SyncEvent),
) -> Result<SyncReport, SyncError> {
    let list = source.chunk_list().map_err(SyncError::Source)?;
    let mut plan = SyncPlan::new(list, &*store, opts.folded_names)?;
    progress(plan.planned());
    loop {
        let hashes = plan.missing();
        if !hashes.is_empty() {
            fetch_bounded(hashes, fetcher, opts.max_in_flight, &mut |hash, bytes| {
                let accepted = plan.accept(hash, bytes, &mut *store)?;
                progress(match accepted {
                    Accepted::Stored { bytes } => SyncEvent::Fetched { bytes },
                    Accepted::Rejected => SyncEvent::Rejected { hash: *hash },
                    Accepted::AlreadyHad => return Ok(accepted),
                });
                Ok(accepted)
            })?;
        }
        match plan.finish(state, &mut *store, now)? {
            Finished::Swapped(report) => {
                progress(SyncEvent::Swapped {
                    index_version: report.index_version,
                });
                return Ok(report);
            }
            Finished::Repair { hashes, bytes } => progress(SyncEvent::Repairing {
                chunks: hashes.len(),
                bytes,
            }),
            Finished::Incomplete(_) => unreachable!("every missing Chunk was accepted"),
        }
    }
}
