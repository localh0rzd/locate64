//! The time that the GUI's timers (a TTL, a timeout) read, so that a test
//! moves it instead of waiting for it.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A source of `Instant`s for code that compares them with deadlines.
///
/// Why this shape: UI timers (a TTL, a timeout) need monotonic time that a
/// wall-clock change cannot move, and the threads that wait on them need
/// [`Clock::real_wait`] to notice a test moving the clock. Core (wasm-safe
/// `Duration`) and the Server (Unix seconds, async waits) differ on purpose.
pub trait Clock: Send + Sync + std::fmt::Debug + 'static {
    /// The current time.
    fn now(&self) -> Instant;

    /// How long a thread that wants to wait `wait` of this clock's time for
    /// an event really blocks before it looks at the clock again. The system
    /// clock answers `wait`; a test clock answers a short slice, so that the
    /// waiter notices the clock being moved.
    fn real_wait(&self, wait: Duration) -> Duration {
        wait
    }
}

/// The real time.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A clock that stands still until [`ManualClock::advance`] moves it (or its
/// auto-advance hook does).
#[derive(Debug)]
pub struct ManualClock {
    base: Instant,
    offset: Mutex<Duration>,
    /// While it answers true, a wait on this clock moves the clock by the
    /// whole wait at once: the test says that nothing the waiter waits for
    /// can still arrive.
    idle: Mutex<Option<Hook<dyn Fn() -> bool + Send + Sync>>>,
    /// Called on every wait: how a test sees that a waiter is waiting.
    on_wait: Mutex<Option<Hook<dyn Fn() + Send + Sync>>>,
    /// The real time of the last move of the clock.
    last_move: Mutex<Instant>,
}

/// A boxed test hook with a placeholder `Debug`, so a struct holding one can
/// still derive `Debug`.
struct Hook<F: ?Sized>(Box<F>);

impl<F: ?Sized> std::fmt::Debug for Hook<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hook")
    }
}

/// How long a waiter on a [`ManualClock`] really blocks per look at the clock.
const SLICE: Duration = Duration::from_millis(1);
/// How long a waiter may see the clock stand still before the test fails.
const STUCK: Duration = Duration::from_secs(10);

impl ManualClock {
    pub fn new() -> Self {
        ManualClock {
            base: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
            idle: Mutex::new(None),
            on_wait: Mutex::new(None),
            last_move: Mutex::new(Instant::now()),
        }
    }

    /// Moves the clock forward.
    pub fn advance(&self, by: Duration) {
        *self.offset.lock().unwrap() += by;
        *self.last_move.lock().unwrap() = Instant::now();
    }

    /// Calls `observer` on every wait on this clock.
    pub fn on_wait(&self, observer: impl Fn() + Send + Sync + 'static) {
        *self.on_wait.lock().unwrap() = Some(Hook(Box::new(observer)));
    }

    /// Makes every wait on this clock end at its deadline at once while
    /// `idle` holds.
    pub fn advance_waits_while(&self, idle: impl Fn() -> bool + Send + Sync + 'static) {
        *self.idle.lock().unwrap() = Some(Hook(Box::new(idle)));
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        self.base + *self.offset.lock().unwrap()
    }

    fn real_wait(&self, wait: Duration) -> Duration {
        if let Some(observer) = &*self.on_wait.lock().unwrap() {
            (observer.0)();
        }
        let jump = {
            let idle = self.idle.lock().unwrap();
            idle.as_ref().is_some_and(|hook| (hook.0)())
        };
        if jump {
            self.advance(wait);
        }
        assert!(
            self.last_move.lock().unwrap().elapsed() < STUCK,
            "a wait on a ManualClock that nothing moved for {STUCK:?} of real time"
        );
        wait.min(SLICE)
    }
}
