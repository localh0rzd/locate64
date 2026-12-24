//! Update: scan a Database and store the new Index on disk.
//!
//! Native only. An Update holds an exclusive per-Database lock (`<db>.lock`),
//! writes the Index to a temporary file and renames it into place, so readers
//! never see a partial file and keep the Index they already opened. Search
//! never takes the lock.

use crate::config::DatabaseDef;
use crate::error_list::{ErrorList, PathError, encode_error_list, read_error_list};
use crate::index::{BuildError, IndexBuilder};
use crate::scanner::{ErrorReport, ScanError, ScanStop, scan_tracked};
use crate::update_progress::Tracker;
pub use crate::update_progress::{ProgressSink, RootSink, UpdateClock, UpdatePhase};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// What an Update did.
#[derive(Debug)]
pub struct UpdateReport {
    entries: usize,
    excluded_dirs: usize,
    errors: ErrorReport,
    index_path: PathBuf,
    index_version: u64,
    error_list_failure: Option<std::io::Error>,
}

impl UpdateReport {
    /// The Index version this Update wrote.
    pub fn index_version(&self) -> u64 {
        self.index_version
    }

    /// Number of Entries in the new Index.
    pub fn entries(&self) -> usize {
        self.entries
    }

    /// Directories skipped by an Exclusion; their contents and excluded
    /// files are not counted.
    pub fn excluded_dirs(&self) -> usize {
        self.excluded_dirs
    }

    /// Per-path scan errors (the Update still succeeded).
    pub fn errors(&self) -> &ErrorReport {
        &self.errors
    }

    /// Why the Error list could not be replaced (the Update still
    /// succeeded, and there may be no list for it). Hosts warn about it.
    pub fn error_list_failure(&self) -> Option<&std::io::Error> {
        self.error_list_failure.as_ref()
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
    /// The data directory or lock file could not be used.
    Lock(std::io::Error),
    /// Another Update of the same Database holds the lock (and `wait` was off).
    Locked,
    /// Stopped by the cancel flag; nothing was written.
    Cancelled,
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::Scan(e) => e.fmt(f),
            UpdateError::Build(e) => write!(f, "cannot build index: {e}"),
            UpdateError::Io(e) => write!(f, "cannot write index: {e}"),
            UpdateError::Lock(e) => write!(f, "cannot lock database: {e}"),
            UpdateError::Locked => write!(f, "another update of this database is running"),
            UpdateError::Cancelled => write!(f, "update cancelled"),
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

/// Where a Database's Error list lives inside `data_dir`.
pub fn error_list_path(data_dir: &Path, database: &str) -> PathBuf {
    data_dir.join(format!("{database}.errors.zst"))
}

/// The stored Error list of a Database: `None` if there is none, or it cannot
/// be read.
pub fn load_error_list(data_dir: &Path, database: &str) -> Option<ErrorList> {
    let bytes = std::fs::read(error_list_path(data_dir, database)).ok()?;
    read_error_list(&bytes).ok()
}

/// The files that make up a Database's stored Index: the Index file, the
/// sidecar of derived totals and the Error list beside it.
pub fn index_files(data_dir: &Path, database: &str) -> [PathBuf; 3] {
    let index = index_path(data_dir, database);
    let totals = crate::index::totals_cache_path(&index);
    [index, totals, error_list_path(data_dir, database)]
}

/// What the name of each of [`index_files`] adds to the Database's name, for
/// telling such files apart in a directory listing.
pub fn index_file_suffixes() -> [String; 3] {
    index_files(Path::new(""), "_").map(|file| file.to_string_lossy()[1..].to_string())
}

/// Where a Database's Update lock lives inside `data_dir`.
pub fn lock_path(data_dir: &Path, database: &str) -> PathBuf {
    data_dir.join(format!("{database}.lock"))
}

/// How an Update behaves.
#[derive(Default, Clone)]
pub struct UpdateOptions<'a> {
    wait: bool,
    sink: Option<ProgressSink<'a>>,
    roots: Option<RootSink<'a>>,
    cancel: Option<&'a AtomicBool>,
    clock: Option<UpdateClock<'a>>,
    /// A second cancel flag, ORed with `cancel` (set by the stop-file poller).
    also_cancel: Option<&'a AtomicBool>,
    /// Runs once the lock is held, before anything is scanned.
    locked: Option<&'a (dyn Fn() + Sync)>,
    /// Runs when the Update is over, while the lock is still held.
    finished: Option<&'a (dyn Fn() + Sync)>,
    /// How often a published Update polls for a stop file (default 1 s).
    poll_interval: Option<std::time::Duration>,
    /// Called after each such poll.
    polled: Option<&'a (dyn Fn() + Sync)>,
    /// Retries and pause between them when the lock is busy and `wait` is
    /// off (default 10 retries, 10 ms apart).
    lock_retry: Option<LockRetry>,
    /// Called just before an Update with `wait` blocks on the lock.
    waiting: Option<&'a (dyn Fn() + Sync)>,
}

/// How an Update without `wait` retries a busy lock (a test seam of
/// [`UpdateOptions::lock_retry`]).
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct LockRetry {
    /// Retries after the first try.
    pub retries: u32,
    /// The pause between tries.
    pub pause: std::time::Duration,
}

impl std::fmt::Debug for UpdateOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateOptions")
            .field("wait", &self.wait)
            .field("sink", &self.sink.is_some())
            .field("cancel", &self.cancel.is_some())
            .field("clock", &self.clock.is_some())
            .finish()
    }
}

