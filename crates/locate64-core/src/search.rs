use crate::hit::{Hit, HitExtras, RankClass};
use crate::index::{EntryKind, Index, path_order};
use crate::query::{
    Expr, Modifier, ModifierValue, Query, RegexPattern, ResolvedRange, Term, TermKind,
};
use crate::text::{FoldedText, case_fold, case_fold_into, nfc};
use crate::transform::Transform;
use crate::zone::QueryZone;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};

/// What a search needs from outside the Index. Keeping it explicit lets tests
/// (and callers that cache results) fix the clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchContext {
    /// The current time in seconds since the Unix epoch, the reference point
    /// of relative `modified:` / `created:` values.
    pub now: i64,
    /// The Query time zone: calendar dates in `modified:` / `created:` count
    /// days in it (ADR 0013).
    pub zone: QueryZone,
}

impl SearchContext {
    /// A context at `now` that counts calendar dates in UTC.
    pub const fn utc(now: i64) -> SearchContext {
        SearchContext {
            now,
            zone: QueryZone::UTC,
        }
    }

    /// A context using the system clock (the time is read here, once) and
    /// the system's time zone, or UTC when that cannot be found.
    /// Not available without `native`: `SystemTime::now` panics on wasm32.
    #[cfg(feature = "native")]
    pub fn system_clock() -> SearchContext {
        SearchContext::system_clock_in(QueryZone::system())
    }

    /// A context using the system clock and the given Query time zone, for a
    /// Server evaluating in the zone its client named.
    #[cfg(feature = "native")]
    pub fn system_clock_in(zone: QueryZone) -> SearchContext {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        SearchContext { now, zone }
    }
}

/// The column a search can be sorted by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    /// Case-folded name, then the name as stored.
    Name,
    /// Case-folded Published path, then the path as stored.
    Path,
    /// File size; Folder size for directories; 0 for symlinks.
    Size,
    Modified,
    /// Birth time. Entries without one sort before all others ascending (and
    /// so after them descending).
    Created,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ascending,
    Descending,
}

impl Direction {
    /// The `direction` value of the Server API: `asc` or `desc`.
    pub fn wire_name(self) -> &'static str {
        match self {
            Direction::Ascending => "asc",
            Direction::Descending => "desc",
        }
    }

    /// The Direction a `wire_name` names.
    pub fn from_wire_name(name: &str) -> Option<Direction> {
        match name {
            "asc" => Some(Direction::Ascending),
            "desc" => Some(Direction::Descending),
            _ => None,
        }
    }
}

impl SortKey {
    /// The `sort` value of the Server API for this column.
    pub fn wire_name(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Path => "path",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
            SortKey::Created => "created",
        }
    }

    /// The SortKey a `wire_name` names.
    pub fn from_wire_name(name: &str) -> Option<SortKey> {
        match name {
            "name" => Some(SortKey::Name),
            "path" => Some(SortKey::Path),
            "size" => Some(SortKey::Size),
            "modified" => Some(SortKey::Modified),
            "created" => Some(SortKey::Created),
            _ => None,
        }
    }
}

/// The order of the Hits a search returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    /// Exact < prefix < substring name matches, then Published path.
    #[default]
    Ranked,
    /// A stable sort by one column. Entries with equal keys are ordered by
    /// Index position (path order) ascending, in either direction.
    By(SortKey, Direction),
}

/// How a search returns its Hits: the request, as opposed to
/// [`SearchContext`], which is what the search needs from the environment.
/// New options are added as builder methods with a default that keeps today's
/// behaviour, so existing callers keep working.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    order: Order,
    limit: Option<usize>,
}

impl SearchOptions {
    /// Ranked order, no limit.
    pub fn new() -> SearchOptions {
        SearchOptions::default()
    }

    pub fn order(mut self, order: Order) -> SearchOptions {
        self.order = order;
        self
    }

    pub(crate) fn requested_order(&self) -> Order {
        self.order
    }

    pub(crate) fn requested_limit(&self) -> Option<usize> {
        self.limit
    }

    /// Shorthand for `order(Order::By(key, direction))`.
    pub fn sort_by(self, key: SortKey, direction: Direction) -> SearchOptions {
        self.order(Order::By(key, direction))
    }

    /// Returns only the first `n` Hits in the requested order.
    pub fn limit(mut self, n: usize) -> SearchOptions {
        self.limit = Some(n);
        self
    }
}

/// What a matching Entry is ordered by, computed while matching so that no
/// text is built before the limit is applied. Every key compared in one
/// search is the same variant; text keys are compared lazily from the Index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Rank(RankClass),
    Number(u64),
    Time(Option<i64>),
    /// `SortKey::Name` and `SortKey::Path`: compared through the Index.
    Text,
}

/// Entries scanned per unit of work. Large enough to amortise scheduling,
/// small enough to balance across cores.
const SCAN_CHUNK: usize = 1 << 15;

/// How a scan is run: the iteration strategy, the Entries per chunk and the
/// token that stops it (checked before each chunk).
#[derive(Clone, Copy)]
struct ScanParams<'a> {
    mode: ScanMode,
    chunk: usize,
    cancel: Option<&'a AtomicBool>,
}

/// Hits built between two looks at the cancellation token.
const HIT_BUILD_RUN: usize = 4096;

/// How the per-Entry match loop iterates. Only the iteration differs; the
/// matching predicate is the same code on both paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "native", allow(dead_code))]
enum ScanMode {
    #[cfg_attr(not(feature = "native"), default)]
    Sequential,
    /// Chunks on the rayon pool (`native` only).
    #[cfg(feature = "native")]
    #[default]
    Parallel,
}

/// Runs `f` on each chunk of `0..len`, in chunk order. Parallel under
/// `native`; the results are the same either way.
fn map_chunks<T: Send>(
    len: usize,
    mode: ScanMode,
    chunk: usize,
    f: impl Fn(Range<usize>) -> T + Sync + Send,
) -> Vec<T> {
    map_ranges(chunk_ranges(len, chunk).collect(), mode, f)
}

/// Runs `f` on each of `ranges`, in order of the ranges.
fn map_ranges<T: Send>(
    ranges: Vec<Range<usize>>,
    mode: ScanMode,
    f: impl Fn(Range<usize>) -> T + Sync + Send,
) -> Vec<T> {
    match mode {
        ScanMode::Sequential => ranges.into_iter().map(f).collect(),
        #[cfg(feature = "native")]
        ScanMode::Parallel => {
            use rayon::prelude::*;
            ranges.into_par_iter().map(f).collect()
        }
    }
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(AtomicOrdering::Relaxed))
}

/// Keeps the best `n` of `matched` (in no particular order).
fn keep_best(
    matched: &mut Vec<Matched>,
    n: usize,
    compare: impl FnMut(&Matched, &Matched) -> Ordering,
) {
    if n < matched.len() {
        if n > 0 {
            matched.select_nth_unstable_by(n, compare);
        }
        matched.truncate(n);
    }
}

fn chunk_ranges(len: usize, chunk: usize) -> impl Iterator<Item = Range<usize>> {
    let chunk = chunk.max(1);
    (0..len.div_ceil(chunk)).map(move |c| c * chunk..((c + 1) * chunk).min(len))
}

/// The best `limit` of the matching Entries pushed (all of them without a
/// limit), without keeping every one: the buffer is cut back to `limit`
/// (`keep_best`) whenever it holds twice that, or 16 for a limit under 8, and
/// an Entry no better than the worst one kept at the last cut is dropped on
/// arrival. The order is total (key, then Index position), so what is kept is
/// the same as sorting everything and cutting.
struct BestN<F: FnMut(&Matched, &Matched) -> Ordering> {
    limit: Option<usize>,
    items: Vec<Matched>,
    compare: F,
    /// The worst of the best `limit` at the last cut: everything pushed
    /// later must beat it.
    worst: Option<Matched>,
}

impl<F: FnMut(&Matched, &Matched) -> Ordering> BestN<F> {
    fn new(limit: Option<usize>, compare: F) -> Self {
        BestN {
            limit,
            items: Vec::new(),
            compare,
            worst: None,
        }
    }

    fn push(&mut self, m: Matched) {
        let Some(n) = self.limit else {
            self.items.push(m);
            return;
        };
        if n == 0 {
            return;
        }
        if let Some(worst) = &self.worst
            && (self.compare)(&m, worst) != Ordering::Less
        {
            return;
        }
        self.items.push(m);
        // Saturating: a limit near `usize::MAX` never cuts, and finishes in
        // `finish` with nothing to drop.
        if self.items.len() >= n.max(8).saturating_mul(2) {
            keep_best(&mut self.items, n, &mut self.compare);
            let compare = &mut self.compare;
            self.worst = self.items.iter().copied().max_by(|a, b| compare(a, b));
        }
    }

    fn finish(mut self) -> Vec<Matched> {
        if let Some(n) = self.limit {
            keep_best(&mut self.items, n, &mut self.compare);
        }
        self.items
    }
}

/// A matching Entry: its position in the Index (which is path order, and so
/// the final tie-breaker) and its key.
#[derive(Clone, Copy)]
struct Matched {
    i: usize,
    key: Key,
}

impl Index {
    /// Evaluates a Query against the system clock, returning every Hit in
    /// Ranked order.
    #[cfg(feature = "native")]
    pub fn search(&self, query: &Query) -> Vec<Hit> {
        self.search_with(query, &SearchContext::system_clock())
    }

    /// Evaluates a Query, returning every Hit in Ranked order.
    pub fn search_with(&self, query: &Query, ctx: &SearchContext) -> Vec<Hit> {
        self.search_with_options(query, ctx, &SearchOptions::default())
    }

    /// Evaluates a Query, returning Hits in the requested order, at most the
    /// requested limit.
    pub fn search_with_options(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
    ) -> Vec<Hit> {
        self.search_scanned(query, ctx, options, ScanMode::default(), SCAN_CHUNK)
    }

    /// `search_with_options` with the iteration strategy and chunk size
    /// chosen by the caller. The strategy never changes the result.
    fn search_scanned(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
        mode: ScanMode,
        chunk: usize,
    ) -> Vec<Hit> {
        self.search_scanned_cancellable(query, ctx, options, mode, chunk, None)
            .expect("a search without a token is never cancelled")
    }

    /// Like `search_with_options`, giving up with `None` once `cancel` is
    /// set. The token is checked before each scan chunk, so a cancelled search
    /// stops after the chunks already running.
    pub(crate) fn search_cancellable(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
        cancel: &AtomicBool,
    ) -> Option<Vec<Hit>> {
        self.search_scanned_cancellable(
            query,
            ctx,
            options,
            ScanMode::default(),
            SCAN_CHUNK,
            Some(cancel),
        )
    }

