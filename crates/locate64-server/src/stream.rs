//! Streaming mode of Server search: the per-User search slots, the
//! cancellation token tied to a request, and the NDJSON lines.
//!
//! # The NDJSON response
//!
//! When a search is still evaluating after the Streaming threshold, the
//! response to `POST /api/v1/search` is `200 application/x-ndjson` with
//! `X-Accel-Buffering: no`, and one JSON object per line:
//!
//! 1. one **header**, sent before any Hit:
//!    `{"type":"header","mode":"stream","sort":"name","direction":"asc",
//!    "index_versions":{"main":3}}`. `sort` and `direction` echo the request
//!    (`ranked` and `asc` by default); the Hits are **not** in that order,
//!    the client sorts them;
//! 2. any number of **batches**, in no particular order, at most 1,000 Hits
//!    each: `{"type":"hits","hits":[...]}` with the Hit shape of the paged
//!    mode, each Hit sent once;
//! 3. one **trailer**:
//!    `{"type":"trailer","total":N,"capped":false,"complete":true,
//!    "warnings":[...]}`. `total` counts the Hits sent; `capped` says the Hit
//!    cap cut the stream (there are more, and the Hits sent are the first
//!    found, not the best); `complete` is true only when nothing was capped
//!    or unsearchable.
//!
//! A stream that ends without a trailer was cut short (the Server stopped,
//! guest access was turned off under a Guest's stream, the connection broke) and is not complete. Closing the connection cancels
//! the evaluation; nothing more is sent, so a trailer never says "cancelled".
//! A request that cannot be evaluated
//! at all (malformed Query, unknown Database) is answered with the JSON error
//! shape before any stream starts, and `"stream": false` in the request
//! always gets the JSON first page instead.
use axum::body::Bytes;
use serde_json::Value;
use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use tokio::sync::mpsc;

/// What a test may hook into a search evaluation: called on the evaluation's
/// thread just before it scans, with the request's cancellation token.
#[derive(Clone)]
pub struct SearchHook(pub Arc<dyn Fn(&AtomicBool) + Send + Sync>);

impl std::fmt::Debug for SearchHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SearchHook")
    }
}

/// Hits per batch line.
pub const BATCH_HITS: usize = 1000;

/// Lines queued for a client that is not reading yet; the evaluation waits
/// when the queue is full.
pub const QUEUED_LINES: usize = 4;

/// How many things a User has running at once (searches, event streams),
/// with a limit per use. (A "permit", not a "slot": results.rs calls a stored
/// result a slot.)
#[derive(Default)]
pub struct PerUserSlots {
    running: Mutex<HashMap<String, usize>>,
}

/// One running search of a User; dropping it frees the slot.
pub struct SlotPermit {
    slots: Arc<PerUserSlots>,
    user: String,
}

impl PerUserSlots {
    /// A slot for `user`, unless `limit` searches of theirs are running.
    pub fn acquire(self: &Arc<Self>, user: &str, limit: usize) -> Option<Arc<SlotPermit>> {
        let mut running = self.running.lock().unwrap();
        let n = running.entry(user.to_string()).or_default();
        if *n >= limit.max(1) {
            return None;
        }
        *n += 1;
        Some(Arc::new(SlotPermit {
            slots: self.clone(),
            user: user.to_string(),
        }))
    }
}

impl Drop for SlotPermit {
    fn drop(&mut self) {
        let mut running = self.slots.running.lock().unwrap();
        if let Some(n) = running.get_mut(&self.user) {
            *n -= 1;
            if *n == 0 {
                running.remove(&self.user);
            }
        }
    }
}

/// A cancellation token that is set when this guard is dropped, so that
/// dropping a request (the client closed the connection) stops its evaluation.
#[derive(Default)]
pub struct CancelOnDrop(Arc<AtomicBool>);

impl CancelOnDrop {
    pub fn new() -> CancelOnDrop {
        CancelOnDrop::default()
    }

