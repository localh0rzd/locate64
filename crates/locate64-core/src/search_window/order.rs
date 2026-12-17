//! The display order of the rows, made without holding up the host's UI
//! thread: sorting and merging a million Hits takes far longer than a frame,
//! so the work is cut into slices. Each event does one slice and, while
//! work is left, the model asks for a [`SearchWindowCommand::ScheduleWork`];
//! the host answers with a [`SearchWindowEvent::WorkTick`] once it has
//! handled the input waiting, and each tick does one more slice.
//!
//! Until the order is complete the rows are the last order made, kept to
//! what is still held: Hits not yet ordered are not shown yet, and a new
//! Sort shows the old order until the new one is ready. Discarded Hits are
//! freed in slices too (freeing a million takes a tenth of a second).
//!
//! [`SearchWindowCommand::ScheduleWork`]: super::SearchWindowCommand::ScheduleWork
//! [`SearchWindowEvent::WorkTick`]: super::SearchWindowEvent::WorkTick

use super::{SearchWindow, count};
use crate::hit::Hit;
use crate::search::{Order, compare_hits, hit_fold_key, hit_fold_key_into};
use std::cmp::Ordering;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as Atomic};

/// How much work one slice does without a clock: Hits looked at plus
/// comparisons made, a few milliseconds' worth.
pub(super) const SLICE_UNITS: u64 = 60_000;
/// How long one slice works when the host gave the model a clock.
pub(super) const SLICE_MS: f64 = 3.0;
/// Fewer discarded Hits than this are freed at once.
const FREE_AT_ONCE: usize = 4096;
/// Runs sorted by insertion before they are merged.
const RUN: usize = 24;

/// A new identity for a Source's state, which outlives its position in the list.
pub(super) fn next_serial() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Atomic::Relaxed)
}

/// What one Source contributes to an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SourceKey {
    /// The Source's state ([`SourceState::serial`](super::SourceState)).
    serial: u64,
    /// Bumped whenever its Hits are replaced or removed, not when Hits are added.
    epoch: u64,
    checked: bool,
    /// How many of its Hits (from the first) the order holds; 0 when unchecked.
    pub(super) len: usize,
}

/// What an order holds: per Source, by position, how many of its Hits, in which Sort.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RowOrderKey {
    pub(super) sort: Order,
    pub(super) sources: Vec<SourceKey>,
}

/// Rows (Source position, Hit index) sorted by `key.sort`, then Source, then
/// arrival: exactly the first `len` Hits of each checked Source in `key`.
#[derive(Debug)]
pub(super) struct RowOrder {
    pub(super) key: RowOrderKey,
    pub(super) rows: Vec<(u32, u32)>,
}

/// How much a slice may still do.
pub(super) struct Budget<'a> {
    left: u64,
    clock: Option<(&'a (dyn Fn() -> f64 + Send + Sync), f64)>,
    since_look: u64,
}

impl<'a> Budget<'a> {
    pub(super) fn new(clock: Option<&'a (dyn Fn() -> f64 + Send + Sync)>) -> Budget<'a> {
        match clock {
            // with a clock, time decides; the units only bound a clock that does not move
            Some(now) => Budget {
                left: 50 * SLICE_UNITS,
                clock: Some((now, now() + SLICE_MS)),
                since_look: 0,
            },
            None => Budget {
                left: SLICE_UNITS,
                clock: None,
                since_look: 0,
            },
        }
    }

    pub(super) fn spend(&mut self, units: u64) {
        self.left = self.left.saturating_sub(units);
        self.since_look += units;
    }

    /// Whether the slice is used up.
    pub(super) fn spent(&mut self) -> bool {
        if self.left == 0 {
            return true;
        }
        if let Some((now, deadline)) = self.clock
            && self.since_look >= 64
        {
            self.since_look = 0;
            if now() >= deadline {
                self.left = 0;
                return true;
            }
        }
        false
    }
}

/// Hits being sorted: the text their Sort compares, Source position, Hit index.
type Keyed = Vec<(String, u32, u32)>;

/// Compares two Hits as the display order does.
fn compare(
    w: &SearchWindow,
    sort: Order,
    (fa, pa, ia): (&str, u32, u32),
    (fb, pb, ib): (&str, u32, u32),
) -> Ordering {
    let a = &w.sources[pa as usize].hits[ia as usize];
    let b = &w.sources[pb as usize].hits[ib as usize];
    compare_hits(sort, a, fa, b, fb)
        .then(pa.cmp(&pb))
        .then(ia.cmp(&ib))
}

/// A bottom-up merge sort of a permutation that stops and resumes anywhere.
struct MergeSort {
    src: Vec<u32>,
    dst: Vec<u32>,
    phase: SortPhase,
}

enum SortPhase {
    /// Checking whether the input is sorted already (local results come sorted).
    Check {
        at: usize,
    },
    /// Sorting runs of [`RUN`] by insertion.
    Runs {
        lo: usize,
    },
    /// Merging runs of `width` in pairs, the pair at `lo` up to `i` and `j`.
    Merge {
        width: usize,
        lo: usize,
        i: usize,
        j: usize,
    },
    Done,
}

impl MergeSort {
    fn new(n: usize) -> MergeSort {
        MergeSort {
            src: (0..n as u32).collect(),
            dst: Vec::new(),
            phase: SortPhase::Check { at: 1 },
        }
    }