    fn search_scanned_cancellable(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
        mode: ScanMode,
        chunk: usize,
        cancel: Option<&AtomicBool>,
    ) -> Option<Vec<Hit>> {
        let plan_data = PlanData::new(self, query, ctx);
        let plan = plan_data.plan();
        let params = ScanParams {
            mode,
            chunk,
            cancel,
        };
        let mut matched = self.scan_matches(query, options, plan, params);
        if is_cancelled(cancel) {
            return None;
        }
        let compare = |a: &Matched, b: &Matched| self.compare(options.order, a, b);
        if let Some(n) = options.limit {
            keep_best(&mut matched, n, compare);
        }
        if is_cancelled(cancel) {
            return None;
        }
        matched.sort_by(compare);
        // building up to a million Hits takes a while: look at the token
        // between runs of them
        let mut hits = Vec::with_capacity(matched.len());
        for run in matched.chunks(HIT_BUILD_RUN) {
            if is_cancelled(cancel) {
                return None;
            }
            hits.extend(run.iter().map(|m| {
                let rank = match m.key {
                    Key::Rank(rank) => rank,
                    _ => query.match_rank(self, m.i, plan).unwrap_or_default(),
                };
                self.hit_at(query, plan, m.i, rank)
            }));
        }
        Some(hits)
    }

    /// The Hit for Entry `i`, which matches with `rank`.
    fn hit_at(&self, query: &Query, plan: Plan<'_>, i: usize, rank: RankClass) -> Hit {
        let path = self.published_path(i);
        let (name_ranges, path_ranges) = query.match_ranges(self, i, &path, plan);
        // A Hit matched only through its Folded name when the Query
        // matches with Folded names but not without them.
        let folded_only = !plan.folds.is_empty()
            && !query.matches(
                self,
                i,
                Plan {
                    folds: &TermFolds::default(),
                    ..plan
                },
            );
        let extras = HitExtras {
            folded_name: folded_only
                .then(|| self.folded_name(i).map(str::to_string))
                .flatten(),
            database: self.database().map(str::to_string),
            rank_class: rank,
            name_ranges,
            path_ranges,
            web_link: None,
            web_folder_link: None,
        };
        Hit::new(self.entry_with_path(i, path), self.folder_totals(i), extras)
    }

    /// Evaluates the Query, handing the Hits to `sink` in batches as they are
    /// found, in no particular order. Returns `false` when it stopped early:
    /// `cancel` was set (checked before every scan chunk) or `sink` returned
    /// `false`. No more than `room + 1` Hits (plus a few from chunks running
    /// at once) are built per window of chunks, so that a small `room` does
    /// not build a whole window of Hits only to throw them away; the extra Hit
    /// tells the caller that the cap cut something off.
    pub(crate) fn search_streaming(
        &self,
        query: &Query,
        ctx: &SearchContext,
        room: usize,
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(Vec<Hit>) -> bool,
    ) -> bool {
        let plan_data = PlanData::new(self, query, ctx);
        let plan = plan_data.plan();
        // A window of chunks runs at once; its Hits are handed over when all
        // of it is done.
        #[cfg(feature = "native")]
        let window = rayon::current_num_threads().max(1);
        #[cfg(not(feature = "native"))]
        let window = 1;
        let ranges: Vec<Range<usize>> = chunk_ranges(self.len(), SCAN_CHUNK).collect();
        let mut delivered = 0usize;
        for group in ranges.chunks(window) {
            if cancel.load(AtomicOrdering::Relaxed) {
                return false;
            }
            // Hits built in this window, across its chunks
            let built = AtomicUsize::new(0);
            let window_room = room.saturating_sub(delivered);
            let batches = map_ranges(group.to_vec(), ScanMode::default(), |range| {
                if cancel.load(AtomicOrdering::Relaxed) {
                    return Vec::new();
                }
                let query = query.clone();
                plan.prefilter
                    .survivors(self, range)
                    .filter_map(|i| {
                        let rank = query.match_rank(self, i, plan)?;
                        Some((i, rank))
                    })
                    .take_while(|_| built.fetch_add(1, AtomicOrdering::Relaxed) <= window_room)
                    .map(|(i, rank)| self.hit_at(&query, plan, i, rank))
                    .collect::<Vec<Hit>>()
            });
            // a cancelled window may be incomplete
            if cancel.load(AtomicOrdering::Relaxed) {
                return false;
            }
            for batch in batches {
                delivered += batch.len();
                if !batch.is_empty() && !sink(batch) {
                    return false;
                }
            }
        }
        true
    }

    /// The number of Hits, without building any.
    pub fn count_with(&self, query: &Query, ctx: &SearchContext) -> usize {
        self.count_scanned(query, ctx, ScanMode::default(), SCAN_CHUNK)
    }

    fn count_scanned(
        &self,
        query: &Query,
        ctx: &SearchContext,
        mode: ScanMode,
        chunk: usize,
    ) -> usize {
        let plan_data = PlanData::new(self, query, ctx);
        let plan = plan_data.plan();
        map_chunks(self.len(), mode, chunk, |range| {
            // A clone per chunk gives each thread its own regex cache pool.
            let query = query.clone();
            plan.prefilter
                .survivors(self, range)
                .filter(|&i| query.matches(self, i, plan))
                .count()
        })
        .into_iter()
        .sum()
    }

    /// The matching Entries, in no particular order. With a limit, each chunk
    /// keeps only its best `limit`, which still contains the overall best
    /// `limit` because the order is total (key, then Index position).
    fn scan_matches(
        &self,
        query: &Query,
        options: &SearchOptions,
        plan: Plan<'_>,
        ScanParams {
            mode,
            chunk,
            cancel,
        }: ScanParams<'_>,
    ) -> Vec<Matched> {
        map_chunks(self.len(), mode, chunk, |range| {
            if is_cancelled(cancel) {
                return Vec::new();
            }
            let query = query.clone();
            let mut best = BestN::new(options.limit, |a: &Matched, b: &Matched| {
                self.compare(options.order, a, b)
            });
            for i in plan.prefilter.survivors(self, range) {
                let key = match options.order {
                    Order::Ranked => match query.match_rank(self, i, plan) {
                        Some(rank) => Key::Rank(rank),
                        None => continue,
                    },
                    Order::By(sort, _) => {
                        if !query.matches(self, i, plan) {
                            continue;
                        }
                        self.sort_key(sort, i)
                    }
                };
                best.push(Matched { i, key });
            }
            best.finish()
        })
        .into_iter()
        .flatten()
        .collect()
    }

    fn sort_key(&self, key: SortKey, i: usize) -> Key {
        match key {
            SortKey::Name | SortKey::Path => Key::Text,
            SortKey::Size => Key::Number(effective_size(
                self.kind(i),
                self.size(i),
                self.folder_totals(i).map(|t| t.size),
            )),
            SortKey::Modified => Key::Time(Some(self.mtime(i))),
            SortKey::Created => Key::Time(self.btime(i)),
        }
    }

    /// A total order: the requested key, then Index position (path order).
    fn compare(&self, order: Order, a: &Matched, b: &Matched) -> Ordering {
        let primary = match order {
            Order::Ranked => a.key.cmp(&b.key),
            Order::By(key, direction) => {
                let ascending = match key {
                    SortKey::Name => self
                        .case_folded_name(a.i)
                        .cmp(self.case_folded_name(b.i))
                        .then_with(|| self.name(a.i).cmp(self.name(b.i))),
                    SortKey::Path => self.compare_folded_paths(a.i, b.i),
                    _ => a.key.cmp(&b.key),
                };
                match direction {
                    Direction::Ascending => ascending,
                    Direction::Descending => ascending.reverse(),
                }
            }
        };
        primary.then(a.i.cmp(&b.i))
    }
}

/// The size a Size sort uses: file size; Folder size for directories; 0 for
/// symlinks.
fn effective_size(kind: EntryKind, size: u64, folder_size: Option<u64>) -> u64 {
    match kind {
        EntryKind::File => size,
        EntryKind::Dir => folder_size.unwrap_or(0),
        EntryKind::Link => 0,
    }
}

/// The text a merge compares for `order`, computed once per Hit: the
/// case-folded name or Published path for `Name` and `Path` sorts, else empty.
pub(crate) fn hit_fold_key(order: Order, hit: &Hit) -> String {
    let mut key = String::new();
    hit_fold_key_into(&mut key, order, hit);
    key
}

/// [`hit_fold_key`] in `key`, whose old content goes (a buffer reused for many Hits).
pub(crate) fn hit_fold_key_into(key: &mut String, order: Order, hit: &Hit) {
    key.clear();
    match order {
        Order::By(SortKey::Name, _) => case_fold_into(key, hit.name()),
        Order::By(SortKey::Path, _) => case_fold_into(key, hit.published_path()),
        _ => {}
    }
}

/// [`Index::compare`] for Hits of different Indexes: the requested key, then
/// exact Published path (Index position is path order). `fold_a`/`fold_b` come
/// from [`hit_fold_key`]. Keep in sync with `Index::sort_key`/`compare`.
pub(crate) fn compare_hits(order: Order, a: &Hit, fold_a: &str, b: &Hit, fold_b: &str) -> Ordering {
    let primary = match order {
        Order::Ranked => a.rank_class().cmp(&b.rank_class()),
        Order::By(key, direction) => {
            let ascending = match key {
                SortKey::Name => fold_a.cmp(fold_b).then_with(|| a.name().cmp(b.name())),
                SortKey::Path => path_order(fold_a, fold_b),
                SortKey::Size => hit_size(a).cmp(&hit_size(b)),
                SortKey::Modified => a.mtime().cmp(&b.mtime()),
                SortKey::Created => a.btime().cmp(&b.btime()),
            };
            match direction {
                Direction::Ascending => ascending,
                Direction::Descending => ascending.reverse(),
            }
        }
    };
    primary.then_with(|| path_order(a.published_path(), b.published_path()))
}

fn hit_size(h: &Hit) -> u64 {
    effective_size(h.kind(), h.size().unwrap_or(0), h.folder_size())
}

