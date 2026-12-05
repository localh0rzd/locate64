//! Non-blocking existence checks (desktop-integration/03).
//!
//! A stat on a dead network mount can hang for minutes, so each probe runs on
//! a thread of its own and the caller waits at most the per-path timeout for
//! it. The unit of failure is a *key*: the mount or share a path lives on
//! (see [`KeyResolver`]). A probe still running at its deadline is abandoned
//! (its thread is *hung* until the OS returns) and marks its key unreachable;
//! every other path under that key then answers `Unreachable` at once,
//! without a probe, so a batch of 10,000 Hits on one dead share costs one
//! timeout rather than 10,000.
//!
//! A *key* is an OS mount or share (not a Root in the CONTEXT.md sense): the
//! unit that goes away as a whole.
//!
//! Rules that keep this bounded and fair:
//!
//! * **Only a timeout marks a key.** A stat that fails in time (permission
//!   denied, I/O error) is `Unreachable` for that path alone.
//! * **At most one hung probe per key.** A key with a hung probe answers
//!   `Unreachable` from that fact, however many batches or TTLs pass, and is
//!   not probed again until the probe returns. A late success clears this (the
//!   share is back); a late *failure* keeps the key marked for another
//!   [`CheckerConfig::ttl`] from the moment it fails.
//! * **Known keys.** A key one of whose probes has returned in time stays
//!   known until it hangs. A known key is probed up to
//!   [`CheckerConfig::key_cap`] at a time and is always admitted when a
//!   worker is free, however many probes are hung elsewhere. An unknown key
//!   gets one probe at a time. If a known key dies mid-batch, its up to
//!   `key_cap` probes in flight are given up together and stay hung (so
//!   a key never holds more than `key_cap` hung threads).
//! * **Bounded workers.** At most [`CheckerConfig::workers`] non-hung probes
//!   run at once; a hung probe is a thread blocked in the OS, which is cheap.
//!   [`CheckerConfig::max_hung`] (default 64) is a safety valve only: with
//!   that many probes hung, probes on *unknown* keys are not started (their
//!   paths answer `Unreachable`, uncached, and the model asks again at the
//!   next selection event). That needs more than `max_hung` simultaneously
//!   dead mounts; known keys keep working even then.
//! * **No backlog.** A probe starts only when a worker is free, so its
//!   deadline counts from its start. Paths wait in the caller, per key, and
//!   keys take turns, so a key at its cap does not hold up the others.
//! * [`ExistenceChecker::exists`] blocks its caller: run it on a thread of its
//!   own, never the UI thread or the action worker (see [`Checks`]).

use crate::clock::{Clock, SystemClock};
use locate64_core::search_window::{PathState, SearchWindowEvent};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Looks at the filesystem for one path. May block for a long time.
pub trait FsProbe: Send + Sync + 'static {
    /// Whether `path` exists, is gone, or could not be checked.
    fn probe(&self, path: &str) -> PathState;
}

impl<T: FsProbe> FsProbe for Arc<T> {
    fn probe(&self, path: &str) -> PathState {
        (**self).probe(path)
    }
}

/// The real filesystem. Uses `symlink_metadata`, so a dangling symlink (which
/// the OS can still open or reveal) counts as existing.
pub struct StdProbe;

impl FsProbe for StdProbe {
    fn probe(&self, path: &str) -> PathState {
        match std::fs::symlink_metadata(path) {
            Ok(_) => PathState::Exists,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                PathState::Missing
            }
            Err(_) => PathState::Unreachable,
        }
    }
}

/// Tuning of an [`ExistenceChecker`].
#[derive(Clone, Debug)]
pub struct CheckerConfig {
    /// How long one probe may run before its path counts as unreachable.
    pub timeout: Duration,
    /// How long a key stays marked after its hung probe returns with a failure.
    pub ttl: Duration,
    /// Probes that may run at once, not counting hung ones.
    pub workers: usize,
    /// Hung probes after which probes on unknown keys are no longer started
    /// (a safety valve; hung threads are cheap).
    pub max_hung: usize,
    /// Concurrent probes of one known key.
    pub key_cap: usize,
    /// The time the timeout and the ttl are counted in.
    pub clock: Arc<dyn Clock>,
}