    /// Sorts on until done (`true`) or the budget is spent.
    fn run(&mut self, budget: &mut Budget, less_eq: impl Fn(u32, u32) -> bool) -> bool {
        let n = self.src.len();
        loop {
            match &mut self.phase {
                SortPhase::Check { at } => {
                    while *at < n {
                        if budget.spent() {
                            return false;
                        }
                        budget.spend(1);
                        if !less_eq(*at as u32 - 1, *at as u32) {
                            break;
                        }
                        *at += 1;
                    }
                    let sorted = *at >= n;
                    self.phase = if sorted {
                        SortPhase::Done
                    } else {
                        SortPhase::Runs { lo: 0 }
                    };
                }
                SortPhase::Runs { lo } => {
                    while *lo < n {
                        if budget.spent() {
                            return false;
                        }
                        let run = &mut self.src[*lo..(*lo + RUN).min(n)];
                        let mut compares = 0;
                        for k in 1..run.len() {
                            let mut m = k;
                            while m > 0 {
                                compares += 1;
                                if less_eq(run[m - 1], run[m]) {
                                    break;
                                }
                                run.swap(m - 1, m);
                                m -= 1;
                            }
                        }
                        budget.spend(compares);
                        *lo += RUN;
                    }
                    self.dst = vec![0; n];
                    self.phase = if n <= RUN {
                        SortPhase::Done
                    } else {
                        SortPhase::Merge {
                            width: RUN,
                            lo: 0,
                            i: 0,
                            j: RUN.min(n),
                        }
                    };
                }
                SortPhase::Merge { width, lo, i, j } => {
                    let w = *width;
                    while *lo < n {
                        let mid = (*lo + w).min(n);
                        let hi = (*lo + 2 * w).min(n);
                        while *i < mid && *j < hi {
                            if budget.spent() {
                                return false;
                            }
                            budget.spend(1);
                            let k = *lo + (*i - *lo) + (*j - mid);
                            if less_eq(self.src[*i], self.src[*j]) {
                                self.dst[k] = self.src[*i];
                                *i += 1;
                            } else {
                                self.dst[k] = self.src[*j];
                                *j += 1;
                            }
                        }
                        let k = *lo + (*i - *lo) + (*j - mid);
                        if *i < mid {
                            self.dst[k..hi].copy_from_slice(&self.src[*i..mid]);
                        } else {
                            self.dst[k..hi].copy_from_slice(&self.src[*j..hi]);
                        }
                        *lo = hi;
                        *i = hi;
                        *j = (hi + w).min(n);
                    }
                    std::mem::swap(&mut self.src, &mut self.dst);
                    let width = 2 * w;
                    self.phase = if width >= n {
                        SortPhase::Done
                    } else {
                        SortPhase::Merge {
                            width,
                            lo: 0,
                            i: 0,
                            j: width.min(n),
                        }
                    };
                }
                SortPhase::Done => return true,
            }
        }
    }
}

/// Making the order of `target` from `from`: the Hits `from` lacks, sorted
/// among themselves and placed into it. When the Sort changed, `from` is
/// what is shown meanwhile and every Hit is sorted anew.
pub(super) struct OrderJob {
    /// The order the job started from; it is the one shown while the job runs.
    from: Arc<RowOrder>,
    target: RowOrderKey,
    /// The Hits are merged into `from` (same Sort), not sorted from scratch.
    merge: bool,
    keyed: Keyed,
    stage: Stage,
}

enum Stage {
    Collect {
        pos: usize,
        i: usize,
    },
    Sort(MergeSort),
    /// Each sorted new Hit put among `from`'s rows (into `out`), at a place searched for from
    /// where the last went; `copied` of `from`'s rows are in `out`.
    Place {
        k: usize,
        copied: usize,
        perm: Vec<u32>,
        out: Vec<(u32, u32)>,
        placed: Vec<(u32, u32, u32)>,
    },
}

/// A finished job: the order and, for a merge, where each new Hit went among the old rows.
pub(super) struct Made {
    pub(super) order: RowOrder,
    /// (Source position, Hit index, row it went before in `from`), for a merge.
    pub(super) placed: Vec<(u32, u32, u32)>,
    pub(super) resorted: bool,
    /// The sort's texts, to be freed later.
    keyed: Keyed,
}

impl OrderJob {
    fn new(from: Arc<RowOrder>, target: RowOrderKey) -> OrderJob {
        OrderJob {
            merge: from.key.sort == target.sort,
            from,
            target,
            keyed: Vec::new(),
            stage: Stage::Collect { pos: 0, i: 0 },
        }
    }