/// Whole-string glob match: `*` is any run of characters, `?` exactly one.
/// With `stop_at_slash`, neither matches `/`.
fn glob_match(pattern: &[char], text: &[char], stop_at_slash: bool) -> bool {
    let ok = |c: char| !(stop_at_slash && c == '/');
    let (mut p, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                backtrack = Some((p, t));
                p += 1;
            }
            Some(&c) if (c == '?' && ok(text[t])) || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((bp, bt)) if ok(text[bt]) => {
                    backtrack = Some((bp, bt + 1));
                    p = bp + 1;
                    t = bt + 1;
                }
                _ => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// [`glob_match`] over UTF-8 bytes, allocating nothing. `*` and `?` are ASCII,
/// so they never occur inside a multi-byte char; `?` and a `*` backtrack step
/// whole chars; literal bytes are compared in lockstep, which is a char
/// comparison because both sides are valid UTF-8 at char boundaries.
fn glob_match_str(pattern: &str, text: &str, stop_at_slash: bool) -> bool {
    let (pattern, text) = (pattern.as_bytes(), text.as_bytes());
    let ok = |b: u8| !(stop_at_slash && b == b'/');
    // Length of the char starting with lead byte `b`.
    let width = |b: u8| match b {
        0..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    };
    let (mut p, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                backtrack = Some((p, t));
                p += 1;
            }
            Some(b'?') if ok(text[t]) => {
                p += 1;
                t += width(text[t]);
            }
            Some(&c) if c != b'?' && c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match backtrack {
                Some((bp, bt)) if ok(text[bt]) => {
                    let next = bt + width(text[bt]);
                    backtrack = Some((bp, next));
                    p = bp + 1;
                    t = next;
                }
                _ => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

/// A path glob: anchored when it starts with `/`, else matching a suffix of
/// the path that starts at a segment boundary.
fn path_glob_match(pattern: &[char], path: &[char]) -> bool {
    path_glob_starts(pattern, path).any(|i| glob_match(pattern, &path[i..], true))
}

/// Where a path glob may start matching: the start of the path when the glob
/// is anchored (starts with `/`), else every segment boundary.
fn path_glob_starts<'a>(pattern: &'a [char], path: &'a [char]) -> impl Iterator<Item = usize> + 'a {
    let anchored = pattern.first() == Some(&'/');
    (0..path.len()).filter(move |&i| i == 0 || (!anchored && path[i - 1] == '/'))
}

/// Substring search on UTF-8: a char-wise substring is a byte-wise one, so
/// the SIMD `memmem` can stand in for a scan over `char`s.
fn contains_text(haystack: &str, needle: &memchr::memmem::Finder<'_>) -> bool {
    needle.find(haystack.as_bytes()).is_some()
}

/// A piece of Entry text (a name) in both comparison forms.
struct ComparableText<'a> {
    exact: Cow<'a, str>,
    case_folded: Cow<'a, str>,
}

impl<'a> ComparableText<'a> {
    fn new(exact: Cow<'a, str>, case_folded: Cow<'a, str>) -> Self {
        ComparableText { exact, case_folded }
    }

    fn text(&self, sensitive: bool) -> &str {
        if sensitive {
            &self.exact
        } else {
            &self.case_folded
        }
    }
}

/// One Entry under evaluation. Names and paths are NFC (the Index stores them
/// so) and the Index holds their case-folded forms, derived at load.
struct Candidate<'a> {
    index: &'a Index,
    i: usize,
    /// A bare `case:` applies to the whole Query.
    case_all: bool,
    /// The Folded name, when the Query's terms can match it.
    folded_name: OnceCell<Option<ComparableText<'a>>>,
    folds: &'a TermFolds,
    needles: &'a TermNeedles,
    and_order: &'a AndOrder,
    dates: &'a ResolvedDates,
    /// The Published path and its case-folded form, each built on first use:
    /// a Query needs only the form its path terms compare in, and most need
    /// neither.
    path_exact: OnceCell<String>,
    path_folded: OnceCell<String>,
    path_exact_chars: OnceCell<Vec<char>>,
    path_folded_chars: OnceCell<Vec<char>>,
}

impl<'a> Candidate<'a> {
    /// The Folded name, read on first use and only when the Query has a
    /// foldable term: looking an Entry's up costs a few memory accesses.
    fn folded_name(&self) -> Option<&ComparableText<'a>> {
        self.folded_name
            .get_or_init(|| {
                if self.folds.is_empty() {
                    return None;
                }
                let index = self.index;
                index.folded_name(self.i).map(|exact| {
                    ComparableText::new(
                        Cow::Borrowed(exact),
                        Cow::Borrowed(index.case_folded_folded_name(self.i).unwrap_or_default()),
                    )
                })
            })
            .as_ref()
    }

    /// Whether the Entry has a Folded name that differs from its name.
    fn folded_differs(&self) -> bool {
        !self.folds.is_empty() && self.index.folded_differs(self.i)
    }

    /// The name in the comparison form `sensitive` asks for, without
    /// building anything.
    fn index_name(&self, sensitive: bool) -> &'a str {
        if sensitive {
            self.index.name(self.i)
        } else {
            self.index.case_folded_name(self.i)
        }
    }

    /// The Published path in the comparison form `sensitive` asks for.
    fn path_text(&self, sensitive: bool) -> &str {
        if sensitive {
            self.path_exact
                .get_or_init(|| self.index.published_path(self.i))
        } else {
            self.path_folded
                .get_or_init(|| self.index.case_folded_path(self.i))
        }
    }

    fn path_chars(&self, sensitive: bool) -> &[char] {
        let (cell, text) = if sensitive {
            (&self.path_exact_chars, self.path_text(true))
        } else {
            (&self.path_folded_chars, self.path_text(false))
        };
        cell.get_or_init(|| text.chars().collect())
    }
}

/// What a term matches an Entry with: the pattern in the comparison form the
/// term asks for (exact or case-folded) as chars and as a prebuilt searcher.
struct TermPattern<'p> {
    chars: &'p [char],
    needle: &'p Needle,
    sensitive: bool,
}

fn term_pattern<'p>(t: &'p Term, c: &'p impl Subject) -> TermPattern<'p> {
    let sensitive = t.is_case_sensitive() || c.case_all();
    let needles = c.needles().get(t);
    let (chars, needle) = if sensitive {
        (t.exact(), &needles.exact)
    } else {
        (t.case_folded(), &needles.case_folded)
    };
    TermPattern {
        chars,
        needle,
        sensitive,
    }
}

/// A literal as text and as a prebuilt `memmem` searcher. Building a
/// searcher per Entry would cost more than the search.
struct Needle {
    text: String,
    finder: memchr::memmem::Finder<'static>,
}

impl Needle {
    fn new(text: String) -> Needle {
        let finder = memchr::memmem::Finder::new(text.as_bytes()).into_owned();
        Needle { text, finder }
    }
}

/// Cheap hash for the term-start keys: each is a distinct small integer.
#[derive(Default)]
struct StartHasher(u64);

impl Hasher for StartHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0 << 8 | u64::from(b);
        }
    }

    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// The per-search compiled form of the Query's terms, keyed by the term's
/// start in the Query (like [`TermFolds`]).
#[derive(Default)]
struct TermNeedles(HashMap<usize, NeedlePair, BuildHasherDefault<StartHasher>>);

struct NeedlePair {
    exact: Needle,
    case_folded: Needle,
}

impl TermNeedles {
    fn collect(query: &Query) -> TermNeedles {
        let mut needles = TermNeedles::default();
        if let Some(expr) = query.expr() {
            needles.walk(expr);
        }
        needles
    }

    /// Keep in sync with `Prefilter::collect` and `TermFolds::collect`: all
    /// three visit the Query's term-bearing nodes.
    fn walk(&mut self, e: &Expr) {
        match e {
            Expr::Term(t) => self.add(t),
            Expr::Modifier(m) => {
                if let ModifierValue::Case(Some(t)) = m.parsed() {
                    self.add(t);
                }
            }
            Expr::Not { operand, .. } => self.walk(operand),
            Expr::And { operands, .. } => operands.iter().for_each(|e| self.walk(e)),
            Expr::Or { alternatives, .. } => alternatives.iter().for_each(|e| self.walk(e)),
            Expr::Group { inner, .. } => self.walk(inner),
        }
    }

    fn add(&mut self, t: &Term) {
        let text = |chars: &[char]| chars.iter().collect::<String>();
        self.0.insert(
            t.range().start,
            NeedlePair {
                exact: Needle::new(text(t.exact())),
                case_folded: Needle::new(text(t.case_folded())),
            },
        );
    }

    fn get(&self, t: &Term) -> &NeedlePair {
        &self.0[&t.range().start]
    }
}

/// A literal that a name must contain for a term to match it.
struct Probe {
    finder: memchr::memmem::Finder<'static>,
    /// The literal must end the name (an extension).
    at_end: bool,
}

impl Probe {
    /// `None` when the pattern has no literal to look for (`*`, `?*`).
    fn new(pattern: &str, glob: bool) -> Option<Probe> {
        let literal = if glob {
            // Longest run between wildcards; the first of equals.
            pattern.split(['*', '?']).fold(
                "",
                |best, run| if run.len() > best.len() { run } else { best },
            )
        } else {
            pattern
        };
        (!literal.is_empty()).then(|| Probe {
            finder: memchr::memmem::Finder::new(literal.as_bytes()).into_owned(),
            at_end: false,
        })
    }

    /// The text `literal` anywhere in a name.
    fn literal(literal: &str) -> Probe {
        Probe {
            finder: memchr::memmem::Finder::new(literal.as_bytes()).into_owned(),
            at_end: false,
        }
    }

    /// `.ext` at the end of a case-folded name.
    fn extension(ext: &str) -> Probe {
        Probe {
            finder: memchr::memmem::Finder::new(format!(".{ext}").as_bytes()).into_owned(),
            at_end: true,
        }
    }

    /// Sets bit `k` of `bits` for each Entry `range.start + k` whose own slot
    /// of `blob` holds the literal. One `memmem` pass over the scan range's
    /// slice of the blob; matches are mapped back to Entries through `offsets`.
    fn mark(&self, blob: &str, offsets: &[u32], range: &Range<usize>, bits: &mut [u64]) {
        let offs = &offsets[range.start..=range.end];
        let base = offs[0] as usize;
        let slice = &blob.as_bytes()[base..offs[offs.len() - 1] as usize];
        let len = self.finder.needle().len();
        let (mut pos, mut k) = (0, 0);
        // One iterator per run of matches: restarting `find` for each costs
        // more than the search between two matches.
        'restart: while pos < slice.len() {
            for found in self.finder.find_iter(&slice[pos..]) {
                let at = pos + found;
                // The Entry whose slot holds byte `at` (empty slots are skipped).
                k = last_slot_at_or_before(offs, base, k, at);
                let end = offs[k + 1] as usize - base;
                if at + len <= end && (!self.at_end || at + len == end) {
                    bits[k / 64] |= 1 << (k % 64);
                } else {
                    // Spans an Entry boundary, or is not at the end: not a
                    // match, but one may start inside it (the iterator would
                    // skip those, being non-overlapping).
                    pos = at + 1;
                    continue 'restart;
                }
            }
            break;
        }
    }
}

/// The last slot `j >= from` whose start (`offs[j] - base`) is at or before
/// byte `at`; slot `from` must be one. Matches come in increasing order and
/// are usually a few slots apart, so this gallops from `from` instead of
/// binary-searching the whole rest of the range.
fn last_slot_at_or_before(offs: &[u32], base: usize, from: usize, at: usize) -> usize {
    let (mut lo, mut step) = (from, 1);
    while lo + step < offs.len() && offs[lo + step] as usize - base <= at {
        lo += step;
        step *= 2;
    }
    let hi = (lo + step).min(offs.len());
    lo + offs[lo..hi].partition_point(|&o| o as usize - base <= at) - 1
}

/// A name term that every Hit must satisfy, as the blob literals it can be
/// satisfied by: in the name, or in the Folded name when the Query has one.
struct RequiredTerm {
    /// Whether the term compares exact (case-sensitive) or case-folded text,
    /// which picks the blob to look in.
    sensitive: bool,
    original: Probe,
    folded: Option<Probe>,
}

/// A necessary condition for a Query to match, evaluated for a whole scan range
/// with `memmem` over the name blob before any Entry is looked at: the ANDed
/// positive name terms (a glob through its longest literal). It never admits
/// a non-Hit's absence: every Hit is a candidate; a candidate still has to
/// pass the full match.
struct Prefilter(Vec<Required>);

enum Required {
    Term(Box<RequiredTerm>),
    /// Literals of which a name holds at least one, in the case-folded name
    /// blob: `ext:` alternatives, and the required literals of a `regex:`.
    AnyOf(Vec<Probe>),
}

impl Prefilter {
    fn new(query: &Query, folds: &TermFolds, needles: &TermNeedles) -> Prefilter {
        let mut terms = Vec::new();
        if let Some(expr) = query.expr() {
            Self::collect(
                expr,
                query.is_case_sensitive(),
                (folds, needles),
                &mut terms,
            );
        }
        Prefilter(terms)
    }