    pub fn token(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The response body: lines from the evaluation. Dropping it (the connection
/// closed) cancels the evaluation, and closes the channel so that a send
/// waiting for room fails.
pub struct LineStream {
    pub rx: mpsc::Receiver<Bytes>,
    pub _cancel: CancelOnDrop,
    /// A slot that stays taken until the body is dropped.
    pub _held: Option<Arc<SlotPermit>>,
}

impl futures_core::Stream for LineStream {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.get_mut().rx.poll_recv(cx).map(|line| line.map(Ok))
    }
}

/// What ends a long-running response of the Guest when guest access is
/// turned off (and perhaps on again): the signal fires on every switch-off
/// after it was taken. A User's has none, and never fires.
pub struct GuestEnd(Option<tokio::sync::watch::Receiver<u64>>);

impl GuestEnd {
    pub fn new(signal: Option<tokio::sync::watch::Receiver<u64>>) -> GuestEnd {
        GuestEnd(signal)
    }

    /// Completes at the next switch-off; never, for a User.
    pub async fn fired(&mut self) {
        match &mut self.0 {
            Some(signal) => {
                // a closed signal (the Server is gone) ends the response too
                let _ = signal.changed().await;
            }
            None => std::future::pending().await,
        }
    }

    /// Whether guest access was turned off since the signal was taken.
    pub fn has_fired(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|s| s.has_changed().unwrap_or(true))
    }
}

/// Queues `line` for the client like `blocking_send` (so a slow client
/// holds the evaluation back), but gives up when the Guest's `end` fires
/// meanwhile, so that a client that stopped reading cannot hold a thread
/// and a search slot after guest access was turned off. False when the
/// client is gone or the response must end. Call from a blocking thread.
pub fn send_line(tx: &mpsc::Sender<Bytes>, end: &mut GuestEnd, line: Bytes) -> bool {
    tokio::runtime::Handle::current().block_on(async {
        tokio::select! {
            biased;
            () = end.fired() => false,
            sent = tx.send(line) => sent.is_ok(),
        }
    })
}

/// `value` as one NDJSON line.
pub fn line(value: &Value) -> Bytes {
    let mut text = value.to_string();
    text.push('\n');
    Bytes::from(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn bytes(text: &'static str) -> Bytes {
        Bytes::from_static(text.as_bytes())
    }

    /// A channel of one place, already full, and a signal to end on.
    fn full_channel() -> (
        mpsc::Sender<Bytes>,
        mpsc::Receiver<Bytes>,
        tokio::sync::watch::Sender<u64>,
        GuestEnd,
    ) {
        let (tx, rx) = mpsc::channel(1);
        tx.try_send(bytes("queued")).unwrap();
        let (off, signal) = tokio::sync::watch::channel(0);
        (tx, rx, off, GuestEnd::new(Some(signal)))
    }

    async fn within<T>(what: &str, f: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), f)
            .await
            .unwrap_or_else(|_| panic!("timed out: {what}"))
    }

    #[tokio::test]
    async fn a_send_held_up_by_an_unread_receiver_ends_when_the_guests_signal_fires() {
        let (tx, _rx, off, mut end) = full_channel();
        let sender = tokio::task::spawn_blocking(move || send_line(&tx, &mut end, bytes("more")));
        // the sender is waiting for room; the receiver is not read
        off.send_modify(|n| *n += 1);
        assert!(!within("the held-up send gave up", sender).await.unwrap());
    }

    #[tokio::test]
    async fn a_waiting_send_succeeds_once_the_receiver_drains_and_fails_once_it_is_dropped() {
        let (tx, mut rx, _off, mut end) = full_channel();
        let t = tx.clone();
        let sender = tokio::task::spawn_blocking(move || send_line(&t, &mut end, bytes("more")));
        assert_eq!(rx.recv().await.unwrap(), bytes("queued"));
        assert!(within("the send went through", sender).await.unwrap());
        assert_eq!(rx.recv().await.unwrap(), bytes("more"));

        tx.try_send(bytes("queued")).unwrap();
        let mut user = GuestEnd::new(None);
        let sender = tokio::task::spawn_blocking(move || send_line(&tx, &mut user, bytes("lost")));
        drop(rx);
        assert!(
            !within("the send saw the receiver go", sender)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn a_signal_taken_later_sees_only_later_switch_offs_and_a_user_has_none() {
        let off = tokio::sync::watch::channel(0).0;
        off.send_modify(|n| *n += 1);
        let end = GuestEnd::new(Some(off.subscribe()));
        // taken after the first switch-off, so it has not fired
        assert!(!end.has_fired());
        off.send_modify(|n| *n += 1);
        assert!(end.has_fired());
        assert!(!GuestEnd::new(None).has_fired());
    }
}