    /// Whether the job still makes part of the order of `key` from what is shown.
    fn fits(&self, shown: &Arc<RowOrder>, key: &RowOrderKey) -> bool {
        Arc::ptr_eq(&self.from, shown)
            && self.target.sort == key.sort
            && self.target.sources.len() == key.sources.len()
            && self.target.sources.iter().zip(&key.sources).all(|(t, k)| {
                t.serial == k.serial
                    && t.epoch == k.epoch
                    && t.checked == k.checked
                    && t.len <= k.len
            })
    }

    /// Works on until done or the budget is spent.
    fn run(&mut self, w: &SearchWindow, budget: &mut Budget) -> Option<Made> {
        let sort = self.target.sort;
        loop {
            match &mut self.stage {
                Stage::Collect { pos, i } => {
                    while *pos < self.target.sources.len() {
                        let t = &self.target.sources[*pos];
                        let start = if self.merge {
                            self.from.key.sources[*pos].len
                        } else {
                            0
                        };
                        *i = (*i).max(start);
                        let hits = &w.sources[*pos].hits;
                        let mut from_i = hits.iter_from(*i);
                        while *i < t.len {
                            if budget.spent() {
                                return None;
                            }
                            budget.spend(1);
                            let hit = from_i.next().expect("the Hits the key counts");
                            self.keyed
                                .push((hit_fold_key(sort, hit), *pos as u32, *i as u32));
                            *i += 1;
                        }
                        *pos += 1;
                        *i = 0;
                    }
                    count(&w.work.hits_ordered, self.keyed.len());
                    count(
                        if self.merge && !self.from.rows.is_empty() {
                            &w.work.orders_merged
                        } else {
                            &w.work.orders_sorted
                        },
                        1,
                    );
                    self.stage = Stage::Sort(MergeSort::new(self.keyed.len()));
                }
                Stage::Sort(sorter) => {
                    let keyed = &self.keyed;
                    let less_eq = |a: u32, b: u32| {
                        let (fa, pa, ia) = &keyed[a as usize];
                        let (fb, pb, ib) = &keyed[b as usize];
                        compare(w, sort, (fa.as_str(), *pa, *ia), (fb.as_str(), *pb, *ib)).is_le()
                    };
                    if !sorter.run(budget, less_eq) {
                        return None;
                    }
                    let perm = std::mem::take(&mut sorter.src);
                    let rows = if self.merge { self.from.rows.len() } else { 0 };
                    self.stage = Stage::Place {
                        k: 0,
                        copied: 0,
                        out: Vec::with_capacity(rows + perm.len()),
                        placed: Vec::with_capacity(if self.merge { perm.len() } else { 0 }),
                        perm,
                    };
                }
                Stage::Place {
                    k,
                    copied,
                    perm,
                    out,
                    placed,
                } => {
                    let rows: &[(u32, u32)] = if self.merge { &self.from.rows } else { &[] };
                    let mut other = String::new();
                    while *k < perm.len() {
                        if budget.spent() {
                            return None;
                        }
                        let (fold, pos, i) = &self.keyed[perm[*k] as usize];
                        let mut compares = 1;
                        let mut less = |at: usize| {
                            compares += 1;
                            let (p, j) = rows[at];
                            let hit = &w.sources[p as usize].hits[j as usize];
                            hit_fold_key_into(&mut other, sort, hit);
                            compare(w, sort, (other.as_str(), p, j), (fold.as_str(), *pos, *i))
                                .is_lt()
                        };
                        // galloping from where the last one went, then a binary search
                        let (mut lo, mut step) = (*copied, 1);
                        let mut hi = rows.len();
                        while lo + step - 1 < rows.len() {
                            let probe = lo + step - 1;
                            if !less(probe) {
                                hi = probe;
                                break;
                            }
                            lo = probe + 1;
                            step *= 2;
                        }
                        let (mut a, mut b) = (lo, hi);
                        while a < b {
                            let mid = a + (b - a) / 2;
                            if less(mid) {
                                a = mid + 1;
                            } else {
                                b = mid;
                            }
                        }
                        // the rows before it are copied once, as the places are found
                        budget.spend(compares + (a - *copied) as u64 / 256);
                        out.extend_from_slice(&rows[*copied..a]);
                        *copied = a;
                        out.push((*pos, *i));
                        if self.merge {
                            placed.push((*pos, *i, a as u32));
                        }
                        *k += 1;
                    }
                    out.extend_from_slice(&rows[*copied..]);
                    return Some(Made {
                        order: RowOrder {
                            key: self.target.clone(),
                            rows: std::mem::take(out),
                        },
                        placed: std::mem::take(placed),
                        resorted: !self.merge,
                        keyed: std::mem::take(&mut self.keyed),
                    });
                }
            }
        }
    }
}

/// What is let go of, freed a slice at a time: Hits, and the texts a sort compared.
#[derive(Default)]
pub(super) struct Discarded {
    hits: Vec<Vec<Hit>>,
    keyed: Vec<Keyed>,
    /// Anything else, let go of an item at a time.
    rest: Vec<Box<dyn Iterator<Item = ()> + Send + Sync>>,
}

impl Discarded {
    fn is_empty(&self) -> bool {
        self.hits.is_empty() && self.keyed.is_empty() && self.rest.is_empty()
    }