impl<'a> UpdateOptions<'a> {
    /// Receive [`UpdateProgress`] snapshots: at most about four a second
    /// while scanning, and one at each phase change.
    pub fn progress(mut self, sink: ProgressSink<'a>) -> Self {
        self.sink = Some(sink);
        self
    }

    /// Receive a [`RootProgress`] as each Root starts and finishes its scan.
    /// Roots are scanned in parallel, so the calls come from scan threads.
    pub fn roots(mut self, sink: RootSink<'a>) -> Self {
        self.roots = Some(sink);
        self
    }

    /// Stop the Update with [`UpdateError::Cancelled`] once this is set.
    pub fn cancel(mut self, flag: &'a AtomicBool) -> Self {
        self.cancel = Some(flag);
        self
    }

    /// The clock that throttles the sink and the progress file (time since
    /// any fixed point).
    pub fn clock(mut self, clock: UpdateClock<'a>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Test seam: how often [`update_published`](crate::update_published)
    /// polls for a stop file, instead of every second. Tests set it small and
    /// wait on an observable event (the stop file going away) instead of
    /// sleeping. Not for production use.
    #[doc(hidden)]
    pub fn poll_interval(mut self, interval: std::time::Duration) -> Self {
        self.poll_interval = Some(interval);
        self
    }

    /// Test seam: called after every stop-file poll of
    /// [`update_published`](crate::update_published), so a test can tell the
    /// poller has run (even while the Update waits for its lock) before it
    /// asserts that something did not happen. Not for production use.
    #[doc(hidden)]
    pub fn polled(mut self, hook: &'a (dyn Fn() + Sync)) -> Self {
        self.polled = Some(hook);
        self
    }

    /// Test seam: how often, and how far apart, an Update without `wait`
    /// retries a busy lock before it fails with [`UpdateError::Locked`]
    /// (default 10 times, 10 ms apart). Not for production use.
    #[doc(hidden)]
    pub fn lock_retry(mut self, retry: LockRetry) -> Self {
        self.lock_retry = Some(retry);
        self
    }

    /// Test seam: called just before a waiting Update blocks on the lock, so
    /// a test knows it is about to wait. Not for production use.
    #[doc(hidden)]
    pub fn waiting(mut self, hook: &'a (dyn Fn() + Sync)) -> Self {
        self.waiting = Some(hook);
        self
    }

    pub(crate) fn clock_fn(&self) -> Option<UpdateClock<'a>> {
        self.clock
    }

    pub(crate) fn poll_interval_override(&self) -> Option<std::time::Duration> {
        self.poll_interval
    }

    pub(crate) fn polled_hook(&self) -> Option<&'a (dyn Fn() + Sync)> {
        self.polled
    }

    pub(crate) fn sink(&self) -> Option<ProgressSink<'a>> {
        self.sink
    }

    pub(crate) fn also_cancel(mut self, flag: &'a AtomicBool) -> Self {
        self.also_cancel = Some(flag);
        self
    }

    pub(crate) fn locked(mut self, hook: &'a (dyn Fn() + Sync)) -> Self {
        self.locked = Some(hook);
        self
    }

    pub(crate) fn finished(mut self, hook: &'a (dyn Fn() + Sync)) -> Self {
        self.finished = Some(hook);
        self
    }

    /// Wait for a running Update of the same Database instead of failing
    /// with [`UpdateError::Locked`].
    pub fn wait(mut self, wait: bool) -> Self {
        self.wait = wait;
        self
    }
}

/// A fresh opaque Index version: time, process id and a counter, mixed.
fn new_index_version() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(nanos);
    h.write_u32(std::process::id());
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.finish()
}

/// Entries added to the builder between cancel checks.
const BUILD_CANCEL_CHECK_EVERY: usize = 8192;

/// Scans the Database's Roots and stores a new Index in `data_dir`.
/// Fails with [`UpdateError::Locked`] if another Update is running.
pub fn update(db: &DatabaseDef, data_dir: &Path) -> Result<UpdateReport, UpdateError> {
    update_with(db, data_dir, &UpdateOptions::default())
}

