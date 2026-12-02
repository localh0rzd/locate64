//! The Guest's per-address limits: new searches per minute, open streaming
//! searches, and content bytes per minute.
//!
//! Addresses are keyed as sign-in limiting keys them ([`crate::ratelimit::key_of`]:
//! an IPv6 /64 is one address) and time is the Server's injectable clock. A
//! limit of `0` is off.
//!
//! Searches and content bytes are counted in fixed one-minute windows per
//! address. A window starts with the address's first admission (looking
//! at a budget starts none), so a burst across a boundary can reach about
//! twice a limit. Memory is bounded: windows expire after a minute and are
//! dropped, and at [`MAX_ADDRESSES`] a batch of the oldest makes room.
use crate::clock::Clock;
use crate::stream::{PerUserSlots, SlotPermit};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

/// Length of a window, in seconds.
const WINDOW: u64 = 60;
/// Addresses tracked at once, per limit.
const MAX_ADDRESSES: usize = 100_000;
/// Windows evicted at once when the table is full, so that a flood of new
/// addresses does not scan the whole table for each one.
const EVICT_BATCH: usize = MAX_ADDRESSES / 16;

/// Which limit a refusal is about, as the 429 body and the audit line name it.
#[derive(Clone, Copy, Debug)]
pub enum Limit {
    Searches,
    Streams,
    ContentBytes,
}

impl Limit {
    pub fn name(self) -> &'static str {
        match self {
            Limit::Searches => "searches",
            Limit::Streams => "streams",
            Limit::ContentBytes => "content_bytes",
        }
    }
}

pub struct GuestLimits {
    clock: Arc<dyn Clock>,
    searches_per_minute: u64,
    content_bytes_per_minute: u64,
    searches: Windows,
    content: Windows,
    streams: Arc<PerUserSlots>,
    /// `usize::MAX` when the limit is off.
    stream_limit: usize,
}

#[derive(Default)]
struct Windows(Mutex<Table>);

#[derive(Default)]
struct Table {
    map: HashMap<IpAddr, Window>,
    last_pruned: u64,
}

#[derive(Clone, Copy)]
struct Window {
    start: u64,
    used: u64,
}

impl Window {
    fn ends(&self) -> u64 {
        self.start + WINDOW
    }
}

/// The address a request's limits are kept under; one for requests without
/// connection info.
fn key(addr: Option<IpAddr>) -> IpAddr {
    addr.map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), crate::ratelimit::key_of)
}

impl Table {
    fn prune(&mut self, now: u64) {
        if self.last_pruned != now {
            self.last_pruned = now;
            self.map.retain(|_, w| w.ends() > now);
        }
    }
}

impl Windows {
    /// Runs `f` on the address's current window (a fresh one when none or
    /// expired), which a use starts.
    fn with<T>(&self, addr: IpAddr, now: u64, f: impl FnOnce(&mut Window) -> T) -> T {
        let mut t = self.0.lock().unwrap();
        t.prune(now);
        if t.map.len() >= MAX_ADDRESSES && !t.map.contains_key(&addr) {
            // EVICT_BATCH windows go, all no newer than the cutoff (the
            // EVICT_BATCH-th oldest start); which of them go is arbitrary,
            // so ones at the cutoff may go before strictly older ones
            let mut starts: Vec<u64> = t.map.values().map(|w| w.start).collect();
            let (_, cutoff, _) = starts.select_nth_unstable(EVICT_BATCH);
            let cutoff = *cutoff;
            let mut left = EVICT_BATCH;
            t.map.retain(|_, w| {
                let evict = left > 0 && w.start <= cutoff;
                if evict {
                    left -= 1;
                }
                !evict
            });
        }
        let w = t.map.entry(addr).or_insert(Window {
            start: now,
            used: 0,
        });
        if w.ends() <= now {
            *w = Window {
                start: now,
                used: 0,
            };
        }
        f(w)
    }

    /// Looks at the address's current window, starting none.
    fn peek<T>(&self, addr: IpAddr, now: u64, f: impl FnOnce(&Window) -> T) -> Option<T> {
        let t = self.0.lock().unwrap();
        t.map.get(&addr).filter(|w| w.ends() > now).map(f)
    }

    /// Runs `f` on the address's window that started at `start`, if it is
    /// still the current one.
    fn with_started_at(&self, addr: IpAddr, start: u64, f: impl FnOnce(&mut Window)) {
        if let Some(w) = self.0.lock().unwrap().map.get_mut(&addr)
            && w.start == start
        {
            f(w);
        }
    }
}

/// Whole seconds until the window ends: never 0.
fn wait(w: &Window, now: u64) -> u64 {
    w.ends().saturating_sub(now).max(1)
}

impl GuestLimits {
    pub fn new(
        clock: Arc<dyn Clock>,
        searches_per_minute: u64,
        streams: usize,
        content_bytes_per_minute: u64,
    ) -> GuestLimits {
        GuestLimits {
            clock,
            searches_per_minute,
            content_bytes_per_minute,
            searches: Windows::default(),
            content: Windows::default(),
            streams: Arc::default(),
            stream_limit: match streams {
                0 => usize::MAX,
                n => n,
            },
        }
    }