    /// Lets go of every item of `lists` (maps, say) later.
    pub(super) fn let_go<L, T>(&mut self, lists: impl IntoIterator<Item = L>)
    where
        L: IntoIterator<Item = T>,
        L::IntoIter: Send + Sync + 'static,
        T: 'static,
    {
        for list in lists {
            self.rest.push(Box::new(list.into_iter().map(drop)));
        }
    }

    fn free(&mut self, budget: &mut Budget) {
        free_from(&mut self.keyed, budget);
        free_from(&mut self.hits, budget);
        while let Some(last) = self.rest.last_mut() {
            loop {
                if budget.spent() {
                    return;
                }
                let n = last.by_ref().take(256).count();
                budget.spend(n.max(1) as u64);
                if n < 256 {
                    break;
                }
            }
            if let Some(emptied) = self.rest.pop() {
                drop_elsewhere(emptied);
            }
        }
    }
}

fn free_from<T: Send + 'static>(lists: &mut Vec<Vec<T>>, budget: &mut Budget) {
    while let Some(last) = lists.last_mut() {
        while !last.is_empty() {
            if budget.spent() {
                return;
            }
            let keep = last.len().saturating_sub(256);
            budget.spend((last.len() - keep) as u64);
            last.truncate(keep);
        }
        if let Some(emptied) = lists.pop() {
            drop_elsewhere(emptied);
        }
    }
}

