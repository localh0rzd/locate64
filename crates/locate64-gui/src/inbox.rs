//! The events that arrive from other threads while the UI thread is busy, put together before it
//! looks at them: a Server that streams a million Hits sends a thousand batches, and the window
//! has to order and show the rows once for all that waited, not once per batch.

use locate64_core::search_window::SearchWindowEvent;
use std::sync::Mutex;

/// Events waiting for the UI thread, in the order they arrived.
#[derive(Default)]
pub struct Inbox {
    queue: Mutex<Vec<SearchWindowEvent>>,
}

impl Inbox {
    /// Queues `event`. `true` when nothing waited: the caller wakes the UI thread (once; the
    /// events that come before it takes them are taken with this one).
    pub fn push(&self, event: SearchWindowEvent) -> bool {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.push(event);
        queue.len() == 1
    }

    /// Takes what waits. Batches of the same stream that come before the next other event are one batch.
    pub fn take(&self) -> Vec<SearchWindowEvent> {
        let queue = std::mem::take(&mut *self.queue.lock().unwrap_or_else(|e| e.into_inner()));
        let mut events: Vec<SearchWindowEvent> = Vec::with_capacity(queue.len());
        for event in queue {
            let SearchWindowEvent::StreamBatchReceived {
                generation,
                source,
                hits,
            } = event
            else {
                events.push(event);
                continue;
            };
            // Into the stream's batch among those since the last other event: two Servers that
            // stream at once send batches that alternate, and each stream's own order is kept.
            let earlier = events
                .iter_mut()
                .rev()
                .take_while(|e| matches!(e, SearchWindowEvent::StreamBatchReceived { .. }))
                .find_map(|e| match e {
                    SearchWindowEvent::StreamBatchReceived {
                        generation: g,
                        source: s,
                        hits: h,
                    } if *g == generation && *s == source => Some(h),
                    _ => None,
                });
            match earlier {
                Some(earlier) => earlier.extend(hits),
                None => events.push(SearchWindowEvent::StreamBatchReceived {
                    generation,
                    source,
                    hits,
                }),
            }
        }
        events
    }
}

/// How long the UI thread waits before it looks at the inbox: nothing when the last look was
/// longer than `pace` ago (the first answer is shown at once), else what is left of `pace`.
pub fn wait_before_drain(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
    pace: std::time::Duration,
) -> std::time::Duration {
    match last {
        Some(last) => pace.saturating_sub(now.saturating_duration_since(last)),
        None => std::time::Duration::ZERO,
    }
}
