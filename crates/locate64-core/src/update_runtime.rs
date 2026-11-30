//! Local Update progress and stop requests through files (ADR-0012).
//!
//! A running local Update publishes `<db>.progress` in the runtime directory
//! and polls `<db>.stop` there. Any client lists running Updates with
//! [`running_updates`] and stops one with [`request_stop`]. The Update lock
//! in the data directory stays the only truth for "is running".
//!
//! Files are named by Database name only, so two data directories that share
//! a runtime directory and a Database name would share files; the lock of the
//! data directory being read decides, so at worst a reader deletes the other
//! one's file and the writer recreates it within a second.

use crate::config::DatabaseDef;
use crate::update::{UpdateError, UpdateOptions, UpdateReport, index_path, lock_path, update_with};
use crate::update_progress::{UpdatePhase, UpdateProgress};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PROGRESS_EXT: &str = "progress";
/// How often the stop file is polled, and the least time between two
/// rewrites of the progress file.
const POLL: Duration = Duration::from_secs(1);

/// Who started an Update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateTrigger {
    /// `locate64 update` typed in a shell.
    Hand,
    /// The OS timer.
    Timer,
    /// The GUI.
    Gui,
}

impl UpdateTrigger {
    /// Text for the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateTrigger::Hand => "hand",
            UpdateTrigger::Timer => "timer",
            UpdateTrigger::Gui => "gui",
        }
    }

    /// Whether a person started it (anything but the timer).
    pub fn started_by_hand(self) -> bool {
        self != UpdateTrigger::Timer
    }
}

/// A local Update that is running now, as read from its progress file.
/// When the lock is held but the file cannot be read (yet), `pid` is 0 and
/// `trigger` is `Hand` as placeholders: read them as "unknown", with an empty
/// snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningUpdate {
    pub database: String,
    pub progress: UpdateProgress,
    pub pid: u32,
    pub trigger: UpdateTrigger,
    /// Entries of the Index before this Update, if there was one.
    pub previous_entries: Option<u64>,
}

impl RunningUpdate {
    /// A person started it (not the timer).
    pub fn started_by_hand(&self) -> bool {
        self.trigger.started_by_hand()
    }
}

/// The on-disk form of a progress file.
#[derive(Serialize, Deserialize)]
struct ProgressFile {
    phase: UpdatePhase,
    files: u64,
    folders: u64,
    bytes: u64,
    errors: u64,
    recent_dir: String,
    started_ms: u64,
    pid: u32,
    trigger: UpdateTrigger,
    /// Redundant with `trigger`; for readers outside locate64 that only want
    /// to know whether a person started the Update.
    #[serde(default)]
    started_by_hand: bool,
    previous_entries: Option<u64>,
}

fn unix_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The per-user runtime directory for progress and stop files:
/// `$LOCATE64_RUNTIME_DIR` if set (tests, unusual setups), else the runtime
/// directory on Linux (`$XDG_RUNTIME_DIR/locate64`), the per-user temp
/// directory elsewhere, and `data_dir` when there is neither.
pub fn default_runtime_dir(data_dir: &Path) -> PathBuf {
    if let Some(d) = std::env::var_os("LOCATE64_RUNTIME_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    #[cfg(target_os = "linux")]
    {
        match dirs::runtime_dir() {
            Some(d) => d.join("locate64"),
            None => data_dir.to_path_buf(),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = data_dir;
        std::env::temp_dir().join("locate64")
    }
}

/// Where a Database's Update progress is published.
pub fn progress_path(runtime_dir: &Path, database: &str) -> PathBuf {
    runtime_dir.join(format!("{database}.{PROGRESS_EXT}"))
}

/// Where a stop request for a Database's Update is written.
pub fn stop_path(runtime_dir: &Path, database: &str) -> PathBuf {
    runtime_dir.join(format!("{database}.stop"))
}

/// Whether an Update of `database` holds its lock now.
fn lock_held(data_dir: &Path, database: &str) -> bool {
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lock_path(data_dir, database))
    else {
        return false;
    };
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => false,
        Err(fs4::TryLockError::WouldBlock) => true,
        Err(fs4::TryLockError::Error(_)) => false,
    }
}