/// Lets go of `v`, a large allocation on another thread where there is one (native): handing a
/// hundred megabytes back to the system took milliseconds.
pub(super) fn drop_elsewhere<T: Send + 'static>(v: T) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        use std::sync::mpsc::{Sender, channel};
        static DROPPER: OnceLock<Option<Sender<Box<dyn Send>>>> = OnceLock::new();
        let dropper = DROPPER.get_or_init(|| {
            let (send, receive) = channel::<Box<dyn Send>>();
            std::thread::Builder::new()
                .name("locate64-drop".into())
                .spawn(move || receive.into_iter().for_each(drop))
                .ok()
                .map(|_| send)
        });
        if let Some(dropper) = dropper {
            let _ = dropper.send(Box::new(v));
            return;
        }
    }
    drop(v);
}

impl SearchWindow {
    /// What the order of the Hits held now holds.
    pub(super) fn order_key(&self) -> RowOrderKey {
        RowOrderKey {
            sort: self.settings.sort,
            sources: self
                .sources
                .iter()
                .map(|s| SourceKey {
                    serial: s.serial,
                    epoch: s.hits_epoch,
                    checked: s.checked,
                    len: if s.checked { s.hits.len() } else { 0 },
                })
                .collect(),
        }
    }

    /// The display order of the checked Sources' Hits, as far as it is made:
    /// the last order made, without what is no longer held or no longer
    /// checked. Hits not yet ordered have no row yet (see [`Self::settle_order`]).
    pub(super) fn row_order(&self) -> Arc<RowOrder> {
        let key = self.order_key();
        let mut cache = self.row_order.lock().unwrap_or_else(|e| e.into_inner());
        let order = match cache.take() {
            Some(order) => kept_of(order, &key),
            None => Arc::new(RowOrder {
                key: RowOrderKey {
                    sort: key.sort,
                    sources: key
                        .sources
                        .iter()
                        .map(|s| SourceKey { len: 0, ..*s })
                        .collect(),
                },
                rows: Vec::new(),
            }),
        };
        *cache = Some(order.clone());
        order
    }

    /// Lets the host's clock bound each slice of work by time ([`SLICE_MS`])
    /// instead of by a count of steps.
    pub fn set_clock(&mut self, now_ms: impl Fn() -> f64 + Send + Sync + 'static) {
        self.clock = Some(Arc::new(now_ms));
    }

    /// Hits that are let go of: freed now when few, else a slice at a time.
    pub(super) fn discard(&mut self, hits: super::Hits) {
        if hits.len() < FREE_AT_ONCE {
            return;
        }
        self.discarded.hits.extend(hits.into_chunks());
    }

    /// One slice of work: the order, then freeing; asks for another tick while work is left.
    /// A slice of the work on the rows: narrowing, then ordering. Whether they are done.
    pub(super) fn rows_slice(&mut self, budget: &mut Budget) -> bool {
        self.view_changed_by_work = false;
        self.narrow_on(budget) && self.settle_order(budget)
    }

    /// The rest of the slice (after [`rows_slice`](Self::rows_slice), which says whether the
    /// rows are done): the host's answers about paths, a carried Select all, the index of Hits
    /// by path, the selection's facts, then letting go of what is discarded. Asks for a tick
    /// while work is left.
    pub(super) fn work_slice(&mut self, budget: &mut Budget, rows_done: bool) {
        let settled = rows_done
            && self.answered_paths(budget)
            && self.carry_on(budget)
            && self.index_on(budget)
            && self.settle_facts(budget);
        if settled {
            let mut discarded = std::mem::take(&mut self.discarded);
            discarded.free(budget);
            self.discarded = discarded;
        }
        if (!settled || !self.discarded.is_empty()) && !self.work_scheduled {
            self.work_scheduled = true;
            self.commands
                .push(super::SearchWindowCommand::ScheduleWork {});
        }
    }

