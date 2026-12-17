//! Narrowing a complete result on the client, without a Server search.
//!
//! A Query that ANDs more terms onto the Query that produced the held Hits is
//! answered by filtering them, when the added terms are columns, extension or
//! path conditions: those the engine can evaluate on a Hit with exactly the
//! answer, rank and highlights a Server search would give. Directory Hits are
//! filtered by the Folder sizes they already carry.

use super::{SearchWindow, SourceState};
use crate::hit::Hit;
use crate::query::{Expr, ModifierValue, Query};
use crate::search::{HitMatcher, scopes_to_dirs};
use crate::zone::QueryZone;

/// A Query as typed, with its parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchedQuery {
    text: String,
    parsed: Query,
}

impl SearchedQuery {
    fn operands(&self) -> Vec<(&str, &Expr)> {
        let slice = |e: &Expr| self.text.get(e.range()).unwrap_or("");
        match self.parsed.expr() {
            None => Vec::new(),
            Some(Expr::And { operands, .. }) => operands.iter().map(|e| (slice(e), e)).collect(),
            Some(e) => vec![(slice(e), e)],
        }
    }
}

/// Which Query a Source's held Hits answer. Everything that moves it lives
/// here, so a stale answer is never mistaken for a narrowable one.
#[derive(Default)]
pub(super) struct NarrowState {
    /// The Query of the search now running (or last finished).
    searching: Option<SearchedQuery>,
    /// The Query the held Hits are the finished, current answer to; `None`
    /// while they are partial, abandoned or of a replaced Index version.
    held: Option<SearchedQuery>,
    /// Generation in which the held Hits were narrowed without a search.
    pub(super) narrowed_in: Option<u64>,
}

impl NarrowState {
    /// A search for `query` starts.
    pub(super) fn start_search(&mut self, query: SearchedQuery) {
        self.searching = Some(query);
    }

    /// The held Hits are no longer known to answer any Query.
    pub(super) fn forget(&mut self) {
        self.held = None;
        self.narrowed_in = None;
    }

    /// The running search finished. Its Hits become narrowable unless a
    /// refresh is pending: they are then of an Index version, or a fallback
    /// Source, that is about to be searched again.
    pub(super) fn settle_answer(&mut self, refresh_pending: bool) {
        let finished = self.searching.take();
        self.held = finished.filter(|_| !refresh_pending);
    }
}

/// The terms a narrowing Query adds to its predecessor, decided by the
/// engine's own evaluation so client and Server cannot disagree.
pub(super) struct NarrowingFilter {
    added: Vec<Expr>,
    matcher: HitMatcher,
    /// The new Query's `size:` matches directories by Folder size.
    dir_scope: bool,
}

impl NarrowingFilter {
    fn keeps(&self, hit: &Hit) -> bool {
        self.added
            .iter()
            .all(|e| self.matcher.matches(e, hit, self.dir_scope))
    }
}

/// What `new` adds to `old`, when every Hit of `new` is among the Hits of
/// `old` and the added terms can be decided from the held Hits alone (see
/// `HitMatcher`); otherwise `None`.
/// Terms are compared by their text, so only an AND of the old terms with
/// more qualifies: a removed term, an `OR` or a regrouped term does not.
fn narrowing_filter(
    old: &SearchedQuery,
    new: &SearchedQuery,
    zone: &QueryZone,
) -> Option<NarrowingFilter> {
    let old_expr = old.parsed.expr()?;
    let new_expr = new.parsed.expr()?;
    if old.parsed.is_case_sensitive() != new.parsed.is_case_sensitive()
        || old.parsed.is_fold_off() != new.parsed.is_fold_off()
    {
        return None;
    }
    let new_ops = new.operands();
    let mut remaining: Vec<&(&str, &Expr)> = new_ops.iter().collect();
    for (text, _) in old.operands() {
        let at = remaining.iter().position(|(t, _)| *t == text)?;
        remaining.remove(at);
    }
    if remaining.is_empty() {
        // The same Query again (a refresh after an Index update): search.
        return None;
    }
    let dir_scope = scopes_to_dirs(new_expr);
    let added: Vec<&Expr> = remaining.into_iter().map(|(_, e)| *e).collect();
    let matcher = HitMatcher::new(&new.parsed, &added, zone.clone())?;
    let (mut has_size, mut has_relative_date) = (false, false);
    old_expr.for_each_modifier(&mut |m| match m.parsed() {
        ModifierValue::Size(_) => has_size = true,
        ModifierValue::Modified(r) | ModifierValue::Created(r) => {
            has_relative_date |= r.is_relative();
        }
        _ => {}
    });
    if has_relative_date {
        // The old Hits were chosen against an earlier "now".
        return None;
    }
    if has_size && dir_scope != scopes_to_dirs(old_expr) {
        // `size:` changes meaning (files only, or by Folder size), so old
        // Hits that were filtered by it cannot stand in for the new one.
        return None;
    }
    Some(NarrowingFilter {
        added: added.into_iter().cloned().collect(),
        matcher,
        dir_scope,
    })
}

impl SourceState {
    /// Whether it holds a complete result that may yet be narrowed: every Hit
    /// the search reported was received, and none is still arriving.
    fn can_narrow(&self) -> bool {
        self.narrow.held.is_some()
            && !self.capped
            && !self.incomplete
            && !self.streaming
            && !self.is_searching()
            && self.hits.len() as u64 == self.total
    }
}