/// The local Updates running now. A progress file whose Database lock is not
/// held is debris from a crash: it is skipped and deleted. Sorted by name.
pub fn running_updates(runtime_dir: &Path, data_dir: &Path) -> Vec<RunningUpdate> {
    let Ok(rd) = std::fs::read_dir(runtime_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(PROGRESS_EXT) {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|n| n.to_str()) else {
            continue;
        };
        if !lock_held(data_dir, name) {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        // The lock says it is running; a file that can't be read yet (just
        // started, or from another version) still counts, with an empty snapshot.
        let parsed = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<ProgressFile>(&t).ok());
        let Some(f) = parsed else {
            out.push(RunningUpdate {
                database: name.to_string(),
                progress: UpdateProgress {
                    phase: UpdatePhase::Scanning,
                    files: 0,
                    folders: 0,
                    bytes: 0,
                    errors: 0,
                    recent_dir: String::new(),
                    started: SystemTime::now(),
                },
                pid: 0,
                trigger: UpdateTrigger::Hand,
                previous_entries: None,
            });
            continue;
        };
        let phase = f.phase;
        out.push(RunningUpdate {
            database: name.to_string(),
            progress: UpdateProgress {
                phase,
                files: f.files,
                folders: f.folders,
                bytes: f.bytes,
                errors: f.errors,
                recent_dir: f.recent_dir,
                started: UNIX_EPOCH + Duration::from_millis(f.started_ms),
            },
            pid: f.pid,
            trigger: f.trigger,
            previous_entries: f.previous_entries,
        });
    }
    out.sort_by(|a, b| a.database.cmp(&b.database));
    out
}

/// Asks the running Update of `database` to stop; it notices within about a
/// second. Returns false, writing nothing, when no Update holds the lock.
pub fn request_stop(runtime_dir: &Path, data_dir: &Path, database: &str) -> std::io::Result<bool> {
    if !crate::config::valid_database_name(database) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid database name `{database}`"),
        ));
    }
    if !lock_held(data_dir, database) {
        return Ok(false);
    }
    std::fs::create_dir_all(runtime_dir)?;
    std::fs::write(stop_path(runtime_dir, database), b"")?;
    Ok(true)
}

/// Waits up to `timeout` for no Update of `database` to hold its lock;
/// false if one still does. Polls every 100 ms (less when `timeout` is
/// nearer).
pub fn wait_until_idle(data_dir: &Path, database: &str, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        if !lock_held(data_dir, database) {
            return true;
        }
        let elapsed = start.elapsed();
        if elapsed >= timeout {
            return false;
        }
        std::thread::sleep((timeout - elapsed).min(Duration::from_millis(100)));
    }
}

