//! The rows of the result list the window holds: a stretch of all of them, around the scroll
//! position (`SearchWindow::view_window`), with where it starts and how many rows there are in all.
//! The one place that maps a row's number among all the rows to the held rows, so that nothing
//! else indexes the held rows by absolute position.

use locate64_core::search_window::{HitKey, Row};
use std::ops::Range;

/// A stretch of the result list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowWindow {
    start: usize,
    total: usize,
    rows: Vec<Row>,
}

/// What a model of the rows tells Slint when the window it holds changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Rows now past the old end.
    pub added: Range<usize>,
    /// Rows that were past the new end.
    pub removed: Range<usize>,
    /// Rows that are in both lists and show something else now, in order.
    pub changed: Vec<usize>,
}

impl RowWindow {
    /// The `rows` that start at row `start` of `total` rows.
    pub fn new(start: usize, total: usize, rows: Vec<Row>) -> RowWindow {
        RowWindow { start, total, rows }
    }

    /// How many rows there are in all, held or not.
    pub fn total(&self) -> usize {
        self.total
    }

    /// The numbers of the rows that are held.
    pub fn held(&self) -> Range<usize> {
        self.start..self.start + self.rows.len()
    }

    /// Row `at` among all the rows, when it is held.
    pub fn get(&self, at: usize) -> Option<&Row> {
        self.rows.get(at.checked_sub(self.start)?)
    }

    /// The held rows among the rows `range` numbers.
    pub fn within(&self, range: Range<usize>) -> &[Row] {
        let held = self.held();
        let (from, to) = (range.start.max(held.start), range.end.min(held.end));
        if from >= to {
            return &[];
        }
        &self.rows[from - self.start..to - self.start]
    }

    /// The number of the first held row `matches`.
    pub fn position_of(&self, matches: impl Fn(&Row) -> bool) -> Option<usize> {
        Some(self.start + self.rows.iter().position(matches)?)
    }

    /// What goes from this window to `new`: the rows of either that differ, as shown (the
    /// focus moving from `old_focus` to `new_focus` changes the rows of those Hits).
    pub fn changes(
        &self,
        new: &RowWindow,
        old_focus: Option<&HitKey>,
        new_focus: Option<&HitKey>,
    ) -> Changes {
        let common = self.total.min(new.total);
        let focus_moved = old_focus != new_focus;
        let focus_changed = |row: &Row| {
            focus_moved && {
                let key = row.key();
                Some(&key) == old_focus || Some(&key) == new_focus
            }
        };
        // Only rows held by either window can differ (the rest are unknown to both, and the gap
        // between two far-apart windows is not walked): the old range, then the new one's rows
        // that the old one did not hold.
        let (a, b) = (self.held(), new.held());
        let mut at: Vec<usize> = a
            .clone()
            .chain(b.filter(|at| !a.contains(at)))
            .filter(|at| *at < common)
            .filter(|at| {
                let (old, now) = (self.get(*at), new.get(*at));
                old != now || now.is_some_and(focus_changed)
            })
            .collect();
        at.sort_unstable();
        let (added, removed) = (common..new.total, common..self.total);
        let none = 0..0;
        Changes {
            added: if added.is_empty() {
                none.clone()
            } else {
                added
            },
            removed: if removed.is_empty() { none } else { removed },
            changed: at,
        }
    }
}

/// Rows added at once that make a model say "everything changed" when the view was at the old
/// end of the list: told one by one, Slint's list makes a widget for each (a screen holds far
/// fewer, so a batch of a stream can only be that many rows below the view's end).
pub const ADDED_AT_ONCE: usize = 100;

impl Changes {
    /// Whether these changes are told to Slint as a reset: many rows were added where the view
    /// is (`near_end`: the held rows reached the old end of the list), and the view stays where
    /// it is, so a reset keeps the scroll position and builds only the rows in view.
    pub fn is_reset(&self, near_end: bool) -> bool {
        near_end && self.added.len() > ADDED_AT_ONCE
    }

    /// Tells `notify` what changed. `near_end`: the held rows reached the old end of the list.
    /// `true` when anything changed.
    pub fn notify(&self, notify: &slint::ModelNotify, near_end: bool) -> bool {
        if self.is_reset(near_end) {
            notify.reset();
            return true;
        }
        if !self.removed.is_empty() {
            notify.row_removed(self.removed.start, self.removed.len());
        }
        if !self.added.is_empty() {
            notify.row_added(self.added.start, self.added.len());
        }
        for at in &self.changed {
            notify.row_changed(*at);
        }
        !self.removed.is_empty() || !self.added.is_empty() || !self.changed.is_empty()
    }

    /// The same changes for a grid of `columns` tiles to a row, from `old_total` rows to
    /// `new_total` rows in all.
    pub fn in_grid_rows(self, columns: usize, old_total: usize, new_total: usize) -> Changes {
        let columns = columns.max(1);
        let (old_rows, new_rows) = (old_total.div_ceil(columns), new_total.div_ceil(columns));
        let common = old_rows.min(new_rows);
        let mut changed: Vec<usize> = self
            .changed
            .iter()
            .map(|at| at / columns)
            .filter(|row| *row < common)
            .collect();
        // a last grid row that gains or loses tiles shows other tiles
        if old_total != new_total && common > 0 {
            changed.push(common - 1);
        }
        changed.sort_unstable();
        changed.dedup();
        let range = |from: usize, to: usize| if from < to { from..to } else { 0..0 };
        Changes {
            added: range(common, new_rows),
            removed: range(common, old_rows),
            changed,
        }
    }
}