/// [`update`] with options.
pub fn update_with(
    db: &DatabaseDef,
    data_dir: &Path,
    options: &UpdateOptions,
) -> Result<UpdateReport, UpdateError> {
    std::fs::create_dir_all(data_dir).map_err(UpdateError::Lock)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(lock_path(data_dir, db.name()))
        .map_err(UpdateError::Lock)?;
    // Released when `lock` is dropped, including on every error path.
    if options.wait {
        if let Some(hook) = options.waiting {
            hook();
        }
        fs4::FileExt::lock(&lock).map_err(UpdateError::Lock)?;
    } else {
        // A reader's lock probe holds the lock for an instant: retry briefly
        // so it cannot make a scheduled run skip.
        let LockRetry { retries, pause } = options.lock_retry.unwrap_or(LockRetry {
            retries: LOCK_RETRIES,
            pause: LOCK_RETRY_PAUSE,
        });
        let mut tries = 0;
        loop {
            match fs4::FileExt::try_lock(&lock) {
                Ok(()) => break,
                Err(fs4::TryLockError::WouldBlock) if tries < retries => {
                    tries += 1;
                    std::thread::sleep(pause);
                }
                Err(fs4::TryLockError::WouldBlock) => return Err(UpdateError::Locked),
                Err(fs4::TryLockError::Error(e)) => return Err(UpdateError::Lock(e)),
            }
        }
    }

    if let Some(hook) = options.locked {
        hook();
    }
    let result = on_own_threads(|| update_locked(db, data_dir, options));
    if let Some(hook) = options.finished {
        hook();
    }
    result
}

/// About 100 ms of retries for a lock that is busy.
const LOCK_RETRIES: u32 = 10;

/// The pause between two tries of a busy lock.
const LOCK_RETRY_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);

/// Runs `work` (the scan and the Index build) on a thread pool of this Update
/// alone, not on rayon's global pool. The scan queues a task per directory and
/// its threads can sit in slow I/O for minutes; on the global pool they would
/// keep every worker busy, and a search (which runs its chunks there) would
/// wait for the scan to end before it even starts, deaf to its cancellation.
/// Falls back to the current pool if no thread can be started.
fn on_own_threads<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    match rayon::ThreadPoolBuilder::new()
        .thread_name(|i| format!("locate64-update-{i}"))
        .build()
    {
        Ok(pool) => pool.install(work),
        Err(_) => work(),
    }
}

/// The body of an Update, with the Database lock held by the caller.
fn update_locked(
    db: &DatabaseDef,
    data_dir: &Path,
    options: &UpdateOptions,
) -> Result<UpdateReport, UpdateError> {
    // Under the lock, any temp file is debris from an interrupted Update.
    let final_path = index_path(data_dir, db.name());
    crate::fsutil::remove_tmp_debris(&final_path);
    crate::fsutil::remove_tmp_debris(&crate::index::totals_cache_path(&final_path));
    let errors_path = error_list_path(data_dir, db.name());
    crate::fsutil::remove_tmp_debris(&errors_path);

    let track = Tracker::new(
        options.sink,
        options.cancel,
        options.also_cancel,
        options.clock,
    )
    .with_root_sink(options.roots);
    track.emit(UpdatePhase::Scanning);
    let scanned = scan_tracked(db, &track).map_err(|e| match e {
        ScanStop::Failed(e) => UpdateError::Scan(e),
        ScanStop::Cancelled => UpdateError::Cancelled,
    })?;
    track.correct(&scanned.entries, scanned.errors.paths());
    track.emit(UpdatePhase::Building);
    let scanned_entries = scanned.entries.len();
    let index_version = new_index_version();
    let mut builder = IndexBuilder::new().version(index_version);
    // The Transform in the config now; the Index records it in its header.
    if let Some(id) = db.transform_id() {
        builder = builder.transform_id(id);
    }
    for (i, e) in scanned.entries.into_iter().enumerate() {
        if i % BUILD_CANCEL_CHECK_EVERY == 0 && track.cancelled() {
            return Err(UpdateError::Cancelled);
        }
        builder.add(e);
    }
    let built = builder.build_report().map_err(UpdateError::Build)?;

    if track.cancelled() {
        return Err(UpdateError::Cancelled);
    }
    track.emit(UpdatePhase::Writing);
    crate::fsutil::atomic_write(&final_path, &built.bytes).map_err(UpdateError::Io)?;
    let error_list_failure =
        store_error_list(&errors_path, index_version, scanned.errors.paths()).err();

    Ok(UpdateReport {
        entries: scanned_entries - built.dropped_collisions,
        excluded_dirs: scanned.excluded_dirs,
        errors: scanned.errors,
        index_path: final_path,
        index_version,
        error_list_failure,
    })
}

/// Replaces the Error list with this Update's, or removes it if there were no
/// errors. The new Index is already in place, so the caller reports a failure
/// instead of failing the Update; a list that cannot be written is removed
/// rather than left to describe an older one.
fn store_error_list(path: &Path, index_version: u64, errors: &[PathError]) -> std::io::Result<()> {
    if errors.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    crate::fsutil::atomic_write(path, &encode_error_list(index_version, errors)).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}
