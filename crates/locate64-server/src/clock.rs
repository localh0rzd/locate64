//! Injectable time, so that sessions and rate limits are testable without
//! sleeping.
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Whole seconds since the Unix epoch.
///
/// Why this shape: sessions, tokens and rate limits are wall-clock facts (they
/// are stored and compared as Unix seconds), and the Server's timers are async,
/// so a test clock must also complete `wait_until` when it is moved. The GUI
/// (monotonic `Instant`) and core (wasm-safe `Duration`) differ on purpose.
pub trait Clock: Send + Sync {
    fn now(&self) -> u64;

    /// Completes once [`Clock::now`] is at least `deadline`; never earlier.
    fn wait_until(&self, deadline: u64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn wait_until(&self, deadline: u64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            // `now` truncates, so sleeping the difference never wakes early
            loop {
                let wait = deadline.saturating_sub(self.now());
                if wait == 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(wait)).await;
            }
        })
    }
}

/// A clock that only moves when told to. Meant for tests: it is public so
/// that integration tests can inject it with `Server::start_with_clock`.
pub struct ManualClock {
    now: AtomicU64,
    moved: tokio::sync::Notify,
}

impl ManualClock {
    pub fn new(start: u64) -> ManualClock {
        ManualClock {
            now: AtomicU64::new(start),
            moved: tokio::sync::Notify::new(),
        }
    }

    pub fn advance(&self, by: Duration) {
        self.now.fetch_add(by.as_secs(), Ordering::SeqCst);
        self.moved.notify_waiters();
    }
}

impl Clock for ManualClock {
    fn now(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    fn wait_until(&self, deadline: u64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            loop {
                let moved = self.moved.notified();
                tokio::pin!(moved);
                moved.as_mut().enable();
                if self.now() >= deadline {
                    return;
                }
                moved.await;
            }
        })
    }
}