    /// Makes the order of the Hits held, as far as `budget` goes. Whether it is complete.
    pub(super) fn settle_order(&mut self, budget: &mut Budget) -> bool {
        loop {
            let shown = self.row_order();
            let key = self.order_key();
            if shown.key == key {
                if let Some(stale) = self.order_job.take() {
                    self.discarded.keyed.push(stale.keyed);
                }
                return true;
            }
            let mut job = match self.order_job.take() {
                Some(job) if job.fits(&shown, &key) => job,
                // (a new Sort sorts everything anew; the old order shows meanwhile)
                stale => {
                    if let Some(stale) = stale {
                        self.discarded.keyed.push(stale.keyed);
                    }
                    OrderJob::new(shown.clone(), key)
                }
            };
            match job.run(self, budget) {
                Some(mut made) => {
                    self.discarded.keyed.push(std::mem::take(&mut made.keyed));
                    self.install(&shown, made);
                }
                None => {
                    self.order_job = Some(job);
                    return false;
                }
            }
        }
    }

    /// Shows `order` narrowed as the Hits were: `moved[pos]`, for each narrowed
    /// Source, is each old Hit's new index (`u32::MAX` for one gone). Sorted
    /// rows that lose some stay sorted: nothing is sorted again.
    pub(super) fn install_narrowed(&mut self, order: &RowOrder, moved: &[Option<Vec<u32>>]) {
        let now = self.order_key();
        let aligned =
            order.key.sources.len() == now.sources.len()
                && order.key.sources.iter().zip(&now.sources).zip(moved).all(
                    |((was, is), moved)| {
                        was.serial == is.serial
                            && was.checked == is.checked
                            && (moved.is_some() || was.epoch == is.epoch)
                    },
                );
        if !aligned {
            return;
        }
        let rows = order
            .rows
            .iter()
            .filter_map(|&(pos, i)| match &moved[pos as usize] {
                None => Some((pos, i)),
                Some(m) => {
                    let to = m[i as usize];
                    (to != u32::MAX).then_some((pos, to))
                }
            })
            .collect();
        let sources = order
            .key
            .sources
            .iter()
            .zip(&now.sources)
            .zip(moved)
            .map(|((was, is), moved)| match moved {
                None => *was,
                Some(m) => SourceKey {
                    len: m[..was.len].iter().filter(|&&to| to != u32::MAX).count(),
                    ..*is
                },
            })
            .collect();
        let narrowed = RowOrder {
            key: RowOrderKey {
                sort: order.key.sort,
                sources,
            },
            rows,
        };
        *self.row_order.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(narrowed));
        self.view_changed_by_work = true;
    }

    /// Shows a finished order. A merge moves the scroll position by the rows
    /// that came in above the row it holds on to (see [`Self::anchor_row`]).
    fn install(&mut self, shown: &RowOrder, made: Made) {
        if !made.placed.is_empty()
            && let Some(at) = self.anchor_row(shown)
        {
            let above = made
                .placed
                .iter()
                .filter(|&&(pos, i, place)| {
                    place as usize <= at && i as usize >= self.sources[pos as usize].unshifted
                })
                .count();
            self.scroll_top += above;
            self.new_above += above as u64;
        }
        // what the selection comes to counts the rows: new ones may be selected
        let selection_grows = !self.selection.keys.is_empty()
            || !self.selection.carried.is_empty()
            || self.selection.all.as_ref().is_some_and(|all| {
                all.lens
                    .iter()
                    .zip(&shown.key.sources)
                    .any(|(&n, s)| n > s.len)
            });
        // new rows count as a batch's do: a few named Hits at once, many when the stream
        // ends (counting them is a pass over all the rows)
        let count_now = selection_grows
            && (self.selection.named() <= super::FEW_SELECTED
                || !self.sources.iter().any(|s| s.streaming));
        if made.resorted || count_now {
            self.selection_gen += 1;
        }
        if count_now {
            self.order_changed_selection = true;
        }
        // a linked Hit may have a row now
        if let Some(awaited) = &mut self.awaited {
            awaited.checked_revision = None;
        }
        self.view_changed_by_work = true;
        *self.row_order.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(made.order));
    }

    /// The row whose place on screen stays when rows come in above it: the
    /// Hit last clicked if it is selected and in view, else the topmost
    /// selected row in view, else the top row.
    pub(super) fn anchor_row(&self, order: &RowOrder) -> Option<usize> {
        let visible = self.scroll_top..self.scroll_top + self.visible_rows;
        let selected = self
            .range_anchor
            .as_ref()
            .filter(|k| self.is_selected(k))
            .and_then(|k| self.row_position(order, k))
            .filter(|i| visible.contains(i))
            .or_else(|| {
                visible
                    .clone()
                    .take_while(|&at| at < order.rows.len())
                    .find(|&at| {
                        let (pos, i) = order.rows[at];
                        self.is_selected_hit(pos as usize, i as usize)
                    })
            });
        selected.or_else(|| (self.scroll_top < order.rows.len()).then_some(self.scroll_top))
    }

    /// Whether the last event's slice of work changed what the view shows (an order, a narrowing
    /// or the selection's facts were finished). A host may skip drawing after a
    /// [`WorkTick`](super::SearchWindowEvent::WorkTick) that did not: nothing else changes in one.
    pub fn work_changed_view(&self) -> bool {
        self.view_changed_by_work
    }

    /// Whether work is waiting for a [`WorkTick`](super::SearchWindowEvent::WorkTick).
    pub fn has_pending_work(&self) -> bool {
        self.order_job.is_some()
            || self.facts_pending()
            || !self.narrowing.is_empty()
            || !self.discarded.is_empty()
            || self.row_order().key != self.order_key()
    }
}

