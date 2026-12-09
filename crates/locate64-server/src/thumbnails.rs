//! The thumbnail cache: generated thumbnails on disk under the data
//! directory, least recently used evicted past a byte cap, and failures
//! remembered (in memory) until a TTL passes so that a broken file is not
//! decoded again on every scroll. Also the global limit on thumbnails being
//! generated at once, and one generation per key at a time.
//!
//! A key names the source as it was when decoded (Scan path, length, mtime)
//! and the bucket, so a changed file is a new key and its old thumbnail ages
//! out. Keys are hashed: no response or file name mentions a Scan path
//! (ADR-0006).
//!
//! The mutex guards bookkeeping only; files are read, written and removed
//! after it is released.
use crate::ContentSettings;
use locate64_core::content::ThumbnailFormat;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

/// Failures remembered at most; past it the expired ones go first.
const MAX_NEGATIVE: usize = 10_000;

/// Makes the name of each write's temporary file unique.
static TEMP: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Thumbnails {
    dir: PathBuf,
    cap: u64,
    ttl: u64,
    timeout: Duration,
    pub(crate) max_source_bytes: u64,
    /// The ffmpeg that makes video thumbnails, when one was found at start-up.
    ffmpeg: Option<PathBuf>,
    /// The helper that rasterizes SVGs, when one was found at start-up.
    svg_renderer: Option<crate::svg::Renderer>,
    permits: Arc<Semaphore>,
    state: Arc<Mutex<State>>,
    /// Requests answered from the cache; counted, not logged per request.
    hits: AtomicU64,
}

#[derive(Default)]
struct State {
    /// Key to (bytes, recency, format).
    entries: HashMap<String, (u64, u64, ThumbnailFormat)>,
    /// Recency to key, oldest first; every entry has exactly one.
    order: BTreeMap<u64, String>,
    total: u64,
    clock: u64,
    /// Key to the time (Unix seconds) at which the failure is forgotten.
    failed: HashMap<String, u64>,
    /// Keys being generated, so that concurrent misses share one decode.
    flights: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
}

pub(crate) enum Lookup {
    Hit(Vec<u8>, ThumbnailFormat),
    /// Decoding this failed recently.
    Failed,
    Miss,
}

fn suffix(format: ThumbnailFormat) -> &'static str {
    match format {
        ThumbnailFormat::WebP => "webp",
        ThumbnailFormat::Jpeg => "jpg",
    }
}

fn format_of(suffix_: &str) -> Option<ThumbnailFormat> {
    [ThumbnailFormat::WebP, ThumbnailFormat::Jpeg]
        .into_iter()
        .find(|f| suffix(*f) == suffix_)
}

impl State {
    fn bump(&mut self, key: &str) -> Option<(u64, ThumbnailFormat)> {
        let (len, recency, format) = self.entries.get_mut(key)?;
        self.order.remove(recency);
        self.clock += 1;
        *recency = self.clock;
        self.order.insert(self.clock, key.to_string());
        Some((*len, *format))
    }

    fn insert(&mut self, key: &str, len: u64, format: ThumbnailFormat) {
        self.remove(key);
        self.clock += 1;
        self.entries
            .insert(key.to_string(), (len, self.clock, format));
        self.order.insert(self.clock, key.to_string());
        self.total += len;
    }

    fn remove(&mut self, key: &str) {
        if let Some((len, recency, _)) = self.entries.remove(key) {
            self.order.remove(&recency);
            self.total -= len;
        }
    }

    /// Takes out the least recently used entries until the cap holds; the
    /// caller deletes their files once it has released the lock.
    fn evict(&mut self, cap: u64) -> Vec<(String, ThumbnailFormat)> {
        let mut victims = Vec::new();
        while self.total > cap {
            let Some((_, key)) = self.order.pop_first() else {
                break;
            };
            if let Some((len, _, format)) = self.entries.remove(&key) {
                self.total -= len;
                victims.push((key, format));
            }
        }
        victims
    }
}