    /// Only conjunctions are followed: an OR or a negation says nothing
    /// about which Entries can match.
    ///
    /// Keep in sync with `TermNeedles::walk` and `TermFolds::collect`: all
    /// three visit the Query's term-bearing nodes, so adding a modifier that
    /// carries a term means changing all three.
    fn collect(
        e: &Expr,
        case_all: bool,
        plan: (&TermFolds, &TermNeedles),
        out: &mut Vec<Required>,
    ) {
        match e {
            Expr::Term(t) => Self::add(t, case_all, plan, out),
            Expr::Modifier(m) => match m.parsed() {
                ModifierValue::Case(Some(t)) => Self::add(t, case_all, plan, out),
                ModifierValue::Ext(exts) if !exts.is_empty() => out.push(Required::AnyOf(
                    exts.iter().map(|e| Probe::extension(e)).collect(),
                )),
                // The regex matches the exact name; the literals are folded
                // from its case-insensitive form, so they hold for both modes.
                ModifierValue::Regex(r) => {
                    if let Some(literals) = r.required_literals() {
                        out.push(Required::AnyOf(
                            literals.iter().map(|l| Probe::literal(l)).collect(),
                        ));
                    }
                }
                _ => {}
            },
            Expr::And { operands, .. } => operands
                .iter()
                .for_each(|e| Self::collect(e, case_all, plan, out)),
            Expr::Group { inner, .. } => Self::collect(inner, case_all, plan, out),
            Expr::Not { .. } | Expr::Or { .. } => {}
        }
    }

    fn add(t: &Term, case_all: bool, plan: (&TermFolds, &TermNeedles), out: &mut Vec<Required>) {
        let glob = match t.kind() {
            TermKind::Substring => false,
            TermKind::Glob => true,
            // Path terms match the path, which is not in the name blob.
            TermKind::Path => return,
        };
        let sensitive = t.is_case_sensitive() || case_all;
        let (folds, all_needles) = plan;
        let needles = all_needles.get(t);
        let original = if sensitive {
            &needles.exact
        } else {
            &needles.case_folded
        };
        let Some(original) = Probe::new(&original.text, glob) else {
            return;
        };
        let folded = match folds.get(t) {
            Some(f) => match Probe::new(&f.needle(sensitive).text, glob) {
                Some(probe) => Some(probe),
                // The Folded-name side matches everything: no filter.
                None => return,
            },
            None => None,
        };
        out.push(Required::Term(Box::new(RequiredTerm {
            sensitive,
            original,
            folded,
        })));
    }

    /// The Entries of `range` that may match, in Index order; all of them
    /// when the Query has nothing to prefilter on.
    fn survivors(&self, index: &Index, range: Range<usize>) -> Survivors {
        if self.0.is_empty() || range.is_empty() {
            return Survivors::All(range);
        }
        let words = range.len().div_ceil(64);
        let mut all = vec![u64::MAX; words];
        let mut term_bits = vec![0u64; words];
        for required in &self.0 {
            term_bits.fill(0);
            match required {
                Required::Term(term) => {
                    let (blob, offsets) = index.name_blob(term.sensitive);
                    term.original.mark(blob, offsets, &range, &mut term_bits);
                    if let (Some(probe), Some((blob, offsets))) =
                        (&term.folded, index.folded_blob(term.sensitive))
                    {
                        probe.mark(blob, offsets, &range, &mut term_bits);
                    }
                }
                Required::AnyOf(probes) => {
                    let (blob, offsets) = index.name_blob(false);
                    for probe in probes {
                        probe.mark(blob, offsets, &range, &mut term_bits);
                    }
                }
            }
            all.iter_mut().zip(&term_bits).for_each(|(a, b)| *a &= b);
        }
        let mut list = Vec::new();
        for (w, mut word) in all.into_iter().enumerate() {
            while word != 0 {
                list.push(range.start + w * 64 + word.trailing_zeros() as usize);
                word &= word - 1;
            }
        }
        Survivors::Some(list.into_iter())
    }
}

enum Survivors {
    All(Range<usize>),
    Some(std::vec::IntoIter<usize>),
}

impl Iterator for Survivors {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Survivors::All(r) => r.next(),
            Survivors::Some(it) => it.next(),
        }
    }
}

/// What a [`Plan`] borrows, built once per search.
struct PlanData {
    folds: TermFolds,
    needles: TermNeedles,
    prefilter: Prefilter,
    and_order: AndOrder,
    dates: ResolvedDates,
    rankless: bool,
}

impl PlanData {
    fn new(index: &Index, query: &Query, ctx: &SearchContext) -> PlanData {
        let folds = query.term_folds(index);
        let needles = TermNeedles::collect(query);
        let prefilter = Prefilter::new(query, &folds, &needles);
        PlanData {
            and_order: AndOrder::collect(query),
            dates: ResolvedDates::collect(query.expr().into_iter(), ctx.now, &ctx.zone),
            rankless: query.expr().is_none_or(|e| !has_rank_leaf(e)),
            folds,
            needles,
            prefilter,
        }
    }

    fn plan(&self) -> Plan<'_> {
        Plan {
            folds: &self.folds,
            needles: &self.needles,
            prefilter: &self.prefilter,
            and_order: &self.and_order,
            dates: &self.dates,
            rankless: self.rankless,
        }
    }
}

/// Everything a search derives from the Query and the Index once, before
/// the per-Entry loop.
#[derive(Clone, Copy)]
struct Plan<'p> {
    folds: &'p TermFolds,
    needles: &'p TermNeedles,
    prefilter: &'p Prefilter,
    and_order: &'p AndOrder,
    dates: &'p ResolvedDates,
    /// The Query has no leaf that ranks (a term or a regex): every Hit has
    /// the default rank, so `rank_of` need not walk the Query per Hit.
    rankless: bool,
}

/// What `expr_matches` reads of the thing it evaluates: an Entry of an Index
/// (a [`Candidate`]) or a [`Hit`] already in hand ([`HitSubject`]). One
/// evaluator serves both, so a client narrowing Hits cannot drift from the
/// engine.
trait Subject {
    fn case_all(&self) -> bool;
    fn dates(&self) -> &ResolvedDates;
    fn kind(&self) -> EntryKind;
    /// A file's size.
    fn file_size(&self) -> u64;
    fn folder_size(&self) -> Option<u64>;
    fn mtime(&self) -> i64;
    fn btime(&self) -> Option<i64>;
    fn database(&self) -> Option<&str>;
    /// The id of the remote Source (a Synced index); `None` for a local Database.
    fn source(&self) -> Option<&str>;
    fn name_text(&self, sensitive: bool) -> &str;
    fn path_text(&self, sensitive: bool) -> &str;
    fn path_chars(&self, sensitive: bool) -> &[char];
    fn needles(&self) -> &TermNeedles;
    fn and_order(&self) -> &AndOrder;
    /// Whether the term matches through the Folded name.
    fn matches_folded(&self, t: &Term) -> bool;
}

impl Subject for Candidate<'_> {
    fn case_all(&self) -> bool {
        self.case_all
    }
    fn dates(&self) -> &ResolvedDates {
        self.dates
    }
    fn kind(&self) -> EntryKind {
        self.index.kind(self.i)
    }
    fn file_size(&self) -> u64 {
        self.index.size(self.i)
    }
    fn folder_size(&self) -> Option<u64> {
        self.index.folder_totals(self.i).map(|t| t.size)
    }
    fn mtime(&self) -> i64 {
        self.index.mtime(self.i)
    }
    fn btime(&self) -> Option<i64> {
        self.index.btime(self.i)
    }
    fn database(&self) -> Option<&str> {
        self.index.database()
    }
    fn source(&self) -> Option<&str> {
        self.index.source().map(|s| s.as_str())
    }
    fn name_text(&self, sensitive: bool) -> &str {
        self.index_name(sensitive)
    }
    fn path_text(&self, sensitive: bool) -> &str {
        Candidate::path_text(self, sensitive)
    }
    fn path_chars(&self, sensitive: bool) -> &[char] {
        Candidate::path_chars(self, sensitive)
    }
    fn needles(&self) -> &TermNeedles {
        self.needles
    }
    fn and_order(&self) -> &AndOrder {
        self.and_order
    }
    fn matches_folded(&self, t: &Term) -> bool {
        term_matches_folded(t, self)
    }
}

/// A [`Hit`] under evaluation by a client that holds no Index. It has no
/// Transform, so it never matches through a Folded name: callers evaluate only
/// what [`narrowable_on_hits`] accepts.
struct HitSubject<'a> {
    hit: &'a Hit,
    dates: &'a ResolvedDates,
    case_all: bool,
    needles: &'a TermNeedles,
    and_order: &'a AndOrder,
    name_folded: OnceCell<String>,
    path_folded: OnceCell<String>,
    path_exact_chars: OnceCell<Vec<char>>,
    path_folded_chars: OnceCell<Vec<char>>,
}

impl Subject for HitSubject<'_> {
    fn case_all(&self) -> bool {
        self.case_all
    }
    fn dates(&self) -> &ResolvedDates {
        self.dates
    }
    fn kind(&self) -> EntryKind {
        self.hit.kind()
    }
    fn file_size(&self) -> u64 {
        self.hit.size().unwrap_or(0)
    }
    fn folder_size(&self) -> Option<u64> {
        self.hit.folder_size()
    }
    fn mtime(&self) -> i64 {
        self.hit.mtime()
    }
    fn btime(&self) -> Option<i64> {
        self.hit.btime()
    }
    /// Only to satisfy the trait: `db:` is not narrowable.
    fn database(&self) -> Option<&str> {
        self.hit.database()
    }
    /// Only to satisfy the trait: `source:` is not narrowable.
    fn source(&self) -> Option<&str> {
        None
    }
    fn name_text(&self, sensitive: bool) -> &str {
        if sensitive {
            self.hit.name()
        } else {
            self.name_folded.get_or_init(|| case_fold(self.hit.name()))
        }
    }
    fn path_text(&self, sensitive: bool) -> &str {
        if sensitive {
            self.hit.published_path()
        } else {
            self.path_folded
                .get_or_init(|| case_fold(self.hit.published_path()))
        }
    }
    fn path_chars(&self, sensitive: bool) -> &[char] {
        let cell = if sensitive {
            &self.path_exact_chars
        } else {
            &self.path_folded_chars
        };
        cell.get_or_init(|| self.path_text(sensitive).chars().collect())
    }
    /// Only to satisfy the trait: a term is not narrowable.
    fn needles(&self) -> &TermNeedles {
        self.needles
    }
    fn and_order(&self) -> &AndOrder {
        self.and_order
    }
    /// Only to satisfy the trait: a term is not narrowable.
    fn matches_folded(&self, _: &Term) -> bool {
        false
    }
}