impl Default for CheckerConfig {
    fn default() -> Self {
        CheckerConfig {
            timeout: Duration::from_millis(500),
            ttl: Duration::from_secs(10),
            workers: 8,
            max_hung: 64,
            key_cap: 4,
            clock: Arc::new(SystemClock),
        }
    }
}

/// Decides which paths share fate: all paths with the same key are expected to
/// become unreachable together.
pub trait KeyResolver: Send + Sync + 'static {
    /// Called once at the start of every batch (re-read the mount table).
    fn begin_batch(&self) {}
    /// The key of `path`.
    fn key_of(&self, path: &str) -> String;
}

/// Keys by the textual rule [`prefix_of`]. The fallback where there is no
/// mount table.
pub struct TextualKeys;

impl KeyResolver for TextualKeys {
    fn key_of(&self, path: &str) -> String {
        prefix_of(path)
    }
}

/// Keys by the longest mount point that contains the path, so a path under
/// an sshfs mount in the home directory does not share fate with the rest of
/// the home directory. Paths on the root mount, or under no known mount, fall
/// back to [`prefix_of`].
#[derive(Clone, Debug, Default)]
pub struct MountTable {
    /// Mount points without a trailing slash, longest first, `/` excluded.
    mounts: Vec<String>,
}

impl MountTable {
    /// A table over these mount points.
    pub fn new(mounts: impl IntoIterator<Item = String>) -> Self {
        let mut mounts: Vec<String> = mounts
            .into_iter()
            .map(|m| m.trim_end_matches('/').to_string())
            .filter(|m| !m.is_empty())
            .collect();
        mounts.sort_by_key(|m| std::cmp::Reverse(m.len()));
        mounts.dedup();
        MountTable { mounts }
    }

    /// The table of a Linux `/proc/self/mountinfo` file.
    pub fn from_mountinfo(text: &str) -> Self {
        MountTable::new(text.lines().filter_map(|line| {
            let field = line.split(' ').nth(4)?;
            Some(unescape_octal(field))
        }))
    }
}

impl KeyResolver for MountTable {
    fn key_of(&self, path: &str) -> String {
        let mut path = path.to_string();
        while path.contains("//") {
            path = path.replace("//", "/");
        }
        for mount in &self.mounts {
            if path == *mount
                || path
                    .strip_prefix(mount.as_str())
                    .is_some_and(|r| r.starts_with('/'))
            {
                return mount.clone();
            }
        }
        prefix_of(&path)
    }
}

/// The mounts of this machine: [`MountTable`] re-read from
/// `/proc/self/mountinfo` for every batch on Linux, empty (so textual keys)
/// elsewhere.
#[derive(Default)]
pub struct SystemMounts {
    table: Mutex<MountTable>,
}

impl KeyResolver for SystemMounts {
    fn begin_batch(&self) {
        #[cfg(target_os = "linux")]
        if let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") {
            *self.table.lock().unwrap_or_else(|e| e.into_inner()) =
                MountTable::from_mountinfo(&text);
        }
    }

    fn key_of(&self, path: &str) -> String {
        lock(&self.table).key_of(path)
    }
}

