//! Update progress: the snapshot type, its sink and the shared counters
//! the scan threads update.

use std::time::{Duration, SystemTime};

/// The stage of an Update that a progress snapshot describes.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum UpdatePhase {
    Scanning,
    Building,
    Writing,
}

/// `SystemTime` as whole Unix seconds in JSON, the shape of the Server's
/// `update_progress` event.
pub(crate) mod unix_secs {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    pub fn serialize<S: Serializer>(time: &SystemTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(
            time.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<SystemTime, D::Error> {
        Ok(UNIX_EPOCH + Duration::from_secs(u64::deserialize(d)?))
    }
}

/// The exit code of `locate64 update` when it was stopped on request.
pub const UPDATE_CANCELLED_EXIT: u8 = 130;

/// The line `locate64 update` prints on stderr for a path it could not scan.
/// The GUI host reads it back with [`parse_path_error_line`].
pub fn format_path_error_line(path: &str, message: &str) -> String {
    format!("  {path}: {message}")
}

/// The path and message of a line made by [`format_path_error_line`].
pub fn parse_path_error_line(line: &str) -> Option<(&str, &str)> {
    let (path, message) = line.strip_prefix("  ")?.rsplit_once(": ")?;
    (!path.is_empty()).then_some((path, message))
}

/// A snapshot of a running Update. Counts grow while scanning; the one
/// final correction after the scan (to the exact Entries and errors kept)
/// can lower them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UpdateProgress {
    pub phase: UpdatePhase,
    /// Files, symlinks and other non-directories seen so far.
    pub files: u64,
    /// Directories seen so far, Roots included.
    pub folders: u64,
    /// Sum of the file sizes (what Folder size sums), not disk usage.
    pub bytes: u64,
    /// Paths that could not be scanned so far.
    pub errors: u64,
    /// A recently entered directory (sampled; the scan is parallel).
    pub recent_dir: String,
    #[serde(with = "crate::update_progress::unix_secs")]
    pub started: SystemTime,
}

/// Where snapshots go. Called from scan threads.
pub type ProgressSink<'a> = &'a (dyn Fn(&UpdateProgress) + Sync);

/// One Root of an Update starting or finishing its scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootProgress<'a> {
    /// The scan of the Root with this Published path began.
    Started { published_path: &'a str },
    /// The scan of the Root ended with this many Entries.
    Finished {
        published_path: &'a str,
        entries: usize,
        elapsed: Duration,
    },
}

/// Where [`RootProgress`] goes. Called from scan threads.
pub type RootSink<'a> = &'a (dyn Fn(RootProgress<'_>) + Sync);
/// Time since some fixed point; injectable so throttling is testable.
///
/// Why this shape: core builds for wasm32, where `Instant::now` panics, so
/// time is a plain `Duration` from a caller-chosen origin. It is a borrowed
/// `Fn` (not a trait) because it is borrowed for the length of one Update,
/// never owned, and a test needs only a closure over a cell. The GUI and Server have their own clocks
/// for their own needs (see `docs/agents/test-seams.md`).
pub type UpdateClock<'a> = &'a (dyn Fn() -> Duration + Sync);

#[cfg(feature = "native")]
pub(crate) use tracker::Tracker;

#[cfg(feature = "native")]
mod tracker {
    use super::{ProgressSink, RootProgress, RootSink, UpdateClock, UpdatePhase, UpdateProgress};
    use crate::error_list::PathError;
    use crate::index::{Entry, EntryKind};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Instant, SystemTime};

    const MIN_INTERVAL_MS: u64 = 250;

    /// Shared counters of one Update, plus its sink, clock and cancel flag.
    pub(crate) struct Tracker<'a> {
        sink: Option<ProgressSink<'a>>,
        cancel: Option<&'a AtomicBool>,
        also_cancel: Option<&'a AtomicBool>,
        clock: Option<UpdateClock<'a>>,
        started: SystemTime,
        t0: Instant,
        files: AtomicU64,
        folders: AtomicU64,
        bytes: AtomicU64,
        errors: AtomicU64,
        last_ms: AtomicU64,
        recent: Mutex<String>,
        /// Serialises snapshot + sink call so snapshots arrive in order.
        gate: Mutex<()>,
        roots: Option<RootSink<'a>>,
    }

    impl<'a> Tracker<'a> {
        pub(crate) fn new(
            sink: Option<ProgressSink<'a>>,
            cancel: Option<&'a AtomicBool>,
            also_cancel: Option<&'a AtomicBool>,
            clock: Option<UpdateClock<'a>>,
        ) -> Self {
            Tracker {
                sink,
                cancel,
                also_cancel,
                clock,
                started: SystemTime::now(),
                t0: Instant::now(),
                files: AtomicU64::new(0),
                folders: AtomicU64::new(0),
                bytes: AtomicU64::new(0),
                errors: AtomicU64::new(0),
                last_ms: AtomicU64::new(0),
                recent: Mutex::new(String::new()),
                gate: Mutex::new(()),
                roots: None,
            }
        }

        pub(crate) fn with_root_sink(mut self, roots: Option<RootSink<'a>>) -> Self {
            self.roots = roots;
            self
        }

        pub(crate) fn root_progress(&self, progress: RootProgress<'_>) {
            if let Some(roots) = self.roots {
                roots(progress);
            }
        }

        pub(crate) fn count_error(&self) {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }

        /// Replaces the running counts with the exact ones of what was kept.
        pub(crate) fn correct(&self, entries: &[Entry], errors: &[PathError]) {
            let (mut files, mut folders, mut bytes) = (0, 0, 0);
            for e in entries {
                if e.kind == EntryKind::Dir {
                    folders += 1;
                } else {
                    files += 1;
                    bytes += e.size;
                }
            }
            self.files.store(files, Ordering::Relaxed);
            self.folders.store(folders, Ordering::Relaxed);
            self.bytes.store(bytes, Ordering::Relaxed);
            self.errors.store(errors.len() as u64, Ordering::Relaxed);
        }

        pub(crate) fn cancelled(&self) -> bool {
            [self.cancel, self.also_cancel]
                .into_iter()
                .flatten()
                .any(|c| c.load(Ordering::Relaxed))
        }

        pub(crate) fn now_ms(&self) -> u64 {
            let d = match self.clock {
                Some(c) => c(),
                None => self.t0.elapsed(),
            };
            d.as_millis() as u64
        }

        pub(crate) fn count(&self, e: &Entry) {
            if e.kind == EntryKind::Dir {
                self.folders.fetch_add(1, Ordering::Relaxed);
            } else {
                self.files.fetch_add(1, Ordering::Relaxed);
                self.bytes.fetch_add(e.size, Ordering::Relaxed);
            }
        }

        fn snapshot(&self, phase: UpdatePhase) -> UpdateProgress {
            UpdateProgress {
                phase,
                files: self.files.load(Ordering::Relaxed),
                folders: self.folders.load(Ordering::Relaxed),
                bytes: self.bytes.load(Ordering::Relaxed),
                errors: self.errors.load(Ordering::Relaxed),
                recent_dir: self.recent.lock().unwrap().clone(),
                started: self.started,
            }
        }

        /// Sends a snapshot now (a phase change).
        pub(crate) fn emit(&self, phase: UpdatePhase) {
            if let Some(sink) = self.sink {
                let _gate = self.gate.lock().unwrap();
                self.last_ms.store(self.now_ms(), Ordering::Relaxed);
                sink(&self.snapshot(phase));
            }
        }

        /// Sends a scanning snapshot if enough time has passed since the last.
        pub(crate) fn tick(&self) {
            let Some(sink) = self.sink else { return };
            let Ok(_gate) = self.gate.try_lock() else {
                return;
            };
            let now = self.now_ms();
            let last = self.last_ms.load(Ordering::Relaxed);
            if now.saturating_sub(last) >= MIN_INTERVAL_MS {
                self.last_ms.store(now, Ordering::Relaxed);
                sink(&self.snapshot(UpdatePhase::Scanning));
            }
        }

        pub(crate) fn enter(&self, published: &str) {
            if let Ok(mut r) = self.recent.try_lock() {
                r.clear();
                r.push_str(published);
            }
        }
    }
}