/// Whether `e` can be decided from Hits alone, with the same answer, rank and
/// highlights a search of the Index would give: only columns, the extension
/// and the path, combined by `AND`, `OR`, `-` and groups. A term or regex
/// would change the Hit's rank and match ranges (and a term may match a
/// Folded name through a Transform only the Server holds); `db:` and
/// `source:` name another view of the data; a relative date is read against
/// the Server's clock; `case:` and `fold:` change how the whole Query reads.
pub(crate) fn narrowable_on_hits(e: &Expr) -> bool {
    match e {
        Expr::Term(_) => false,
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Type(_)
            | ModifierValue::Size(_)
            | ModifierValue::Path(_)
            | ModifierValue::Ext(_) => true,
            ModifierValue::Modified(r) | ModifierValue::Created(r) => !r.is_relative(),
            ModifierValue::Regex(_)
            | ModifierValue::Case(_)
            | ModifierValue::FoldOff
            | ModifierValue::Db(_)
            | ModifierValue::Source(_) => false,
        },
        Expr::Not { operand, .. } => narrowable_on_hits(operand),
        Expr::And { operands, .. } => operands.iter().all(narrowable_on_hits),
        Expr::Or { alternatives, .. } => alternatives.iter().all(narrowable_on_hits),
        Expr::Group { inner, .. } => narrowable_on_hits(inner),
    }
}

/// Evaluates parts of a Query on Hits. It can only be built for parts that
/// [`narrowable_on_hits`] accepts, so nothing it evaluates reads a term, the
/// clock or a Database name.
pub(crate) struct HitMatcher {
    /// The dates of the narrowing parts, resolved in the zone the Server
    /// evaluated in.
    dates: ResolvedDates,
    case_all: bool,
    /// Never read: a narrowable part holds no term. Present for the trait.
    needles: TermNeedles,
    and_order: AndOrder,
}

impl HitMatcher {
    /// The matcher for `parts` of `query`, or `None` when one of them cannot
    /// be decided from Hits alone.
    pub(crate) fn new(query: &Query, parts: &[&Expr], zone: QueryZone) -> Option<HitMatcher> {
        parts
            .iter()
            .all(|e| narrowable_on_hits(e))
            .then(|| HitMatcher {
                // `now` is never read: narrowable_on_hits refuses relative dates.
                dates: ResolvedDates::collect(parts.iter().copied(), i64::MIN, &zone),
                case_all: query.is_case_sensitive(),
                needles: TermNeedles::default(),
                and_order: AndOrder::default(),
            })
    }

    /// Whether `hit` satisfies `e`, one of the parts the matcher was built
    /// for. `dir_scope` is whether a `size:` in `e` matches directories by
    /// Folder size, as `scopes_to_dirs` of the whole Query says.
    pub(crate) fn matches(&self, e: &Expr, hit: &Hit, dir_scope: bool) -> bool {
        let subject = HitSubject {
            hit,
            dates: &self.dates,
            case_all: self.case_all,
            needles: &self.needles,
            and_order: &self.and_order,
            name_folded: OnceCell::new(),
            path_folded: OnceCell::new(),
            path_exact_chars: OnceCell::new(),
            path_folded_chars: OnceCell::new(),
        };
        expr_matches(e, &subject, dir_scope)
    }
}

fn term_matches(t: &Term, c: &impl Subject) -> bool {
    term_matches_original(t, c) || c.matches_folded(t)
}

/// The term, as typed, against the original name (or path).
fn term_matches_original(t: &Term, c: &impl Subject) -> bool {
    let p = term_pattern(t, c);
    match t.kind() {
        TermKind::Substring => contains_text(c.name_text(p.sensitive), &p.needle.finder),
        TermKind::Glob => glob_match_str(&p.needle.text, c.name_text(p.sensitive), false),
        TermKind::Path if t.has_wildcards() => path_glob_match(p.chars, c.path_chars(p.sensitive)),
        TermKind::Path => contains_text(c.path_text(p.sensitive), &p.needle.finder),
    }
}

/// The Transform of the term against the Folded name. Path terms never match
/// Folded names.
fn term_matches_folded(t: &Term, c: &Candidate) -> bool {
    let Some(folded) = c.folds.get(t) else {
        return false;
    };
    let p = term_pattern(t, c);
    let pattern = folded.needle(p.sensitive);
    // An unchanged name matched by an unchanged pattern repeats the original
    // match, which the caller has already tried. Checked before the Folded
    // name is read: most Entries are unchanged.
    if !c.folded_differs() && pattern.text == p.needle.text {
        return false;
    }
    let Some(name) = c.folded_name() else {
        return false;
    };
    let text = name.text(p.sensitive);
    match t.kind() {
        TermKind::Substring => contains_text(text, &pattern.finder),
        TermKind::Glob => glob_match_str(&pattern.text, text, false),
        TermKind::Path => false,
    }
}

/// The extension of a name: the text after its last `.`, unless that dot
/// starts the name (a dotfile has no extension) or ends it.
pub fn name_extension(name: &str) -> Option<&str> {
    let dot = name.rfind('.').filter(|&d| d > 0)?;
    Some(&name[dot + 1..]).filter(|e| !e.is_empty())
}

/// Whether an AND's operands include a positive `type:dir`.
pub(crate) fn scopes_to_dirs(e: &Expr) -> bool {
    matches!(e, Expr::And { operands, .. } if operands.iter().any(is_type_dir))
}

/// Whether `e` is a positive `type:dir`, or a group holding one in an AND.
fn is_type_dir(e: &Expr) -> bool {
    match e {
        Expr::Modifier(m) => matches!(m.parsed(), ModifierValue::Type(EntryKind::Dir)),
        Expr::Group { inner, .. } => is_type_dir(inner) || scopes_to_dirs(inner),
        _ => false,
    }
}

/// What evaluating `e` for one Entry costs, cheapest first: reading a column
/// (`type:`, `size:`, dates), looking at the name (terms, `ext:`, a name
/// regex), building the Entry's path (path terms, `path:` and a regex that
/// matches paths). A compound costs as much as its dearest part.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Cost {
    Column,
    Name,
    Path,
}

fn term_cost(t: &Term) -> Cost {
    match t.kind() {
        TermKind::Path => Cost::Path,
        _ => Cost::Name,
    }
}

fn cost(e: &Expr) -> Cost {
    match e {
        Expr::Term(t) => term_cost(t),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Path(_) => Cost::Path,
            ModifierValue::Regex(r) if r.matches_path() => Cost::Path,
            ModifierValue::Regex(_) | ModifierValue::Ext(_) => Cost::Name,
            ModifierValue::Case(Some(t)) => term_cost(t),
            ModifierValue::Case(None)
            | ModifierValue::Type(_)
            | ModifierValue::Size(_)
            | ModifierValue::Modified(_)
            | ModifierValue::Created(_)
            | ModifierValue::FoldOff
            | ModifierValue::Db(_)
            | ModifierValue::Source(_) => Cost::Column,
        },
        Expr::Not { operand, .. } => cost(operand),
        Expr::And { operands, .. } => operands.iter().map(cost).max().unwrap_or(Cost::Column),
        Expr::Or { alternatives, .. } => {
            alternatives.iter().map(cost).max().unwrap_or(Cost::Column)
        }
        Expr::Group { inner, .. } => cost(inner),
    }
}

/// The evaluation order of the AND nodes whose operands differ in [`Cost`],
/// computed once per search: the cheapest go first (a column check before a
/// name check before building a path, which costs far more than either), and
/// operands of equal cost keep their written order. An AND is the same
/// whichever operand fails first. Keyed by the node's
/// source range, so it also holds for the per-chunk clones of the Query. A
/// range names one AND node: an AND has two or more operands, each a single
/// unary item (term, modifier, `-` or group, never a bare AND), so an AND
/// nested in another sits inside a group (the parentheses widen its range) or
/// is an `OR` alternative (a sibling range), never the same range. An AND
/// whose operands are already in cost order has no entry.
#[derive(Default)]
struct AndOrder(HashMap<u64, Vec<usize>, BuildHasherDefault<StartHasher>>);

impl AndOrder {
    fn collect(query: &Query) -> AndOrder {
        let mut order = AndOrder::default();
        if let Some(expr) = query.expr() {
            order.walk(expr);
        }
        order
    }

    fn walk(&mut self, e: &Expr) {
        match e {
            Expr::Term(_) | Expr::Modifier(_) => {}
            Expr::Not { operand, .. } => self.walk(operand),
            Expr::And { operands, range } => {
                let mut order: Vec<usize> = (0..operands.len()).collect();
                order.sort_by_key(|&k| cost(&operands[k]));
                if order.iter().enumerate().any(|(k, &o)| k != o) {
                    self.0.insert(Self::key(range), order);
                }
                operands.iter().for_each(|e| self.walk(e));
            }
            Expr::Or { alternatives, .. } => alternatives.iter().for_each(|e| self.walk(e)),
            Expr::Group { inner, .. } => self.walk(inner),
        }
    }

    fn key(range: &Range<usize>) -> u64 {
        (range.start as u64) << 32 | range.end as u64
    }

    fn get(&self, range: &Range<usize>) -> Option<&[usize]> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(&Self::key(range)).map(Vec::as_slice)
    }
}

/// The `modified:` / `created:` values of a Query resolved to instants for
/// one search (its "now" and Query time zone), by the value's place in the
/// Query text, which also holds for the per-chunk clones of the Query.
#[derive(Default)]
struct ResolvedDates(HashMap<u64, ResolvedRange, BuildHasherDefault<StartHasher>>);

impl ResolvedDates {
    fn collect<'e>(exprs: impl Iterator<Item = &'e Expr>, now: i64, zone: &QueryZone) -> Self {
        let mut dates = ResolvedDates::default();
        for e in exprs {
            e.for_each_modifier(&mut |m| {
                if let ModifierValue::Modified(r) | ModifierValue::Created(r) = m.parsed() {
                    dates
                        .0
                        .insert(AndOrder::key(&m.range()), r.resolve(now, zone));
                }
            });
        }
        dates
    }

    /// The resolved value of the `modified:` / `created:` modifier `m`.
    fn range(&self, m: &Modifier) -> ResolvedRange {
        *self
            .0
            .get(&AndOrder::key(&m.range()))
            .expect("every date of the Query is resolved when the plan is built")
    }
}

/// `dir_scope`: a `size:` here matches directories by Folder size. It is set
/// by a positive `type:dir` among the operands of an enclosing AND (and
/// inherited by everything nested in that AND, including under `-` and `OR`);
/// `OR` alternatives and negated `type:dir` never set it for their siblings.
fn expr_matches(e: &Expr, c: &impl Subject, dir_scope: bool) -> bool {
    match e {
        Expr::Term(t) => term_matches(t, c),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Type(k) => *k == c.kind(),
            ModifierValue::Path(p) => p.matches(c.path_text(c.case_all()), c.case_all()),
            // Reads only the case-folded name, the form the prefilter already
            // brought into cache.
            ModifierValue::Ext(exts) => {
                name_extension(c.name_text(false)).is_some_and(|ext| exts.iter().any(|e| e == ext))
            }
            ModifierValue::Modified(_) => c.dates().range(m).contains(c.mtime()),
            ModifierValue::Created(_) => c.btime().is_some_and(|t| c.dates().range(m).contains(t)),
            ModifierValue::Size(range) => match c.kind() {
                EntryKind::File => range.contains(c.file_size()),
                EntryKind::Dir if dir_scope => c.folder_size().is_some_and(|s| range.contains(s)),
                _ => false,
            },
            ModifierValue::Case(Some(t)) => term_matches(t, c),
            ModifierValue::Case(None) | ModifierValue::FoldOff => true,
            ModifierValue::Db(name) => c.database() == Some(name.as_str()),
            ModifierValue::Source(name) => match c.source() {
                None => name.eq_ignore_ascii_case("local"),
                Some(id) => name.eq_ignore_ascii_case(id),
            },
            ModifierValue::Regex(r) => {
                let text = if r.matches_path() {
                    c.path_text(true)
                } else {
                    c.name_text(true)
                };
                r.is_match(text, c.case_all())
            }
        },
        Expr::Not { operand, .. } => !expr_matches(operand, c, dir_scope),
        Expr::And { operands, range } => {
            let scope = dir_scope || scopes_to_dirs(e);
            match c.and_order().get(range) {
                // The length check keeps a stale or colliding order from
                // skipping operands or indexing out of bounds.
                Some(order) if order.len() == operands.len() => {
                    order.iter().all(|&k| expr_matches(&operands[k], c, scope))
                }
                _ => operands.iter().all(|e| expr_matches(e, c, scope)),
            }
        }
        Expr::Or { alternatives, .. } => alternatives.iter().any(|e| expr_matches(e, c, dir_scope)),
        Expr::Group { inner, .. } => expr_matches(inner, c, dir_scope),
    }
}