/// Locks a mutex, ignoring poisoning (the guarded data is always consistent).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Decodes the `\040`-style octal escapes of mountinfo fields.
pub(crate) fn unescape_octal(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 4 <= bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let n = (bytes[i + 1] - b'0') as u32 * 64
                + (bytes[i + 2] - b'0') as u32 * 8
                + (bytes[i + 3] - b'0') as u32;
            out.push(n as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The textual key of a path where no mount table is known (non-Linux, or a
/// path on the root mount). Purely textual and the same on every OS.
///
/// * `\\server\share\...` and `\\?\UNC\server\share\...`: `\\server\share`.
///   Only a leading backslash pair makes a UNC path: on Unix `//home/x` is
///   an ordinary path.
/// * `X:\...` and `\\?\X:\...`: `X:`.
/// * `/run/media/<user>/<label>/...`: those four components;
///   `/media/<user>/<label>/...`: those three (removable media).
/// * any other Unix path: its first two components (`/mnt/nas`,
///   `/Volumes/Disk`, `/home/me`), the first one for `/dir/file`, or `/`.
pub fn prefix_of(path: &str) -> String {
    let is_sep = |c: char| c == '/' || c == '\\';
    if let Some(rest) = path.strip_prefix(r"\\") {
        let rest = rest.strip_prefix(r"?\").unwrap_or(rest);
        let mut parts = rest.split(is_sep).filter(|p| !p.is_empty());
        let first = parts.next();
        if let Some(first) = first {
            if first.eq_ignore_ascii_case("UNC") && path.starts_with(r"\\?\") {
                let server = parts.next().unwrap_or("");
                let share = parts.next();
                return match share {
                    Some(share) => format!(r"\\{server}\{share}"),
                    None => format!(r"\\{server}"),
                };
            }
            if first.len() == 2 && first.as_bytes()[0].is_ascii_alphabetic() && first.ends_with(':')
            {
                return format!("{}:", first[..1].to_ascii_uppercase());
            }
            return match parts.next() {
                Some(share) => format!(r"\\{first}\{share}"),
                None => format!(r"\\{first}"),
            };
        }
        return r"\\".to_string();
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return format!("{}:", (bytes[0] as char).to_ascii_uppercase());
    }
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let wanted = match parts.as_slice() {
        ["run", "media", ..] => 4,
        ["media", ..] => 3,
        _ => 2,
    };
    // The last component is the file itself, never part of the prefix.
    let take = wanted.min(parts.len().saturating_sub(1));
    if take == 0 {
        "/".to_string()
    } else {
        format!("/{}", parts[..take].join("/"))
    }
}

/// Above this many remembered keys, forgotten ones are dropped.
const MAX_KEYS: usize = 1024;

struct ProbeInfo {
    key: String,
    /// The caller gave up on this probe; it is hung until it returns.
    abandoned: bool,
}

#[derive(Default)]
struct KeyState {
    /// Abandoned probes of this key that have not returned.
    hung: usize,
    /// Until when the key stays marked after a late failure.
    until: Option<Instant>,
    /// Whether a probe of this key has returned (in time, or late with an
    /// answer) since it last hung.
    last_ok: Option<Instant>,
}

impl KeyState {
    fn blocked(&self, now: Instant) -> bool {
        self.hung >= 1 || self.until.is_some_and(|u| u > now)
    }

    fn known(&self) -> bool {
        self.last_ok.is_some()
    }

    fn forgettable(&self, now: Instant) -> bool {
        self.hung == 0 && !self.blocked(now) && !self.known()
    }
}

#[derive(Default)]
struct State {
    /// Probe threads alive, hung or not.
    running: usize,
    /// Of those, abandoned.
    hung: usize,
    next_id: u64,
    probes: HashMap<u64, ProbeInfo>,
    keys: HashMap<String, KeyState>,
}

struct Shared {
    ttl: Duration,
    clock: Arc<dyn Clock>,
    probe: Box<dyn FsProbe>,
    state: Mutex<State>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }
}

/// Ends a probe exactly once, even if the probe panics or the thread could
/// not be started (the drop answers `Unreachable`).
struct Finisher {
    shared: Arc<Shared>,
    id: u64,
    index: usize,
    reply: Sender<(usize, PathState)>,
    done: bool,
}

impl Finisher {
    fn finish(mut self, state: PathState) {
        self.done = true;
        self.complete(state, true);
    }

    fn complete(&self, state: PathState, returned: bool) {
        let mut st = self.shared.state();
        st.running -= 1;
        let Some(info) = st.probes.remove(&self.id) else {
            return;
        };
        let now = self.shared.clock.now();
        if !info.abandoned {
            if returned {
                st.keys.entry(info.key).or_default().last_ok = Some(now);
            }
            // Sent while the state is locked: a caller that finds the probe
            // gone knows the answer is already in its channel.
            let _ = self.reply.send((self.index, state));
            return;
        }
        st.hung -= 1;
        if let Some(key) = st.keys.get_mut(&info.key) {
            key.hung -= 1;
            if returned && state != PathState::Unreachable {
                // A late success: the share is back.
                key.until = None;
                key.last_ok = Some(now);
            } else {
                // A late failure: give the share its TTL from now.
                key.until = Some(now + self.shared.ttl);
            }
        }
    }
}

impl Drop for Finisher {
    fn drop(&mut self) {
        if !self.done {
            self.complete(PathState::Unreachable, false);
        }
    }
}

/// Answers "do these paths exist" without ever blocking longer than the
/// timeout per path (see the module docs).
pub struct ExistenceChecker {
    shared: Arc<Shared>,
    resolver: Box<dyn KeyResolver>,
    config: CheckerConfig,
}

struct InFlight {
    index: usize,
    id: u64,
    key: String,
    deadline: Instant,
}

/// One `exists` call in progress.
struct Batch {
    reply: Sender<(usize, PathState)>,
    replies: Receiver<(usize, PathState)>,
    results: Vec<Option<PathState>>,
    in_flight: Vec<InFlight>,
}

enum Admission {
    /// Answer `Unreachable` without a probe.
    Blocked,
    /// The key is at its concurrency cap: try other keys meanwhile.
    KeyFull,
    /// No room right now: wait for something in flight to end.
    Wait,
    /// Start the reserved probe.
    Start(u64),
}

impl ExistenceChecker {
    /// A checker over `probe`, with textual keys.
    pub fn new(probe: impl FsProbe, config: CheckerConfig) -> Self {
        Self::with_resolver(probe, TextualKeys, config)
    }

    /// A checker over `probe` that groups paths with `resolver`.
    pub fn with_resolver(
        probe: impl FsProbe,
        resolver: impl KeyResolver,
        mut config: CheckerConfig,
    ) -> Self {
        config.workers = config.workers.max(1);
        config.key_cap = config.key_cap.max(1);
        ExistenceChecker {
            shared: Arc::new(Shared {
                ttl: config.ttl,
                clock: config.clock.clone(),
                probe: Box::new(probe),
                state: Mutex::new(State::default()),
            }),
            resolver: Box::new(resolver),
            config,
        }
    }

    /// The checker for this machine: real filesystem, real mount table.
    pub fn native() -> Self {
        Self::with_resolver(StdProbe, SystemMounts::default(), CheckerConfig::default())
    }

    /// How many probes have been started and have not returned, hung ones
    /// included; read through the returned function, which does not keep the
    /// checker alive. For tests that move a clock only while all of them hang.
    #[doc(hidden)]
    pub fn running_probes(&self) -> impl Fn() -> usize + Send + Sync + 'static {
        let shared = Arc::downgrade(&self.shared);
        move || shared.upgrade().map_or(0, |s| s.state().running)
    }

    /// The state of every path, in the order given. Blocks for about one
    /// timeout per dead key, and for the real probe time of the rest.
    pub fn exists(&self, paths: &[String]) -> Vec<(String, PathState)> {
        self.resolver.begin_batch();
        let (reply, replies) = mpsc::channel();
        let mut batch = Batch {
            reply,
            replies,
            results: vec![None; paths.len()],
            in_flight: Vec::new(),
        };
        // Paths wait per key, so a key at its cap does not hold up the rest.
        let mut order: VecDeque<String> = VecDeque::new();
        let mut waiting: HashMap<String, VecDeque<usize>> = HashMap::new();
        for (index, path) in paths.iter().enumerate() {
            let key = self.resolver.key_of(path);
            waiting
                .entry(key.clone())
                .or_insert_with(|| {
                    order.push_back(key);
                    VecDeque::new()
                })
                .push_back(index);
        }
        // Keys take turns: a key that starts a probe goes to the back.
        let mut idle = 0;
        while let Some(key) = order.pop_front() {
            let queue = waiting.get_mut(&key).expect("a key in order has paths");
            match self.admit(&batch, &key) {
                Admission::Blocked => {
                    for index in queue.drain(..) {
                        batch.results[index] = Some(PathState::Unreachable);
                    }
                    idle = 0;
                }
                Admission::Start(id) => {
                    let index = queue.pop_front().expect("a key in order has paths");
                    self.start(&mut batch, index, &paths[index], key.clone(), id);
                    if !queue.is_empty() {
                        order.push_back(key);
                    }
                    idle = 0;
                    self.settle(&mut batch, Duration::ZERO);
                }
                Admission::KeyFull => {
                    order.push_back(key);
                    idle += 1;
                    if idle >= order.len() {
                        // Every key is at its cap: wait for a probe to end.
                        self.settle(&mut batch, self.config.timeout);
                        idle = 0;
                    }
                }
                Admission::Wait => {
                    order.push_front(key);
                    self.settle(&mut batch, self.config.timeout);
                    idle = 0;
                }
            }
        }
        while !batch.in_flight.is_empty() {
            self.settle(&mut batch, self.config.timeout);
        }
        paths
            .iter()
            .cloned()
            .zip(
                batch
                    .results
                    .into_iter()
                    .map(|r| r.unwrap_or(PathState::Unreachable)),
            )
            .collect()
    }

    /// Decides what to do with the next path of `key`, reserving a probe slot
    /// when it may start.
    fn admit(&self, batch: &Batch, key: &str) -> Admission {
        let now = self.config.clock.now();
        let mut st = self.shared.state();
        if st.keys.len() > MAX_KEYS {
            st.keys.retain(|_, k| !k.forgettable(now));
        }
        let (known, blocked) = st
            .keys
            .get(key)
            .map_or((false, false), |k| (k.known(), k.blocked(now)));
        if blocked {
            return Admission::Blocked;
        }
        let ours = batch.in_flight.iter().filter(|f| f.key == key).count();
        let cap = if known { self.config.key_cap } else { 1 };
        if ours >= cap {
            return Admission::KeyFull;
        }
        if !known && st.hung >= self.config.max_hung {
            // The safety valve: too many hung probes to gamble another
            // thread on a key nothing is known about.
            return Admission::Blocked;
        }
        let room = st.running - st.hung < self.config.workers;
        if !room {
            // Only hung probes fill the pool when nothing of ours is running.
            return if batch.in_flight.is_empty() {
                Admission::Blocked
            } else {
                Admission::Wait
            };
        }
        let id = st.next_id;
        st.next_id += 1;
        st.running += 1;
        st.probes.insert(
            id,
            ProbeInfo {
                key: key.to_string(),
                abandoned: false,
            },
        );
        Admission::Start(id)
    }

    fn start(&self, batch: &mut Batch, index: usize, path: &str, key: String, id: u64) {
        let finisher = Finisher {
            shared: self.shared.clone(),
            id,
            index,
            reply: batch.reply.clone(),
            done: false,
        };
        let shared = self.shared.clone();
        let path = path.to_string();
        batch.in_flight.push(InFlight {
            index,
            id,
            key,
            deadline: self.config.clock.now() + self.config.timeout,
        });
        // If the thread cannot start, the dropped finisher answers Unreachable.
        let _ = std::thread::Builder::new()
            .name("exists-probe".into())
            .spawn(move || {
                let state = shared.probe.probe(&path);
                finisher.finish(state);
            });
    }

    /// Takes every answer that is ready, waiting up to `wait` (but not past
    /// the earliest deadline) for the first, then abandons probes past their
    /// deadline and marks their keys.
    fn settle(&self, batch: &mut Batch, wait: Duration) {
        let mut wait = wait;
        if let Some(next) = batch.in_flight.iter().map(|f| f.deadline).min() {
            wait = wait.min(next.saturating_duration_since(self.config.clock.now()));
        }
        let wait = if wait.is_zero() {
            wait
        } else {
            self.config.clock.real_wait(wait)
        };
        let mut next = if wait.is_zero() {
            batch.replies.try_recv().ok()
        } else {
            batch.replies.recv_timeout(wait).ok()
        };
        while let Some((index, state)) = next {
            batch.take_reply(index, state);
            next = batch.replies.try_recv().ok();
        }
        let now = self.config.clock.now();
        let expired: Vec<u64> = batch
            .in_flight
            .iter()
            .filter(|f| f.deadline <= now)
            .map(|f| f.id)
            .collect();
        if expired.is_empty() {
            return;
        }
        let mut abandoned = Vec::new();
        {
            let mut st = self.shared.state();
            let mut marked: Vec<String> = Vec::new();
            for id in &expired {
                if self.abandon(&mut st, *id, now) {
                    abandoned.push(*id);
                    if let Some(f) = batch.in_flight.iter().find(|f| f.id == *id) {
                        marked.push(f.key.clone());
                    }
                }
            }
            // One verdict per key within a batch: its other probes in flight
            // are given up with the one that timed out (their threads stay
            // hung until the OS returns them).
            let siblings: Vec<u64> = batch
                .in_flight
                .iter()
                .filter(|f| marked.contains(&f.key) && !abandoned.contains(&f.id))
                .map(|f| f.id)
                .collect();
            for id in siblings {
                if self.abandon(&mut st, id, now) {
                    abandoned.push(id);
                }
            }
        }
        // Whatever finished meanwhile is in the channel already.
        while let Ok((index, state)) = batch.replies.try_recv() {
            batch.take_reply(index, state);
        }
        for id in abandoned {
            if let Some(pos) = batch.in_flight.iter().position(|f| f.id == id) {
                let f = batch.in_flight.remove(pos);
                batch.results[f.index] = Some(PathState::Unreachable);
            }
        }
    }

    /// Gives up on a probe that is still running; false if it has finished.
    fn abandon(&self, st: &mut State, id: u64, now: Instant) -> bool {
        let Some(info) = st.probes.get_mut(&id) else {
            return false;
        };
        info.abandoned = true;
        let key = info.key.clone();
        st.hung += 1;
        let k = st.keys.entry(key).or_default();
        k.hung += 1;
        k.until = Some(now + self.config.ttl);
        k.last_ok = None;
        true
    }
}

impl Batch {
    fn take_reply(&mut self, index: usize, state: PathState) {
        if let Some(pos) = self.in_flight.iter().position(|f| f.index == index) {
            self.in_flight.remove(pos);
            self.results[index] = Some(state);
        }
    }
}

/// A `CheckPathsExist` on its way to the checking thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRequest {
    /// The batch to echo in the answer.
    pub batch: u64,
    /// The paths to check.
    pub paths: Vec<String>,
}

/// The `PathsChecked` events answering `batches`, one per batch and in the
/// same order. Paths asked in several batches are probed once.
pub fn answer_batches(
    checker: &ExistenceChecker,
    batches: &[CheckRequest],
) -> Vec<SearchWindowEvent> {
    let mut seen = HashSet::new();
    let unique: Vec<String> = batches
        .iter()
        .flat_map(|request| &request.paths)
        .filter(|p| seen.insert(p.as_str()))
        .cloned()
        .collect();
    let states: HashMap<String, PathState> = checker.exists(&unique).into_iter().collect();
    batches
        .iter()
        .map(|request| SearchWindowEvent::PathsChecked {
            batch: request.batch,
            results: request
                .paths
                .iter()
                .map(|p| (p.clone(), states[p]))
                .collect(),
        })
        .collect()
}

/// The answer for a batch that could not be checked at all.
pub fn unreachable_answer(batch: u64, paths: Vec<String>) -> SearchWindowEvent {
    SearchWindowEvent::PathsChecked {
        batch,
        results: paths
            .into_iter()
            .map(|p| (p, PathState::Unreachable))
            .collect(),
    }
}

/// Gets an event to the model (on the UI thread).
type Deliver = Arc<dyn Fn(SearchWindowEvent) + Send + Sync>;

/// The host side of `CheckPathsExist`: batches go to a checking thread, which
/// takes every batch queued so far, checks them together (a hung mount delays
/// only these answers, by about a timeout) and delivers one `PathsChecked`
/// per batch. Stale answers are not filtered: the model ignores those it no
/// longer waits for.
pub struct Checks {
    sender: Sender<CheckRequest>,
    deliver: Deliver,
}

impl Checks {
    /// Starts the checking thread over `checker`.
    pub fn spawn(
        checker: ExistenceChecker,
        deliver: impl Fn(SearchWindowEvent) + Send + Sync + 'static,
    ) -> Checks {
        let deliver: Deliver = Arc::new(deliver);
        let (sender, receiver) = mpsc::channel::<CheckRequest>();
        let out = deliver.clone();
        let _ = std::thread::Builder::new()
            .name("exists-checks".into())
            .spawn(move || {
                while let Ok(first) = receiver.recv() {
                    let mut batches = vec![first];
                    while let Ok(more) = receiver.try_recv() {
                        batches.push(more);
                    }
                    for event in answer_batches(&checker, &batches) {
                        out(event);
                    }
                }
            });
        Checks { sender, deliver }
    }

    /// Checks `paths`, in the background. If the checking thread is gone,
    /// answers every path `Unreachable` at once rather than leaving the Hits
    /// "being checked" for good.
    pub fn check(&self, batch: u64, paths: Vec<String>) {
        if let Err(mpsc::SendError(request)) = self.sender.send(CheckRequest { batch, paths }) {
            (self.deliver)(unreachable_answer(request.batch, request.paths));
        }
    }

    /// Checks over an existing channel (for tests: a dead receiver stands for
    /// a dead checking thread).
    #[doc(hidden)]
    pub fn over(
        sender: Sender<CheckRequest>,
        deliver: impl Fn(SearchWindowEvent) + Send + Sync + 'static,
    ) -> Checks {
        Checks {
            sender,
            deliver: Arc::new(deliver),
        }
    }
}
