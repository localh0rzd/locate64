//! Rate limiting of failed sign-ins, per username and per address.
//!
//! The per-username limit alone would let anyone lock a User (the Admin
//! above all) out of password sign-in by failing five times every window.
//! So an address the User has recently signed in from is exempt from it:
//! there only the per-address limit applies, and a flood from elsewhere
//! cannot keep the User out of their usual places.
//!
//! A lockout starts short and doubles with every further failure: the first
//! costs a minute, so a User who mistyped a few times is soon back in, while
//! a guesser is held to a few tries an hour.
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;

/// How long a failed sign-in counts, in seconds.
const WINDOW: u64 = 60 * 60;
/// The lockout after the failure that reaches a limit, in seconds; each
/// further failure within the window doubles it.
const FIRST_LOCKOUT: u64 = 60;
/// The longest lockout, in seconds.
const MAX_LOCKOUT: u64 = 15 * 60;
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

/// Seconds left of the lockout `times` has earned, when it is at `limit`:
/// [`FIRST_LOCKOUT`] after the latest failure, doubled for every failure past
/// the limit, at most [`MAX_LOCKOUT`]. `None` once it has run out.
fn wait(times: &VecDeque<u64>, limit: usize, now: u64) -> Option<u64> {
    let over = times.len().checked_sub(limit)?;
    // past 2^10 the cap applies anyway; the bound keeps the shift in range
    let lockout = (FIRST_LOCKOUT << over.min(10)).min(MAX_LOCKOUT);
    let until = times.back()? + lockout;
    (until > now).then(|| until - now)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const ADDR: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    #[test]
    fn the_lockout_starts_at_a_minute_doubles_and_stops_at_fifteen() {
        let limiter = SignInLimiter::default();
        let mut now = 0;
        for _ in 0..USER_LIMIT {
            assert!(limiter.begin("u", ADDR, now).is_ok());
        }
        // one failure past the limit each time the lockout runs out
        for expected in [60, 120, 240, 480, 900, 900] {
            assert_eq!(limiter.begin("u", ADDR, now).err(), Some(expected));
            now += expected;
            assert!(limiter.begin("u", ADDR, now).is_ok());
        }
    }
}