/// A Term run through the Index's Transform, in both comparison forms.
struct FoldedPattern {
    exact: Needle,
    case_folded: Needle,
}

impl FoldedPattern {
    fn needle(&self, sensitive: bool) -> &Needle {
        if sensitive {
            &self.exact
        } else {
            &self.case_folded
        }
    }
}

/// The Query's name terms run through the Transform the Index was built with
/// (not the current config), keyed by the term's start in the Query. Empty
/// when the Index has no Transform or the Query says `fold:off`, which turns
/// Folded-name matching off.
#[derive(Default)]
struct TermFolds(HashMap<usize, FoldedPattern>);

impl TermFolds {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn get(&self, t: &Term) -> Option<&FoldedPattern> {
        self.0.get(&t.range().start)
    }

    /// Keep in sync with `Prefilter::collect` and `TermNeedles::walk`: all
    /// three visit the Query's term-bearing nodes.
    fn collect(&mut self, e: &Expr, transform: Option<&dyn Transform>) {
        match e {
            Expr::Term(t) => self.add(t, transform),
            Expr::Modifier(m) => {
                if let ModifierValue::Case(Some(t)) = m.parsed() {
                    self.add(t, transform);
                }
            }
            Expr::Not { operand, .. } => self.collect(operand, transform),
            Expr::And { operands, .. } => operands.iter().for_each(|e| self.collect(e, transform)),
            Expr::Or { alternatives, .. } => {
                alternatives.iter().for_each(|e| self.collect(e, transform))
            }
            Expr::Group { inner, .. } => self.collect(inner, transform),
        }
    }

    /// Only name terms match Folded names, and only if the Transform leaves
    /// something to match.
    fn add(&mut self, t: &Term, transform: Option<&dyn Transform>) {
        if t.kind() == TermKind::Path {
            return;
        }
        // Without the Transform (an Index from another build) the term is
        // matched untransformed against the Folded names.
        let folded = match transform {
            Some(transform) => crate::transform::folded(transform, t.text()).into_owned(),
            None => nfc(t.text()),
        };
        if folded.is_empty() {
            return;
        }
        self.0.insert(
            t.range().start,
            FoldedPattern {
                case_folded: Needle::new(case_fold(&folded)),
                exact: Needle::new(folded),
            },
        );
    }
}

/// A leaf of the Query that a Candidate satisfies in a positive position.
enum Satisfied<'q> {
    Term(&'q Term),
    Regex(&'q RegexPattern),
}

/// Keep in sync with `rank_of`: both walk the matched part of the Query.
/// Collects the Term and `regex:` leaves that account for a match. A leaf
/// counts only when every enclosing node also matches, and never under `-`.
fn satisfied<'q>(e: &'q Expr, c: &Candidate, dir_scope: bool, out: &mut Vec<Satisfied<'q>>) {
    if !expr_matches(e, c, dir_scope) {
        return;
    }
    match e {
        Expr::Term(t) => out.push(Satisfied::Term(t)),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Case(Some(t)) => out.push(Satisfied::Term(t)),
            ModifierValue::Regex(r) => out.push(Satisfied::Regex(r)),
            _ => {}
        },
        Expr::Not { .. } => {}
        Expr::And { operands, .. } => {
            let scope = dir_scope || scopes_to_dirs(e);
            operands.iter().for_each(|e| satisfied(e, c, scope, out));
        }
        Expr::Or { alternatives, .. } => {
            alternatives
                .iter()
                .for_each(|e| satisfied(e, c, dir_scope, out));
        }
        Expr::Group { inner, .. } => satisfied(inner, c, dir_scope, out),
    }
}

fn term_rank(t: &Term, c: &Candidate) -> RankClass {
    if t.kind() != TermKind::Substring {
        return RankClass::Substring;
    }
    let p = term_pattern(t, c);
    // The better of the two ways the term can match: the original name, and
    // the Folded name through the Transform of the term. A Folded-name match
    // is not demoted.
    let name = c.index_name(p.sensitive);
    let original = if name == p.needle.text {
        Some(RankClass::Exact)
    } else if name.starts_with(&p.needle.text) {
        Some(RankClass::Prefix)
    } else {
        contains_text(name, &p.needle.finder).then_some(RankClass::Substring)
    };
    let folded = term_matches_folded(t, c)
        .then(|| {
            let folded = c.folds.get(t)?;
            Some(name_class(
                c.folded_name()?.text(p.sensitive),
                &folded.needle(p.sensitive).text,
            ))
        })
        .flatten();
    original
        .into_iter()
        .chain(folded)
        .min()
        .unwrap_or(RankClass::Substring)
}

fn name_class(name: &str, pattern: &str) -> RankClass {
    if name == pattern {
        RankClass::Exact
    } else if name.starts_with(pattern) {
        RankClass::Prefix
    } else {
        RankClass::Substring
    }
}

/// Sorts byte ranges and merges overlapping or touching ones.
fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// Entry text as comparison chars, with the map from char positions back to
/// byte ranges of the original text.
struct TextView<'a> {
    text: &'a str,
    chars: Vec<char>,
    map: ViewMap,
}

enum ViewMap {
    /// Case-sensitive: chars are the original chars; byte offset per char,
    /// plus the text length.
    Exact(Vec<usize>),
    Folded(FoldedText),
}

impl<'a> TextView<'a> {
    fn new(text: &'a str, sensitive: bool) -> Self {
        if sensitive {
            let mut offsets: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
            offsets.push(text.len());
            TextView {
                text,
                chars: text.chars().collect(),
                map: ViewMap::Exact(offsets),
            }
        } else {
            let mut folded = FoldedText::new(text);
            TextView {
                text,
                chars: std::mem::take(&mut folded.chars),
                map: ViewMap::Folded(folded),
            }
        }
    }

    /// Byte range in the original text of chars `start..end`.
    fn range(&self, start: usize, end: usize) -> Range<usize> {
        match &self.map {
            ViewMap::Exact(offsets) => offsets[start]..offsets[end],
            ViewMap::Folded(f) => f.original_range(start, end),
        }
    }

    /// Every non-overlapping occurrence of `pattern`.
    fn find_all(&self, pattern: &[char]) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut i = 0;
        while !pattern.is_empty() && i + pattern.len() <= self.chars.len() {
            if self.chars[i..i + pattern.len()] == *pattern {
                out.push(self.range(i, i + pattern.len()));
                i += pattern.len();
            } else {
                i += 1;
            }
        }
        out
    }

    /// A whole-name glob match covers the entire name.
    fn glob(&self, pattern: &[char]) -> Option<Range<usize>> {
        (!self.text.is_empty() && glob_match(pattern, &self.chars, false))
            .then_some(0..self.text.len())
    }

    /// A path glob covers from the segment the match starts at to the end.
    fn path_glob(&self, pattern: &[char]) -> Option<Range<usize>> {
        path_glob_starts(pattern, &self.chars)
            .find(|&i| glob_match(pattern, &self.chars[i..], true))
            .map(|i| self.range(i, i + 1).start..self.text.len())
    }
}

/// The part of each range that lies at or after `offset`, moved by `-offset`.
fn project_into_tail(ranges: &[Range<usize>], offset: usize) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter(|r| r.end > offset)
        .map(|r| r.start.max(offset) - offset..r.end - offset)
        .collect()
}

/// Whether `e` holds a leaf `rank_of` can give a class: a term, a `case:`
/// term or a regex, anywhere. Keep in sync with `rank_of`.
fn has_rank_leaf(e: &Expr) -> bool {
    match e {
        Expr::Term(_) => true,
        Expr::Modifier(m) => matches!(
            m.parsed(),
            ModifierValue::Case(Some(_)) | ModifierValue::Regex(_)
        ),
        Expr::Not { operand, .. } => has_rank_leaf(operand),
        Expr::And { operands, .. } => operands.iter().any(has_rank_leaf),
        Expr::Or { alternatives, .. } => alternatives.iter().any(has_rank_leaf),
        Expr::Group { inner, .. } => has_rank_leaf(inner),
    }
}

/// Keep in sync with `satisfied`: both walk the matched part of the Query.
/// Best class among the name terms in the matched part of `e`. `e` must
/// already match; `OR` alternatives that do not are skipped.
fn rank_of(e: &Expr, c: &Candidate, dir_scope: bool) -> Option<RankClass> {
    match e {
        Expr::Term(t) => Some(term_rank(t, c)),
        Expr::Modifier(m) => match m.parsed() {
            ModifierValue::Case(Some(t)) => Some(term_rank(t, c)),
            ModifierValue::Regex(_) => Some(RankClass::Substring),
            _ => None,
        },
        Expr::Not { .. } => None,
        Expr::And { operands, .. } => {
            let scope = dir_scope || scopes_to_dirs(e);
            operands.iter().filter_map(|e| rank_of(e, c, scope)).min()
        }
        Expr::Or { alternatives, .. } => alternatives
            .iter()
            .filter(|e| expr_matches(e, c, dir_scope))
            .filter_map(|e| rank_of(e, c, dir_scope))
            .min(),
        Expr::Group { inner, .. } => rank_of(inner, c, dir_scope),
    }
}

impl Query {
    /// The Query's name terms transformed with the Index's own Transform.
    fn term_folds(&self, index: &Index) -> TermFolds {
        let mut folds = TermFolds::default();
        if let (Some(_), Some(expr), false) =
            (index.transform_id(), self.expr(), self.is_fold_off())
        {
            folds.collect(expr, index.transform().as_deref());
        }
        folds
    }

    fn candidate<'a>(&self, index: &'a Index, i: usize, plan: Plan<'a>) -> Candidate<'a> {
        Candidate {
            index,
            i,
            case_all: self.is_case_sensitive(),
            folded_name: OnceCell::new(),
            folds: plan.folds,
            needles: plan.needles,
            and_order: plan.and_order,
            dates: plan.dates,
            path_exact: OnceCell::new(),
            path_folded: OnceCell::new(),
            path_exact_chars: OnceCell::new(),
            path_folded_chars: OnceCell::new(),
        }
    }

