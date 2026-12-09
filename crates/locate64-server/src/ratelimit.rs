//! Rate limiting of failed sign-ins, per username and per address.
//!
//! The per-username limit alone would let anyone lock a User (the Admin
//! above all) out of password sign-in by failing five times every window.
//! So an address the User has recently signed in from is exempt from it:
//! there only the per-address limit applies, and a flood from elsewhere
//! cannot keep the User out of their usual places.
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;

/// How long a failed sign-in counts, in seconds.
pub const WINDOW: u64 = 15 * 60;
/// Failures within the window after which a username is locked out.
const USER_LIMIT: usize = 5;
/// Failures within the window after which an address is locked out. Higher
/// than the per-username limit so that one household behind one NAT
/// address is not locked out by a single mistyped password.
const ADDRESS_LIMIT: usize = 10;
/// How long, in seconds, an address a User signed in from stays exempt from
/// that User's per-username limit.
const KNOWN_FOR: u64 = 30 * 24 * 60 * 60;

#[derive(Default)]
pub struct SignInLimiter {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    users: HashMap<String, VecDeque<u64>>,
    addrs: HashMap<IpAddr, VecDeque<u64>>,
    /// (username, address key) of successful sign-ins, with the latest time.
    /// Only a correct password adds an entry, so a flood cannot grow it.
    known: HashMap<(String, IpAddr), u64>,
}

/// A sign-in that has been counted as a failure until it succeeds.
pub struct Attempt {
    user: String,
    addr: IpAddr,
    at: u64,
}

/// What an address is limited as: IPv4 addresses one by one, IPv6 ones by
/// /64, since one host or site commonly holds a whole /64.
pub(crate) fn key_of(addr: IpAddr) -> IpAddr {
    match addr.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6((u128::from(v6) & (u128::MAX << 64)).into()),
        v4 => v4,
    }
}

fn prune(times: &mut VecDeque<u64>, now: u64) {
    while times.front().is_some_and(|t| t + WINDOW <= now) {
        times.pop_front();
    }
}

/// Seconds until `times` drops below `limit`, when it is at it.
fn wait(times: &VecDeque<u64>, limit: usize, now: u64) -> Option<u64> {
    (times.len() >= limit).then(|| (times[times.len() - limit] + WINDOW).saturating_sub(now))
}

impl SignInLimiter {
    /// Counts an attempt as a failure up front (so concurrent guesses are
    /// all counted), or says how many seconds to wait. Blocked attempts are
    /// not counted.
    pub fn begin(&self, username: &str, addr: IpAddr, now: u64) -> Result<Attempt, u64> {
        let user = username.to_lowercase();
        let addr = key_of(addr);
        let mut inner = self.inner.lock().unwrap();
        inner.users.retain(|_, t| {
            prune(t, now);
            !t.is_empty()
        });
        inner.addrs.retain(|_, t| {
            prune(t, now);
            !t.is_empty()
        });
        inner.known.retain(|_, at| *at + KNOWN_FOR > now);
        let known = inner.known.contains_key(&(user.clone(), addr));
        let by_user = inner
            .users
            .get(&user)
            .filter(|_| !known)
            .and_then(|t| wait(t, USER_LIMIT, now));
        let by_addr = inner
            .addrs
            .get(&addr)
            .and_then(|t| wait(t, ADDRESS_LIMIT, now));
        if let Some(secs) = by_user.into_iter().chain(by_addr).max() {
            return Err(secs.max(1));
        }
        inner.users.entry(user.clone()).or_default().push_back(now);
        inner.addrs.entry(addr).or_default().push_back(now);
        Ok(Attempt {
            user,
            addr,
            at: now,
        })
    }

    /// The sign-in succeeded: it does not count as a failure after all, and
    /// its address is now known for the User.
    pub fn succeeded(&self, attempt: Attempt) {
        let mut inner = self.inner.lock().unwrap();
        let drop_one = |times: Option<&mut VecDeque<u64>>| {
            if let Some(times) = times
                && let Some(i) = times.iter().rposition(|t| *t == attempt.at)
            {
                times.remove(i);
            }
        };
        drop_one(inner.users.get_mut(&attempt.user));
        drop_one(inner.addrs.get_mut(&attempt.addr));
        inner.known.insert((attempt.user, attempt.addr), attempt.at);
    }
}