/// `order` without the rows of Hits no longer held or Sources no longer
/// checked, its Sources at their positions in `key`: still sorted, and the
/// same order when nothing changed.
fn kept_of(order: Arc<RowOrder>, key: &RowOrderKey) -> Arc<RowOrder> {
    // where each of the order's Sources is now, if its Hits there are the ones it holds
    let moved: Vec<Option<u32>> = order
        .key
        .sources
        .iter()
        .map(|s| {
            let now = key.sources.iter().position(|k| k.serial == s.serial)?;
            let k = &key.sources[now];
            (s.len == 0 || (k.epoch == s.epoch && k.checked && s.checked && k.len >= s.len))
                .then_some(now as u32)
        })
        .collect();
    let same_places = order.key.sources.len() == key.sources.len()
        && moved
            .iter()
            .enumerate()
            .all(|(pos, now)| *now == Some(pos as u32));
    let same_sources = same_places
        && order
            .key
            .sources
            .iter()
            .zip(&key.sources)
            .all(|(s, k)| s.epoch == k.epoch && s.checked == k.checked);
    if same_sources {
        return order;
    }
    let rows = order
        .rows
        .iter()
        .filter_map(|&(pos, i)| {
            let now = moved[pos as usize]?;
            Some((now, i))
        })
        .collect();
    let sources = key
        .sources
        .iter()
        .map(|k| {
            let len = order
                .key
                .sources
                .iter()
                .zip(&moved)
                .find(|(s, now)| s.serial == k.serial && now.is_some())
                .map_or(0, |(s, _)| s.len);
            SourceKey { len, ..*k }
        })
        .collect();
    Arc::new(RowOrder {
        key: RowOrderKey {
            sort: order.key.sort,
            sources,
        },
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_merge_sort_sorts_whatever_the_budget() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for n in [0usize, 1, 2, 5, 23, 24, 25, 48, 49, 100, 1000, 4099] {
            let values: Vec<u32> = (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed % 50) as u32
                })
                .collect();
            for slice in [1u64, 7, 100, u64::MAX] {
                let mut sorter = MergeSort::new(n);
                let less_eq = |a: u32, b: u32| (values[a as usize], a) <= (values[b as usize], b);
                let mut rounds = 0;
                loop {
                    let mut budget = Budget {
                        left: slice,
                        clock: None,
                        since_look: 0,
                    };
                    if sorter.run(&mut budget, less_eq) {
                        break;
                    }
                    rounds += 1;
                    assert!(rounds < 10_000_000);
                }
                let got: Vec<(u32, u32)> = sorter
                    .src
                    .iter()
                    .map(|&p| (values[p as usize], p))
                    .collect();
                let mut want = got.clone();
                want.sort();
                assert_eq!(got, want, "n {n}, slice {slice}");
                assert_eq!(got.len(), n);
            }
        }
    }
}