    fn matches(&self, index: &Index, i: usize, plan: Plan<'_>) -> bool {
        let Some(expr) = self.expr() else {
            return true;
        };
        expr_matches(expr, &self.candidate(index, i, plan), false)
    }

    /// `None` when Entry `i` does not match; otherwise its Ranked-order class
    /// (the best among its name terms, `Substring` when there are none).
    fn match_rank(&self, index: &Index, i: usize, plan: Plan<'_>) -> Option<RankClass> {
        let Some(expr) = self.expr() else {
            return Some(RankClass::default());
        };
        let c = self.candidate(index, i, plan);
        if plan.rankless {
            return expr_matches(expr, &c, false).then(RankClass::default);
        }
        expr_matches(expr, &c, false).then(|| rank_of(expr, &c, false).unwrap_or_default())
    }

    fn satisfied_leaves<'q>(&'q self, c: &Candidate) -> Vec<Satisfied<'q>> {
        let mut out = Vec::new();
        if let Some(expr) = self.expr() {
            satisfied(expr, c, false, &mut out);
        }
        out
    }

    /// Match ranges in the name and in the Published path `path` of Entry `i`.
    /// Name matches appear in the path, and path matches that reach into the
    /// name appear in the name.
    fn match_ranges(
        &self,
        index: &Index,
        i: usize,
        path: &str,
        plan: Plan<'_>,
    ) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
        let c = self.candidate(index, i, plan);
        let name = index.name(i);
        let name_offset = path.len() - name.len();
        let (mut name_ranges, mut path_ranges) = (Vec::new(), Vec::new());
        for leaf in self.satisfied_leaves(&c) {
            match leaf {
                Satisfied::Term(t) => {
                    let TermPattern {
                        chars: pattern,
                        sensitive,
                        ..
                    } = term_pattern(t, &c);
                    match t.kind() {
                        TermKind::Substring => {
                            name_ranges.extend(TextView::new(name, sensitive).find_all(pattern))
                        }
                        TermKind::Glob => {
                            name_ranges.extend(TextView::new(name, sensitive).glob(pattern))
                        }
                        TermKind::Path if t.has_wildcards() => {
                            path_ranges.extend(TextView::new(path, sensitive).path_glob(pattern))
                        }
                        TermKind::Path => {
                            path_ranges.extend(TextView::new(path, sensitive).find_all(pattern))
                        }
                    }
                }
                Satisfied::Regex(r) if r.matches_path() => {
                    path_ranges.extend(r.match_ranges(path, c.case_all))
                }
                Satisfied::Regex(r) => name_ranges.extend(r.match_ranges(name, c.case_all)),
            }
        }
        name_ranges.extend(project_into_tail(&path_ranges, name_offset));
        let name_ranges = merge_ranges(name_ranges);
        path_ranges.extend(
            name_ranges
                .iter()
                .map(|r| r.start + name_offset..r.end + name_offset),
        );
        (name_ranges, merge_ranges(path_ranges))
    }
}

#[cfg(all(test, feature = "native"))]
mod scan_tests {
    use super::*;
    use crate::index::{Entry, EntryFlags, IndexBuilder};

    /// A few thousand Entries with repeating names, mixed kinds, sizes and
    /// times, so that ties are common and the Index-position tie-break is
    /// exercised. Some names equal a Query term exactly (Exact rank), some
    /// start with it (Prefix), the rest contain it (Substring). Some have no
    /// birth time. With a Transform, accented names also match through their
    /// Folded names.
    fn synthetic_index(transform: bool) -> Index {
        let stems = [
            "report",
            "Movie",
            "notes",
            "ÉTÉ",
            "Café",
            "backup",
            "photo",
            "x",
            "naïve",
            // Marks that compose with the letter before them once case-folded.
            "aJ\u{30c}x",
            "AT\u{308}x",
            "J\u{30c}x",
        ];
        let exts = ["pdf", "mkv", "txt", "jpg", "rs"];
        let mut b = IndexBuilder::new();
        if transform {
            b = b.transform_id("und-t-und-latn-d0-ascii");
        }
        let entry = |path: String, kind, n: usize| Entry {
            published_path: path,
            kind,
            size: (n as u64 * 7919) % 1000,
            mtime: (n as i64 * 31) % 50 * 20_000,
            btime: n.is_multiple_of(3).then_some(n as i64 % 9 * 50_000),
            flags: EntryFlags::default(),
        };
        b.add(entry("/data".into(), EntryKind::Dir, 0));
        for d in 0..8 {
            b.add(entry(format!("/data/dir{d}"), EntryKind::Dir, d));
            // Names that are exactly a term, so Exact outranks Prefix.
            for (k, name) in ["report", "Café", "notes.txt", "photo"].iter().enumerate() {
                if d % 2 == k % 2 {
                    b.add(entry(
                        format!("/data/dir{d}/{name}"),
                        EntryKind::File,
                        d + k,
                    ));
                }
            }
            for f in 0..250usize {
                let n = d * 250 + f;
                b.add(entry(
                    format!(
                        "/data/dir{d}/{}-{}.{}",
                        stems[n % stems.len()],
                        n % 37,
                        exts[n % exts.len()]
                    ),
                    EntryKind::File,
                    n,
                ));
            }
        }
        Index::load(b.build().unwrap()).unwrap()
    }

    fn names_index(names: &[&str], transform: bool) -> Index {
        let mut b = IndexBuilder::new();
        if transform {
            b = b.transform_id("und-t-und-latn-d0-ascii");
        }
        let entry = |path: String, kind| Entry {
            published_path: path,
            kind,
            size: 1,
            mtime: 1,
            btime: None,
            flags: EntryFlags::default(),
        };
        b.add(entry("/d".into(), EntryKind::Dir));
        for n in names {
            b.add(entry(format!("/d/{n}"), EntryKind::File));
        }
        Index::load(b.build().unwrap()).unwrap()
    }

    /// The Entries the name-blob prefilter keeps for `q`, by name.
    fn kept(index: &Index, q: &str) -> Vec<String> {
        let query = Query::parse(q).unwrap();
        let folds = query.term_folds(index);
        let needles = TermNeedles::collect(&query);
        Prefilter::new(&query, &folds, &needles)
            .survivors(index, 0..index.len())
            .map(|i| index.name(i).to_string())
            .collect()
    }

    #[test]
    fn prefilter_keeps_only_entries_whose_own_name_holds_the_term() {
        // "xa" + "bx" sit side by side in the blob: "ab" spans the boundary.
        // "a" + "aa": the match at the boundary must not hide the one inside "aa".
        let index = names_index(&["xa", "bx", "ab", "a", "aa", "zzz"], false);
        assert_eq!(kept(&index, "ab"), ["ab"]);
        assert_eq!(kept(&index, "aa"), ["aa"]);
        // Case-insensitive terms look in the case-folded blob, `case:` ones in the exact one.
        let index = names_index(&["REPORT", "Report", "report"], false);
        assert_eq!(kept(&index, "rEpOrT"), ["REPORT", "Report", "report"]);
        assert_eq!(kept(&index, "case:report"), ["report"]);
    }

    #[test]
    fn prefilter_ands_terms_and_leaves_alternatives_and_negations_alone() {
        let index = names_index(&["ab-cd", "ab", "cd", "xy"], false);
        assert_eq!(kept(&index, "ab cd"), ["ab-cd"]);
        assert_eq!(kept(&index, "ab OR cd").len(), 5, "OR is not prefiltered");
        assert_eq!(
            kept(&index, "-ab").len(),
            5,
            "a negation is not prefiltered"
        );
        // A glob is prefiltered on its longest literal.
        assert_eq!(kept(&index, "a?-c*"), ["ab-cd"]);
    }

    #[test]
    fn prefilter_keeps_entries_whose_name_ends_with_an_extension() {
        let index = names_index(
            &["a.jpg", "a.jpgx", "b.png", "jpg", "x.", "x.JPG", "y"],
            false,
        );
        // "x." + "jpg" side by side hold ".jpg" across a boundary; "a.jpgx" does not end with it.
        assert_eq!(kept(&index, "ext:jpg,png"), ["a.jpg", "b.png", "x.JPG"]);
        // Several required parts are ANDed, here the extension and a name term.
        assert_eq!(kept(&index, "ext:jpg,png a"), ["a.jpg"]);
    }

    #[test]
    fn prefilter_looks_in_the_folded_names_too() {
        let index = names_index(&["caf\u{e9}", "cafe", "tea"], true);
        // "cafe" matches the plain name "cafe" and the Folded name of "café".
        assert_eq!(kept(&index, "cafe"), ["cafe", "caf\u{e9}"]);
        assert_eq!(kept(&index, "fold:off cafe"), ["cafe"]);
    }

    /// The order the root AND of `q` is evaluated in.
    fn and_order(q: &str) -> Option<Vec<usize>> {
        let query = Query::parse(q).unwrap();
        let Some(Expr::And { range, .. }) = query.expr() else {
            panic!("{q:?} is not an AND");
        };
        AndOrder::collect(&query).get(range).map(<[usize]>::to_vec)
    }

    #[test]
    fn and_operands_run_cheapest_first_column_then_name_then_path() {
        // size:, type: and modified: read a column; ext:, terms and regex read the name.
        assert_eq!(
            and_order("ext:jpg size:>1 -backup type:file"),
            Some(vec![1, 3, 0, 2])
        );
        assert_eq!(and_order("/Photos draft size:>1"), Some(vec![2, 1, 0]));
        assert_eq!(
            and_order("regex:a (size:>1 | draft) type:file"),
            Some(vec![2, 0, 1]),
            "a group costs its dearest alternative"
        );
        // Already cheapest first, or alike in cost: written order.
        assert_eq!(and_order("size:>1 type:file report"), None);
        assert_eq!(and_order("report ext:jpg"), None);
    }

    #[test]
    fn prefilter_looks_for_the_literals_of_a_regex_in_the_case_folded_names() {
        let index = names_index(
            &[
                "IMG_0001.jpg",
                "img-9",
                "Screenshot_1",
                "my.img",
                "notes",
                "IM",
            ],
            false,
        );
        // Case variants come from the case-folded blob; the literals lose their last
        // character (so `im`, which `IM` holds); the regex decides later.
        assert_eq!(
            kept(&index, r"regex:^(IMG|Screenshot)[_-]\d{4}"),
            ["IM", "IMG_0001.jpg", "Screenshot_1", "img-9", "my.img"]
        );
        // A literal inside the pattern, and a bare `case:` (the sensitive regex
        // matches a subset of what the insensitive one does).
        assert_eq!(kept(&index, r"case: regex:notes\d*"), ["notes"]);
        // ANDed with a name term; no literal, an OR and a negation prefilter nothing.
        assert_eq!(kept(&index, r"regex:img\d ext:jpg"), ["IMG_0001.jpg"]);
        assert_eq!(
            kept(&index, r"regex:\d+").len(),
            7,
            "no literal: a full scan"
        );
        assert_eq!(kept(&index, r"regex:notes OR regex:img").len(), 7);
        assert_eq!(kept(&index, r"-regex:notes").len(), 7);
        // A regex that matches paths is not looked up in the name blob.
        assert_eq!(kept(&index, r"regex:/d/notes").len(), 7);
    }

