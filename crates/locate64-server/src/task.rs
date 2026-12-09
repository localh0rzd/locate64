//! `tokio::spawn` and `spawn_blocking` that carry the caller's `tracing`
//! subscriber into the new task or thread. A subscriber that was set for one
//! thread (a test's capture, see `test_log`) would otherwise miss the events
//! of every task the Server spawns. With a global subscriber (a real Server)
//! this changes nothing. `clippy.toml` forbids the tokio functions elsewhere.
#![allow(clippy::disallowed_methods)]
use std::future::Future;
use tokio::task::{JoinHandle, JoinSet};
use tracing::instrument::WithSubscriber;

pub(crate) fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(future.with_current_subscriber())
}

/// `set.spawn`, with the subscriber carried over.
pub(crate) fn spawn_in<T: Send + 'static>(
    set: &mut JoinSet<T>,
    future: impl Future<Output = T> + Send + 'static,
) {
    set.spawn(future.with_current_subscriber());
}

pub(crate) fn spawn_blocking<F, R>(work: F) -> JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    tokio::task::spawn_blocking(move || tracing::dispatcher::with_default(&dispatch, work))
}

/// The executor of hyper's HTTP/2 connections: the streams' tasks keep the
/// subscriber of the connection.
#[derive(Clone, Copy, Default)]
pub(crate) struct Executor;

impl<F> hyper::rt::Executor<F> for Executor
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    fn execute(&self, future: F) {
        spawn(future);
    }
}