impl SearchWindow {
    /// The current Query.
    pub(super) fn searched_query(&self) -> SearchedQuery {
        SearchedQuery {
            text: self.query.clone(),
            parsed: self.parsed.clone(),
        }
    }

    /// Whether the Source's Hits already answer the current Query, narrowing
    /// them first if they can be; otherwise records that a search for the
    /// current Query is starting. Narrowing covers every checked Source whose
    /// held Hits narrow to the current Query in one pass; the others are
    /// cleared and searched when their turn comes.
    pub(super) fn narrowed_or_start_search(&mut self, pos: usize) -> bool {
        if self.sources[pos].narrow.narrowed_in != Some(self.generation) {
            self.narrow_sources();
        }
        if self.sources[pos].narrow.narrowed_in == Some(self.generation) {
            return true;
        }
        let searched = self.searched_query();
        self.sources[pos].narrow.start_search(searched);
        false
    }

    fn narrow_sources(&mut self) {
        let current = self.searched_query();
        let filters: Vec<Option<NarrowingFilter>> = self
            .sources
            .iter()
            .map(|s| {
                let held = s
                    .narrow
                    .held
                    .as_ref()
                    .filter(|_| s.checked && s.can_narrow())?;
                narrowing_filter(held, &current, &self.query_zone)
            })
            .collect();
        if filters.iter().all(Option::is_none) {
            return;
        }
        for (pos, filter) in filters.into_iter().enumerate() {
            let Some(filter) = filter else { continue };
            let state = &mut self.sources[pos];
            state.narrow.held = Some(current.clone());
            state.narrow.narrowed_in = Some(self.generation);
            // The Hits are filtered a slice at a time (see `order`); until then the
            // rows are those of the Query before, as while a search runs.
            let (serial, epoch) = (state.serial, state.hits_epoch);
            let generation = self.generation;
            match self
                .narrowing
                .iter_mut()
                .find(|p| p.serial == serial && p.epoch == epoch)
            {
                // narrowed again before the last was done: both filters, from the start
                Some(pass) => {
                    pass.filters.push(filter);
                    pass.next = 0;
                    pass.kept.clear();
                    pass.generation = generation;
                }
                None => {
                    self.narrowing.retain(|p| p.serial != serial);
                    self.narrowing.push(NarrowPass {
                        serial,
                        epoch,
                        generation,
                        filters: vec![filter],
                        next: 0,
                        kept: Vec::new(),
                    });
                }
            }
        }
        self.adopt_generation();
    }

    /// Filters held Hits for the narrowings under way, as far as `budget`
    /// goes; a Source whose Hits are all filtered shows the narrowed rows.
    /// Whether all are done.
    pub(super) fn narrow_on(&mut self, budget: &mut super::order::Budget) -> bool {
        // a Source cleared or replaced since has nothing to narrow
        let sources = &self.sources;
        self.narrowing.retain(|p| {
            sources
                .iter()
                .any(|s| s.serial == p.serial && s.hits_epoch == p.epoch)
        });
        while let Some(pass) = self.narrowing.first_mut() {
            let Some(state) = self.sources.iter().find(|s| s.serial == pass.serial) else {
                return true; // (kept above)
            };
            let hits = &state.hits;
            while pass.next < hits.len() {
                if budget.spent() {
                    return false;
                }
                budget.spend(pass.filters.len() as u64);
                if pass.filters.iter().all(|f| f.keeps(&hits[pass.next])) {
                    pass.kept.push(pass.next as u32);
                }
                pass.next += 1;
            }
            let pass = self.narrowing.remove(0);
            self.narrowed(pass);
        }
        true
    }

    /// Shows the Hits `pass` kept, and their rows in the order shown (still sorted).
    fn narrowed(&mut self, pass: NarrowPass) {
        let order = self.row_order();
        let Some(pos) = self.sources.iter().position(|s| s.serial == pass.serial) else {
            return;
        };
        let mut now = vec![u32::MAX; self.sources[pos].hits.len()];
        for (new, &old) in pass.kept.iter().enumerate() {
            now[old as usize] = new as u32;
        }
        // Select all names Hits by index: those kept of the first `n` are the first now
        if let Some(all) = &mut self.selection.all
            && let Some(n) = all.lens.get_mut(pos)
        {
            *n = pass.kept.partition_point(|&i| (i as usize) < *n);
        }
        let state = &mut self.sources[pos];
        state.hits.keep_only(&pass.kept);
        state.hits_epoch += 1;
        state.unshifted = state.hits.len();
        state.total = state.hits.len() as u64;
        let any_hits = !state.hits.is_empty();
        let mut moved: Vec<Option<Vec<u32>>> = vec![None; self.sources.len()];
        moved[pos] = Some(now);
        self.install_narrowed(&order, &moved);
        self.hits_replaced();
        if pass.generation == self.generation {
            self.note_hits(any_hits);
        }
    }
}

/// A narrowing under way: the Hits of a Source (by its serial, as they were
/// at `epoch`) filtered up to `next`.
pub(super) struct NarrowPass {
    serial: u64,
    epoch: u64,
    generation: u64,
    filters: Vec<NarrowingFilter>,
    next: usize,
    kept: Vec<u32>,
}