    /// Counts one new search, or says how many seconds to wait. A refused
    /// search is not counted.
    pub fn count_search(&self, addr: Option<IpAddr>) -> Result<(), u64> {
        if self.searches_per_minute == 0 {
            return Ok(());
        }
        let now = self.clock.now();
        self.searches.with(key(addr), now, |w| {
            if w.used >= self.searches_per_minute {
                return Err(wait(w, now));
            }
            w.used += 1;
            Ok(())
        })
    }

    /// A slot for one more open streaming search of this address; `None` when
    /// it holds the limit. Dropping the slot frees it.
    pub fn stream_slot(&self, addr: Option<IpAddr>) -> Option<Arc<SlotPermit>> {
        self.streams
            .acquire(&format!("guest:{}", key(addr)), self.stream_limit)
    }

    /// Whether the address has content budget left, charging nothing and
    /// starting no window: the cheap early refusal, before work is done.
    pub fn content_check(&self, addr: Option<IpAddr>) -> Result<(), u64> {
        if self.content_bytes_per_minute == 0 {
            return Ok(());
        }
        let now = self.clock.now();
        match self.content.peek(key(addr), now, |w| {
            (w.used >= self.content_bytes_per_minute).then(|| wait(w, now))
        }) {
            Some(Some(seconds)) => Err(seconds),
            _ => Ok(()),
        }
    }

    /// The one rule for content bytes (downloads, previews, thumbnails): a
    /// response of `want` bytes is admitted while the address has any budget
    /// left, and refused only when it is spent. That includes a response
    /// of no bytes (a HEAD, a 416, an empty file), which charges nothing but
    /// is not served from a spent budget either.
    ///
    /// On admission `min(want, left)` bytes are reserved at once, so parallel
    /// requests cannot share the same bytes. The [`ContentGrant`] charges
    /// what is sent beyond the reservation as it goes, to the window of that
    /// moment (a file bigger than the budget overdraws it, and a long
    /// download is charged in a later window for what it sends there; a
    /// running response is never cut), and gives back what was reserved
    /// but not sent when it is dropped.
    pub fn content_admit(
        self: &Arc<Self>,
        addr: Option<IpAddr>,
        want: u64,
    ) -> Result<ContentGrant, u64> {
        if self.content_bytes_per_minute == 0 {
            return Ok(ContentGrant::none());
        }
        let (addr, now) = (key(addr), self.clock.now());
        self.content.with(addr, now, |w| {
            if w.used >= self.content_bytes_per_minute {
                return Err(wait(w, now));
            }
            let reserved = want.min(self.content_bytes_per_minute - w.used);
            w.used += reserved;
            Ok(ContentGrant {
                live: Some(Live {
                    limits: self.clone(),
                    addr,
                    window_start: w.start,
                    reserved_left: reserved,
                }),
            })
        })
    }
}

/// What [`GuestLimits::content_admit`] let through; tell it what is sent.
pub struct ContentGrant {
    live: Option<Live>,
}

struct Live {
    limits: Arc<GuestLimits>,
    addr: IpAddr,
    window_start: u64,
    reserved_left: u64,
}

impl ContentGrant {
    /// Nothing is counted: for a signed-in User, or a limit that is off.
    pub fn none() -> ContentGrant {
        ContentGrant { live: None }
    }

    /// `bytes` were handed to the client: they come off the reservation, and
    /// anything beyond it is charged to the current window.
    pub fn sent(&mut self, bytes: u64) {
        let Some(live) = &mut self.live else {
            return;
        };
        let covered = bytes.min(live.reserved_left);
        live.reserved_left -= covered;
        let extra = bytes - covered;
        if extra > 0 {
            let now = live.limits.clock.now();
            live.limits.content.with(live.addr, now, |w| {
                w.used = w.used.saturating_add(extra);
            });
        }
    }
}

impl Drop for ContentGrant {
    /// Gives back the reserved bytes that were not sent, if the window they
    /// were charged to is still the address's current one.
    fn drop(&mut self) {
        if let Some(live) = &self.live
            && live.reserved_left > 0
        {
            live.limits
                .content
                .with_started_at(live.addr, live.window_start, |w| {
                    w.used = w.used.saturating_sub(live.reserved_left);
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_table_evicts_a_batch_of_the_oldest_windows_and_stays_bounded() {
        let w = Windows::default();
        for i in 0..MAX_ADDRESSES as u32 {
            w.with(IpAddr::V4(Ipv4Addr::from(i)), 0, |w| w.used += 1);
        }
        assert_eq!(w.0.lock().unwrap().map.len(), MAX_ADDRESSES);
        w.with(IpAddr::V4(Ipv4Addr::from(u32::MAX)), 1, |_| ());
        let len = w.0.lock().unwrap().map.len();
        assert_eq!(len, MAX_ADDRESSES - EVICT_BATCH + 1);
        // expired windows are dropped
        w.with(IpAddr::V4(Ipv4Addr::LOCALHOST), WINDOW + 1, |_| ());
        assert_eq!(w.0.lock().unwrap().map.len(), 1);
    }
}