/// [`update_with`] that also publishes its progress file in `runtime_dir`
/// and obeys a stop file there (as well as any `cancel` flag in `options`;
/// `progress` and `clock` still apply, the sink after the file write).
/// Once it holds the lock it clears a stale stop file and starts polling for
/// a new one; the progress file is removed before the lock is released. An
/// Update that is refused the lock touches neither file.
pub fn update_published(
    db: &DatabaseDef,
    data_dir: &Path,
    runtime_dir: &Path,
    trigger: UpdateTrigger,
    options: &UpdateOptions,
) -> Result<UpdateReport, UpdateError> {
    let _ = std::fs::create_dir_all(runtime_dir);
    let name = db.name();
    let progress_file = progress_path(runtime_dir, name);
    let progress_tmp = runtime_dir.join(format!("{name}.{PROGRESS_EXT}.tmp"));
    let stop_file = stop_path(runtime_dir, name);

    // read under the lock: before it, another Update may be replacing the Index
    let previous_entries: Mutex<Option<u64>> = Mutex::new(None);
    let stop_requested = AtomicBool::new(false);
    // set under the lock: before it, a stop file is another Update's
    let armed = AtomicBool::new(false);
    let last_write: Mutex<Option<(Duration, UpdatePhase)>> = Mutex::new(None);
    // the options' clock when there is one, else real time since the start
    let t0 = Instant::now();
    let now = || options.clock_fn().map_or_else(|| t0.elapsed(), |c| c());
    let stop_poll = options.poll_interval_override().unwrap_or(POLL);
    let outer = options.sink();
    let on_locked = || {
        // a stop request from before this Update is not for it
        let _ = std::fs::remove_file(&stop_file);
        *previous_entries.lock().unwrap() = crate::index::Index::open(index_path(data_dir, name))
            .ok()
            .map(|i| i.len() as u64);
        armed.store(true, Ordering::SeqCst);
    };
    // The newest snapshot the throttle kept back, handled under the same lock
    // as the file writes, so the poll thread below can publish it when the
    // scan goes quiet (it has long stretches without a tick). A snapshot that
    // is on disk is not kept: nothing is rewritten without news.
    let latest: Mutex<Option<UpdateProgress>> = Mutex::new(None);
    let on_finished = || {
        // Nothing is published after the file is gone: the poll thread's
        // write takes this same `last_write` lock and finds `latest` empty.
        let _guard = last_write.lock().unwrap();
        *latest.lock().unwrap() = None;
        let _ = std::fs::remove_file(&progress_file);
        let _ = std::fs::remove_file(&progress_tmp);
    };
    let write_file = |p: &UpdateProgress| {
        let f = ProgressFile {
            phase: p.phase,
            files: p.files,
            folders: p.folders,
            bytes: p.bytes,
            errors: p.errors,
            recent_dir: p.recent_dir.clone(),
            started_ms: unix_ms(p.started),
            pid: std::process::id(),
            trigger,
            started_by_hand: trigger.started_by_hand(),
            previous_entries: *previous_entries.lock().unwrap(),
        };
        // write aside and rename, so a reader never sees half a file
        if let Ok(text) = serde_json::to_string(&f)
            && std::fs::write(&progress_tmp, text).is_ok()
        {
            let _ = std::fs::rename(&progress_tmp, &progress_file);
        }
    };
    let sink = |p: &UpdateProgress| {
        {
            let mut last = last_write.lock().unwrap();
            // every phase change is written; the throttle is within a phase
            if last.is_none_or(|(t, phase)| phase != p.phase || now().saturating_sub(t) >= POLL) {
                *last = Some((now(), p.phase));
                *latest.lock().unwrap() = None;
                write_file(p);
            } else {
                *latest.lock().unwrap() = Some(p.clone());
            }
        }
        if let Some(outer) = outer {
            outer(p);
        }
    };
    // Called on every stop poll: writes a kept-back snapshot once the file is
    // older than POLL. A write in progress (a slow disk) holds the lock: skip
    // it this poll, so the stop file is still looked at on time.
    let publish_latest = || {
        let mut last = match last_write.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::WouldBlock) => return,
            Err(e @ std::sync::TryLockError::Poisoned(_)) => panic!("{e}"),
        };
        if let Some((t, _)) = *last
            && now().saturating_sub(t) >= POLL
            && let Some(p) = latest.lock().unwrap().take()
        {
            *last = Some((now(), p.phase));
            write_file(&p);
        }
    };
    let polled = options.polled_hook();
    let options = options
        .clone()
        .progress(&sink)
        .also_cancel(&stop_requested)
        .locked(&on_locked)
        .finished(&on_finished);

    let (done_tx, done_rx) = mpsc::channel::<()>();
    std::thread::scope(|s| {
        let (stop_file, stop_requested, armed) = (&stop_file, &stop_requested, &armed);
        let publish_latest = &publish_latest;
        s.spawn(move || {
            // Real time, not options.clock: a stop comes as a `<db>.stop` file
            // from another process, which a fake clock cannot make appear
            // sooner. Tests shorten the wait through the poll interval. The
            // wait ends at once when the Update ends (sender dropped).
            while let Err(mpsc::RecvTimeoutError::Timeout) = done_rx.recv_timeout(stop_poll) {
                publish_latest();
                if armed.load(Ordering::SeqCst) && stop_file.exists() {
                    stop_requested.store(true, Ordering::Relaxed);
                    let _ = std::fs::remove_file(stop_file);
                }
                if let Some(polled) = polled {
                    polled();
                }
            }
        });
        let r = update_with(db, data_dir, &options);
        drop(done_tx);
        r
    })
}