impl Thumbnails {
    /// Opens the cache under `data_dir`, keeping what an earlier run left
    /// there (the oldest files are the least recently used).
    pub(crate) fn new(
        data_dir: &Path,
        settings: &ContentSettings,
        ffmpeg: Option<PathBuf>,
        svg_renderer: Option<crate::svg::Renderer>,
    ) -> Thumbnails {
        let dir = data_dir.join("thumbnails");
        let _ = std::fs::create_dir_all(&dir);
        let mut found: Vec<(SystemTime, String, u64, ThumbnailFormat)> = Vec::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let parsed = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.rsplit_once('.'))
                .and_then(|(key, ext)| Some((key.to_string(), format_of(ext)?)));
            let (Some((key, format)), Ok(m)) = (parsed, entry.metadata()) else {
                // a write that never finished, or not ours
                let _ = std::fs::remove_file(&path);
                continue;
            };
            found.push((m.modified().unwrap_or(UNIX_EPOCH), key, m.len(), format));
        }
        found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let mut state = State::default();
        for (_, key, len, format) in found {
            state.insert(&key, len, format);
        }
        let victims = state.evict(settings.thumbnail_cache_bytes);
        let cache = Thumbnails {
            dir,
            cap: settings.thumbnail_cache_bytes,
            ttl: settings.thumbnail_negative_ttl.as_secs(),
            timeout: settings.thumbnail_timeout,
            max_source_bytes: settings.thumbnail_max_source_bytes,
            ffmpeg,
            svg_renderer,
            permits: Arc::new(Semaphore::new(settings.thumbnail_concurrency.max(1))),
            state: Arc::new(Mutex::new(state)),
            hits: AtomicU64::new(0),
        };
        cache.delete(victims);
        cache
    }

    pub(crate) fn key(scan_path: &Path, length: u64, mtime: SystemTime, bucket: u32) -> String {
        let (secs, nanos) = match mtime.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
            Err(e) => (
                -(e.duration().as_secs() as i64),
                e.duration().subsec_nanos(),
            ),
        };
        // the raw bytes: a path that is not UTF-8 must not collide with
        // another that differs only where it is invalid
        let path = scan_path.as_os_str().as_encoded_bytes();
        let mut hash = Sha256::new();
        hash.update((path.len() as u64).to_le_bytes());
        hash.update(path);
        for n in [length, secs as u64, u64::from(nanos), u64::from(bucket)] {
            hash.update(n.to_le_bytes());
        }
        crate::auth::to_hex(&hash.finalize())
    }

    fn file(&self, key: &str, format: ThumbnailFormat) -> PathBuf {
        self.dir.join(format!("{key}.{}", suffix(format)))
    }

    /// Deletes evicted files, after the lock is released. A fresh `store` of
    /// the same key can land in between and lose its file here; the next
    /// `lookup` finds it gone and forgets the entry, so the cost is one
    /// regeneration.
    fn delete(&self, victims: Vec<(String, ThumbnailFormat)>) {
        for (key, format) in victims {
            let _ = std::fs::remove_file(self.file(&key, format));
        }
    }

    /// How many requests the cache has answered since start-up.
    pub(crate) fn hits(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }

    pub(crate) fn lookup(&self, key: &str, now: u64) -> Lookup {
        let (format, recency) = {
            let mut state = self.state.lock().unwrap();
            if let Some(&until) = state.failed.get(key) {
                if now < until {
                    // a remembered failure is answered from the cache too
                    self.hits.fetch_add(1, Ordering::Relaxed);
                    return Lookup::Failed;
                }
                state.failed.remove(key);
            }
            let Some((_, format)) = state.bump(key) else {
                return Lookup::Miss;
            };
            (format, state.clock)
        };
        let path = self.file(key, format);
        match std::fs::read(&path) {
            Ok(bytes) => {
                // so that the order survives a restart
                if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                    let _ = f.set_modified(SystemTime::now());
                }
                self.hits.fetch_add(1, Ordering::Relaxed);
                Lookup::Hit(bytes, format)
            }
            Err(_) => {
                // gone from disk: forget it, unless it was stored again
                // since (the recency then differs)
                let mut state = self.state.lock().unwrap();
                if state.entries.get(key).is_some_and(|e| e.1 == recency) {
                    state.remove(key);
                }
                Lookup::Miss
            }
        }
    }

    /// Caches `bytes` for `key`; a failure recorded for it is cleared.
    pub(crate) fn store(&self, key: &str, bytes: &[u8], format: ThumbnailFormat) {
        let len = bytes.len() as u64;
        if len > self.cap {
            return;
        }
        let tmp = self.dir.join(format!(
            "{key}.{}.tmp",
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        if std::fs::write(&tmp, bytes)
            .and_then(|()| std::fs::rename(&tmp, self.file(key, format)))
            .is_err()
        {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        let victims = {
            let mut state = self.state.lock().unwrap();
            state.failed.remove(key);
            state.insert(key, len, format);
            state.evict(self.cap)
        };
        self.delete(victims);
    }

    /// Remembers that decoding `key` failed, until the TTL passes.
    pub(crate) fn store_failure(&self, key: &str, now: u64) {
        let mut state = self.state.lock().unwrap();
        if state.failed.len() >= MAX_NEGATIVE {
            state.failed.retain(|_, until| now < *until);
        }
        if state.failed.len() < MAX_NEGATIVE {
            state.failed.insert(key.to_string(), now + self.ttl);
        }
    }

    /// Waits for the turn to generate `key`; whoever held it before may have
    /// cached the result, so look again afterwards. The turn ends when the
    /// guard is dropped, wherever that happens. (The per-item timeout of
    /// `run` does not cover this wait: the holder is itself bounded by it.)
    pub(crate) async fn flight(&self, key: &str) -> Flight {
        let lock = self
            .state
            .lock()
            .unwrap()
            .flights
            .entry(key.to_string())
            .or_default()
            .clone();
        Flight {
            held: Some(lock.lock_owned().await),
            key: key.to_string(),
            state: self.state.clone(),
        }
    }

    /// Whether videos can be thumbnailed (ffmpeg was found at start-up).
    pub(crate) fn has_ffmpeg(&self) -> bool {
        self.ffmpeg.is_some()
    }

    /// Whether SVGs can be rasterized (the helper was found at start-up).
    pub(crate) fn has_svg_renderer(&self) -> bool {
        self.svg_renderer.is_some()
    }

    /// The thumbnail of the SVG in `file`, drawn by the helper process,
    /// which is killed at the per-item timeout counted from now (the same
    /// reason as `video_frame`).
    pub(crate) fn svg_thumbnail(
        &self,
        file: &std::fs::File,
        bucket: u32,
    ) -> Option<(Vec<u8>, ThumbnailFormat)> {
        crate::svg::render(
            self.svg_renderer.as_ref()?,
            file,
            bucket,
            self.max_source_bytes,
            self.timeout,
        )
    }

    /// A frame of the video in `file` as PNG bytes, within `bucket`. Called
    /// from inside a job: ffmpeg is killed at the per-item timeout counted
    /// from now, since a blocking thread cannot be stopped from outside.
    pub(crate) fn video_frame(&self, file: &std::fs::File, bucket: u32) -> Option<Vec<u8>> {
        crate::video::frame(self.ffmpeg.as_deref()?, file, bucket, self.timeout)
    }

    /// Runs `job` on a blocking thread under the concurrency limit and the
    /// per-item timeout (see `run_limited`).
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Limited> {
        run_limited(self.permits.clone(), self.timeout, job).await
    }
}

/// The turn to generate one key; dropping it hands the turn on.
pub(crate) struct Flight {
    held: Option<tokio::sync::OwnedMutexGuard<()>>,
    key: String,
    state: Arc<Mutex<State>>,
}

impl Drop for Flight {
    fn drop(&mut self) {
        drop(self.held.take());
        let mut state = self.state.lock().unwrap();
        // nobody else waits when only the map still holds it
        if state
            .flights
            .get(&self.key)
            .is_some_and(|l| Arc::strong_count(l) == 1)
        {
            state.flights.remove(&self.key);
        }
    }
}

/// Why `run_limited` gave no result.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Limited {
    /// Out of time. `started` says whether the job had begun running; if not,
    /// it only waited for a permit and nothing is known about the file.
    TimedOut { started: bool },
    /// The job panicked or the limiter shut down.
    Failed,
}

/// Runs `job` on a blocking thread once a permit is free, within `timeout`
/// counted from the call (waiting for the permit included). A job that has
/// started cannot be stopped, so it keeps its permit until it ends even when
/// the caller has given up on it.
pub(crate) async fn run_limited<T: Send + 'static>(
    permits: Arc<Semaphore>,
    timeout: Duration,
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Limited> {
    let started = Arc::new(AtomicBool::new(false));
    let flag = started.clone();
    let run = async {
        let permit = permits.acquire_owned().await.map_err(|_| Limited::Failed)?;
        crate::task::spawn_blocking(move || {
            let _permit = permit;
            flag.store(true, Ordering::SeqCst);
            job()
        })
        .await
        .map_err(|_| Limited::Failed)
    };
    match tokio::time::timeout(timeout, run).await {
        Ok(result) => result,
        Err(_) => Err(Limited::TimedOut {
            started: started.load(Ordering::SeqCst),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn settings(cap: u64) -> ContentSettings {
        ContentSettings {
            thumbnail_cache_bytes: cap,
            ..ContentSettings::default()
        }
    }

    fn mtime_of(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[cfg(unix)]
    #[test]
    fn paths_differing_only_in_invalid_utf8_have_different_keys() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let key = |bytes: &[u8]| {
            Thumbnails::key(Path::new(OsStr::from_bytes(bytes)), 1, mtime_of(1), 128)
        };
        assert_ne!(key(b"/a/\xff.png"), key(b"/a/\xfe.png"));
        assert_eq!(key(b"/a/\xff.png"), key(b"/a/\xff.png"));
    }

    #[test]
    fn storing_a_key_twice_counts_its_bytes_once() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Thumbnails::new(dir.path(), &settings(1000), None, None);
        cache.store("k", &[1; 10], ThumbnailFormat::Jpeg);
        cache.store("k", &[2; 10], ThumbnailFormat::Jpeg);
        assert_eq!(cache.state.lock().unwrap().total, 10);
        assert!(matches!(cache.lookup("k", 0), Lookup::Hit(b, _) if b == [2; 10]));
        // no temporary file is left behind
        let names: Vec<_> = std::fs::read_dir(dir.path().join("thumbnails"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn a_late_success_replaces_a_recorded_failure() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Thumbnails::new(dir.path(), &settings(1000), None, None);
        cache.store_failure("k", 100);
        assert!(matches!(cache.lookup("k", 100), Lookup::Failed));
        cache.store("k", &[1; 4], ThumbnailFormat::WebP);
        assert!(matches!(
            cache.lookup("k", 100),
            Lookup::Hit(_, ThumbnailFormat::WebP)
        ));
    }

    #[test]
    fn opening_rebuilds_recency_from_mtimes_drops_temp_files_and_honours_a_smaller_cap() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("thumbnails");
        std::fs::create_dir_all(&sub).unwrap();
        for (name, secs) in [("new.jpg", 300), ("old.webp", 100), ("mid.jpg", 200)] {
            let f = std::fs::File::create(sub.join(name)).unwrap();
            f.set_len(10).unwrap();
            f.set_modified(mtime_of(secs)).unwrap();
        }
        std::fs::write(sub.join("half.7.tmp"), b"partial").unwrap();
        // 30 bytes held, room for two: the oldest goes
        let cache = Thumbnails::new(dir.path(), &settings(25), None, None);
        assert!(!sub.join("half.7.tmp").exists());
        assert!(!sub.join("old.webp").exists());
        assert!(sub.join("mid.jpg").exists() && sub.join("new.jpg").exists());
        assert_eq!(cache.state.lock().unwrap().total, 20);
        assert!(matches!(cache.lookup("mid", 0), Lookup::Hit(..)));
        assert!(matches!(cache.lookup("old", 0), Lookup::Miss));
    }

    #[tokio::test]
    async fn a_second_job_waits_for_the_permit() {
        let permits = Arc::new(Semaphore::new(1));
        let (release, hold) = mpsc::channel::<()>();
        let first = crate::task::spawn(run_limited(
            permits.clone(),
            Duration::from_secs(60),
            move || {
                hold.recv().unwrap();
                1
            },
        ));
        // wait until the first job has the permit
        while permits.available_permits() != 0 {
            tokio::task::yield_now().await;
        }
        let second =
            crate::task::spawn(run_limited(permits.clone(), Duration::from_secs(60), || 2));
        let mut second = Box::pin(second);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), &mut second)
                .await
                .is_err(),
            "the second job ran while the first held the only permit"
        );
        release.send(()).unwrap();
        assert_eq!(first.await.unwrap(), Ok(1));
        assert_eq!(second.await.unwrap(), Ok(2));
    }

    #[tokio::test]
    async fn a_timed_out_job_keeps_its_permit_until_it_ends() {
        let permits = Arc::new(Semaphore::new(1));
        let (release, hold) = mpsc::channel::<()>();
        let slow = run_limited(permits.clone(), Duration::from_millis(50), move || {
            hold.recv().unwrap();
        })
        .await;
        assert_eq!(slow, Err(Limited::TimedOut { started: true }));
        assert_eq!(permits.available_permits(), 0);
        release.send(()).unwrap();
        // the permit comes back once the job has ended
        let _ = permits.acquire().await.unwrap();
    }

    #[tokio::test]
    async fn waiting_for_a_permit_counts_against_the_timeout_and_says_the_job_never_started() {
        let permits = Arc::new(Semaphore::new(1));
        let _held = permits.clone().acquire_owned().await.unwrap();
        let waited = run_limited(permits, Duration::from_millis(50), || 1).await;
        assert_eq!(waited, Err(Limited::TimedOut { started: false }));
    }

    #[tokio::test]
    async fn a_permit_wait_timeout_records_no_failure() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Thumbnails::new(
            dir.path(),
            &ContentSettings {
                thumbnail_concurrency: 1,
                thumbnail_timeout: Duration::from_millis(50),
                ..ContentSettings::default()
            },
            None,
            None,
        );
        let _held = cache.permits.clone().acquire_owned().await.unwrap();
        let outcome = cache.run(|| ()).await;
        assert_eq!(outcome, Err(Limited::TimedOut { started: false }));
        // the caller records a failure only for a started job, so the key is
        // still a plain miss
        assert!(matches!(cache.lookup("k", 0), Lookup::Miss));
    }

    #[tokio::test]
    async fn dropping_a_flight_midway_frees_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Thumbnails::new(dir.path(), &settings(1000), None, None);
        let flight = cache.flight("k").await;
        assert_eq!(cache.state.lock().unwrap().flights.len(), 1);
        drop(flight);
        assert!(cache.state.lock().unwrap().flights.is_empty());
    }
}
