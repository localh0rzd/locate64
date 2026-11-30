//! A worker thread that does only the newest job it was given, after the
//! jobs have stopped coming for a moment. The Preview pane uses it so that
//! holding an arrow key asks the Server for the Hit it stops on, not for
//! every Hit it passes.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

struct Slot<J> {
    job: Option<J>,
    /// Counts every submit and clear; a job is current while it is the last.
    generation: u64,
    /// The owner is gone: the worker ends.
    closed: bool,
}

struct Shared<J> {
    slot: Mutex<Slot<J>>,
    wake: Condvar,
}

fn lock<J>(shared: &Shared<J>) -> MutexGuard<'_, Slot<J>> {
    shared.slot.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hands jobs to one worker thread. Dropping it ends the thread, at once when
/// it is idle or debouncing, and after the job it is running otherwise.
pub struct Latest<J> {
    shared: Arc<Shared<J>>,
}

impl<J: Send + 'static> Latest<J> {
    /// Starts the worker. `work` gets a job and a function that says whether
    /// it is still the newest (nothing was submitted or cleared since); a
    /// long job should check it between steps and before publishing.
    pub fn spawn(
        debounce: Duration,
        work: impl FnMut(J, &dyn Fn() -> bool) + Send + 'static,
    ) -> Latest<J> {
        Self::spawn_observing(debounce, || {}, work)
    }

    /// [`Latest::spawn`], calling `debouncing` each time the worker is about
    /// to wait out the debounce of a job (for tests: a drop is then known to
    /// find a job still debouncing). The hook runs with the queue locked: it
    /// must not call `submit`, `clear` or drop the `Latest`.
    #[doc(hidden)]
    pub fn spawn_observing(
        debounce: Duration,
        debouncing: impl Fn() + Send + 'static,
        mut work: impl FnMut(J, &dyn Fn() -> bool) + Send + 'static,
    ) -> Latest<J> {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot {
                job: None,
                generation: 0,
                closed: false,
            }),
            wake: Condvar::new(),
        });
        let worker = shared.clone();
        std::thread::spawn(move || {
            let shared = worker;
            let mut slot = lock(&shared);
            loop {
                while slot.job.is_none() && !slot.closed {
                    slot = shared.wake.wait(slot).unwrap_or_else(|e| e.into_inner());
                }
                if slot.closed {
                    return;
                }
                let seen = slot.generation;
                debouncing();
                slot = shared
                    .wake
                    .wait_timeout(slot, debounce)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                if slot.closed {
                    return;
                }
                if slot.generation != seen {
                    continue; // newer jobs are still coming
                }
                let Some(job) = slot.job.take() else { continue };
                drop(slot);
                let current = || lock(&shared).generation == seen;
                work(job, &current);
                slot = lock(&shared);
            }
        });
        Latest { shared }
    }

    /// Replaces the waiting job (and makes a running one stale).
    pub fn submit(&self, job: J) {
        let mut slot = lock(&self.shared);
        slot.generation += 1;
        slot.job = Some(job);
        self.shared.wake.notify_all();
    }

    /// Drops the waiting job and makes a running one stale.
    pub fn clear(&self) {
        let mut slot = lock(&self.shared);
        slot.generation += 1;
        slot.job = None;
    }
}

impl<J> Drop for Latest<J> {
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
        self.shared.wake.notify_all();
    }
}