    /// The prefilter is a necessary condition only: counting through it gives
    /// the count of matching every Entry one by one.
    #[test]
    fn prefiltered_count_equals_matching_every_entry() {
        let ctx = SearchContext::utc(1000);
        let queries = [
            "report",
            "re*rt",
            "rep ort",
            "re?ort-1",
            "*.pdf",
            "*-1?.*",
            "ete",
            "cafe",
            "case:Movie",
            "case:movie",
            "case: Movie",
            "naive",
            "na?ve",
            "na*e-1",
            "notes.txt",
            "photo OR x",
            "-report mkv",
            "x",
            "xx",
            "9",
            "pdf mkv",
            "r?port*pdf",
            "fold:off cafe",
            "(report | notes) pdf",
            "nomatchatall",
            "ext:pdf",
            "ext:PDF,jpg size:>500",
            "ext:txt notes",
            "ext:rs -report",
            "regex:^(report|notes)-\\d+",
            "regex:\\.(pdf|jpg)$",
            "regex:ete|caf",
            "regex:\\p{Lu}t\\p{Lu}",
            "regex:naïve",
            "regex:(?-i)Movie",
            "case: regex:movie",
            "regex:movie\\d* pdf",
            "regex:report OR regex:photo",
            "-regex:report",
            "regex:/dir3/rep",
            "regex:x",
            "regex:\\d+",
            "regex:aj",
            "regex:^aj",
            "regex:aJ.x",
            "regex:(?-i)aJ",
            "regex:at",
            "regex:AT.x",
            "regex:\\.\u{30c}x",
            "regex:j.x",
            "case: regex:AT",
            "size:>500",
            "type:file size:100..400",
            "type:dir size:>100000",
            "size:>100000 type:dir",
            "type:dir size:<150000 notes",
            "-type:dir report",
            "type:file -size:>500 pdf",
            "size:>800 OR type:dir",
            "size:>900 OR modified:1970-01-03",
            "modified:1970-01-02..1970-01-05 ext:pdf",
            "created:1970-01-02..1970-01-04",
            "-created:1970-01-02..1970-01-04 type:file",
            "type:dir -size:>125000",
            "(type:dir size:>100000) | report",
            "case: type:file size:>100 Movie",
            "ext:jpg,png size:>200 modified:1970-01-02..1970-01-09 -backup type:file",
        ];
        for transform in [false, true] {
            let index = synthetic_index(transform);
            for q in queries {
                let query = Query::parse(q).unwrap();
                let folds = query.term_folds(&index);
                let needles = TermNeedles::collect(&query);
                // No prefilter: every Entry is matched one by one.
                let none = Prefilter(Vec::new());
                let and_order = AndOrder::collect(&query);
                let dates = ResolvedDates::collect(query.expr().into_iter(), ctx.now, &ctx.zone);
                let plan = Plan {
                    folds: &folds,
                    needles: &needles,
                    prefilter: &none,
                    and_order: &and_order,
                    dates: &dates,
                    rankless: false,
                };
                let brute: Vec<String> = (0..index.len())
                    .filter(|&i| query.matches(&index, i, plan))
                    .map(|i| index.published_path(i))
                    .collect();
                let mut brute = brute;
                brute.sort();
                let options =
                    SearchOptions::new().order(Order::By(SortKey::Path, Direction::Ascending));
                for chunk in [100, index.len()] {
                    let hits =
                        index.search_scanned(&query, &ctx, &options, ScanMode::Sequential, chunk);
                    // Both sides sorted bytewise: the Hit list is in path order
                    // (checked by the equivalence test), this checks membership.
                    let mut paths: Vec<String> = hits
                        .iter()
                        .map(|h| h.published_path().to_string())
                        .collect();
                    paths.sort();
                    assert_eq!(
                        paths, brute,
                        "{q:?} scan range {chunk} transform={transform}"
                    );
                    assert_eq!(
                        index.count_scanned(&query, &ctx, ScanMode::Sequential, chunk),
                        brute.len(),
                        "count {q:?} scan range {chunk} transform={transform}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_root_is_a_candidate_only_through_its_last_segment() {
        // The Root's slot in the blob holds "/home/x": "home" is in the slot but
        // not in the name "x", so the Root must not be a Hit (the full match decides).
        let mut b = IndexBuilder::new();
        let entry = |path: &str, kind| Entry {
            published_path: path.into(),
            kind,
            size: 1,
            mtime: 1,
            btime: None,
            flags: EntryFlags::default(),
        };
        b.add(entry("/home/x", EntryKind::Dir));
        b.add(entry("/home/x/home.txt", EntryKind::File));
        let index = Index::load(b.build().unwrap()).unwrap();
        let ctx = SearchContext::utc(1000);
        let hits = |q: &str| -> Vec<String> {
            index
                .search_scanned(
                    &Query::parse(q).unwrap(),
                    &ctx,
                    &SearchOptions::new(),
                    ScanMode::Sequential,
                    1,
                )
                .iter()
                .map(|h| h.published_path().to_string())
                .collect()
        };
        assert_eq!(hits("home"), ["/home/x/home.txt"]);
        assert_eq!(hits("x"), ["/home/x", "/home/x/home.txt"]);
        assert_eq!(hits("ext:txt"), ["/home/x/home.txt"]);
    }

    #[test]
    fn a_bare_case_modifier_makes_the_prefiltered_terms_case_sensitive() {
        let index = names_index(&["Report", "report", "REPORT"], false);
        assert_eq!(kept(&index, "case: report"), ["report"]);
        assert_eq!(kept(&index, "case: Report"), ["Report"]);
        assert_eq!(kept(&index, "report"), ["REPORT", "Report", "report"]);
    }

    #[test]
    fn str_glob_agrees_with_the_char_glob() {
        let patterns = [
            "*",
            "?",
            "a*",
            "*a",
            "a?c",
            "*\u{e9}*",
            "?\u{e9}",
            "\u{e9}?",
            "a*b*c",
            "??",
            "*/?",
            "a/*",
            "",
            "*\u{1F600}",
        ];
        let texts = [
            "",
            "a",
            "abc",
            "a\u{e9}c",
            "\u{e9}",
            "\u{e9}\u{e9}",
            "x\u{e9}",
            "a/b",
            "a/bc",
            "\u{1F600}",
            "a\u{1F600}",
            "aXbYc",
            "b/c",
        ];
        for p in patterns {
            for t in texts {
                for slash in [false, true] {
                    let (pc, tc): (Vec<char>, Vec<char>) =
                        (p.chars().collect(), t.chars().collect());
                    assert_eq!(
                        glob_match_str(p, t, slash),
                        glob_match(&pc, &tc, slash),
                        "{p:?} {t:?} {slash}"
                    );
                }
            }
        }
    }

    #[test]
    fn parallel_scan_gives_the_same_hits_in_the_same_order_as_sequential() {
        let ctx = SearchContext::utc(1000);
        let queries = [
            "",
            "report",
            "re*rt",
            "-report mkv",
            "regex:^[a-m].*-1\\d\\.",
            "regex:^(report|notes)-\\d+\\.(pdf|txt)$",
            "regex:movie|\\p{Lu}t\\p{Lu} size:>100",
            "size:>500",
            "type:file size:100..400",
            "type:dir size:>100000",
            "size:>100000 type:dir",
            "type:dir size:<150000 notes",
            "-type:dir report",
            "type:file -size:>500 pdf",
            "size:>800 OR type:dir",
            "size:>900 OR modified:1970-01-03",
            "modified:1970-01-02..1970-01-05 ext:pdf",
            "created:1970-01-02..1970-01-04",
            "-created:1970-01-02..1970-01-04 type:file",
            "type:dir -size:>125000",
            "(type:dir size:>100000) | report",
            "case: type:file size:>100 Movie",
            "ext:jpg,png size:>200 modified:1970-01-02..1970-01-09 -backup type:file",
            "ext:pdf|jpg size:>500",
            "case:Movie",
            "ete",
            "cafe",
            "naive",
            "fold:off cafe",
            "dir3/ photo",
            "type:dir",
            "report | notes modified:<2000",
            "report OR notes modified:<2000",
            "re*rt-1? pdf",
            "?o?e",
            "*",
            "na?ve",
            "nomatchatall",
        ];
        let folded_queries = [
            "regex:caf|ete",
            "size:>500 cafe",
            "type:dir size:>100000 ete",
            "-size:>500 ete",
            "ext:jpg,png size:>200 modified:1970-01-02..1970-01-09 -backup type:file",
            "report",
            "ete",
            "cafe",
            "naive",
            "fold:off cafe",
            "-report mkv",
        ];
        let orders = [
            Order::Ranked,
            Order::By(SortKey::Name, Direction::Ascending),
            Order::By(SortKey::Name, Direction::Descending),
            Order::By(SortKey::Path, Direction::Descending),
            Order::By(SortKey::Size, Direction::Descending),
            Order::By(SortKey::Modified, Direction::Ascending),
            Order::By(SortKey::Created, Direction::Ascending),
            Order::By(SortKey::Created, Direction::Descending),
        ];
        for transform in [false, true] {
            let index = synthetic_index(transform);
            // One chunk: no per-chunk top-k, so the oracle shares none of the
            // logic under test.
            let whole = index.len();
            for q in queries {
                // Building the Transform per search is slow in a debug build.
                if transform && !folded_queries.contains(&q) {
                    continue;
                }
                let query = Query::parse(q).unwrap_or_else(|e| panic!("{q}: {e:?}"));
                for (o, order) in orders.into_iter().enumerate() {
                    if transform && ![0, 2, 7].contains(&o) {
                        continue;
                    }
                    let options = SearchOptions::new().order(order);
                    let all =
                        index.search_scanned(&query, &ctx, &options, ScanMode::Sequential, whole);
                    // The fixture reaches every branch it is there for.
                    if order == Order::Ranked && q == "report" {
                        let mut ranks: Vec<_> = all.iter().map(|h| h.rank_class()).collect();
                        ranks.dedup();
                        assert_eq!(ranks, [RankClass::Exact, RankClass::Prefix]);
                    }
                    if order == Order::Ranked && q == "cafe" && transform {
                        assert!(all.iter().any(|h| h.matched_only_via_folded_name()));
                    }
                    for limit in [0, 1, 3, 10, 500, 1 << 63, usize::MAX] {
                        let limited = options.limit(limit);
                        let expected = &all[..limit.min(all.len())];
                        let ctxt = format!("{q:?} {order:?} {limit} transform={transform}");
                        for chunk in [64, 1000] {
                            if chunk == 1000 && limit != 10 {
                                continue;
                            }
                            let par = index.search_scanned(
                                &query,
                                &ctx,
                                &limited,
                                ScanMode::Parallel,
                                chunk,
                            );
                            assert_eq!(par, expected, "{ctxt} chunk={chunk}");
                        }
                    }
                    let par = index.search_scanned(&query, &ctx, &options, ScanMode::Parallel, 64);
                    assert_eq!(par, all, "{q:?} {order:?} unlimited transform={transform}");
                }
                let count = index.count_scanned(&query, &ctx, ScanMode::Sequential, whole);
                assert_eq!(
                    count,
                    index.count_scanned(&query, &ctx, ScanMode::Parallel, 64),
                    "count {q:?} transform={transform}"
                );
                if q == "report" {
                    assert!(count > 100, "the fixture should have many Hits");
                }
            }
        }
    }
}
