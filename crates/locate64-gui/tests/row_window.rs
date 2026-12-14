//! The rows the desktop holds of a result list too long to hold whole (native-ui-overhaul/19):
//! absolute row numbers map to the held rows, and a new window tells Slint only what changed.

use locate64_core::search_window::{
    HitKey, Platform, Row, SearchWindow, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Entry, EntryKind, Index, IndexBuilder, Query};
use locate64_gui::row_window::RowWindow;

/// The rows of `n` files `f-0000`... in name order.
fn rows(n: usize) -> Vec<Row> {
    let mut builder = IndexBuilder::new();
    builder.add(Entry {
        published_path: "/d".into(),
        kind: EntryKind::Dir,
        size: 0,
        mtime: 1,
        btime: None,
        flags: Default::default(),
    });
    for i in 0..n {
        builder.add(Entry {
            published_path: format!("/d/f-{i:04}"),
            kind: EntryKind::File,
            size: 1,
            mtime: 1,
            btime: None,
            flags: Default::default(),
        });
    }
    let index: Index = Index::load(builder.build().unwrap()).unwrap();
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: index.search(&Query::parse("f-").unwrap()),
        capped: false,
    });
    w.view().rows
}

fn window(all: &[Row], held: std::ops::Range<usize>, total: usize) -> RowWindow {
    RowWindow::new(held.start, total, all[held].to_vec())
}

fn key(all: &[Row], at: usize) -> HitKey {
    all[at].key()
}

#[test]
fn absolute_row_numbers_find_the_held_rows() {
    let all = rows(50);
    let w = window(&all, 10..20, 1_000_000);
    assert_eq!(w.total(), 1_000_000);
    assert_eq!(w.held(), 10..20);
    assert_eq!(w.get(9), None);
    assert_eq!(w.get(10), Some(&all[10]));
    assert_eq!(w.get(19), Some(&all[19]));
    assert_eq!(w.get(20), None);
    assert_eq!(w.within(5..12), &all[10..12]);
    assert_eq!(w.within(18..400), &all[18..20]);
    assert!(w.within(30..40).is_empty());
    assert_eq!(w.position_of(|r| r.key() == key(&all, 15)), Some(15));
    assert_eq!(w.position_of(|r| r.key() == key(&all, 30)), None);
}

#[test]
fn rows_added_at_the_end_tell_only_the_rows_that_are_new() {
    let all = rows(50);
    let before = window(&all, 0..20, 20);
    let after = window(&all, 0..30, 30);
    let changes = before.changes(&after, None, None);
    assert_eq!((changes.added, changes.removed), (20..30, 0..0));
    assert!(changes.changed.is_empty());
}

#[test]
fn a_window_that_moves_tells_the_rows_that_now_hold_other_rows() {
    let all = rows(50);
    let before = window(&all, 0..20, 50);
    let after = window(&all, 10..30, 50);
    let changes = before.changes(&after, None, None);
    assert_eq!((changes.added, changes.removed), (0..0, 0..0));
    // 0..10 left the window, 20..30 came in; 10..20 are the same rows
    let mut expected: Vec<usize> = (0..10).chain(20..30).collect();
    expected.sort_unstable();
    assert_eq!(changes.changed, expected);
}

#[test]
fn hits_inserted_above_change_the_rows_below_them_in_the_window() {
    let all = rows(50);
    let before = window(&all, 0..5, 5);
    // a row was put in at 2 (what was at 2.. moves down by one)
    let mut inserted: Vec<Row> = all[0..5].to_vec();
    inserted.insert(2, all[40].clone());
    let after = RowWindow::new(0, 6, inserted);
    let changes = before.changes(&after, None, None);
    assert_eq!(changes.added, 5..6);
    assert_eq!(changes.changed, [2, 3, 4]);
}

#[test]
fn rows_removed_from_the_end_are_told_as_removed() {
    let all = rows(50);
    let before = window(&all, 0..20, 20);
    let after = window(&all, 0..8, 8);
    let changes = before.changes(&after, None, None);
    assert_eq!(changes.removed, 8..20);
    assert!(changes.changed.is_empty());
}

#[test]
fn the_focus_moving_changes_the_two_rows_it_leaves_and_reaches() {
    let all = rows(50);
    let same = window(&all, 0..20, 20);
    let (old, new) = (key(&all, 3), key(&all, 7));
    let changes = same.changes(&window(&all, 0..20, 20), Some(&old), Some(&new));
    assert_eq!(changes.changed, [3, 7]);
    // a focus outside the window is nothing to tell
    let far = key(&all, 40);
    let changes = same.changes(&window(&all, 0..20, 20), Some(&old), Some(&far));
    assert_eq!(changes.changed, [3]);
    // an unmoved focus is nothing to tell
    let changes = same.changes(&window(&all, 0..20, 20), Some(&old), Some(&old));
    assert!(changes.changed.is_empty());
}

#[test]
fn a_selection_change_is_a_change_of_the_row() {
    let all = rows(10);
    let before = window(&all, 0..10, 10);
    let mut selected = all.clone();
    selected[4].selected = true;
    let after = window(&selected, 0..10, 10);
    assert_eq!(before.changes(&after, None, None).changed, [4]);
}

#[test]
fn changes_for_a_grid_are_the_grid_rows_of_the_tiles() {
    let all = rows(50);
    let before = window(&all, 0..20, 20);
    let after = window(&all, 0..30, 30);
    // 4 tiles to a grid row: 5 grid rows become 8; the 5th was full
    let grid = before.changes(&after, None, None).in_grid_rows(4, 20, 30);
    assert_eq!((grid.added, grid.removed), (5..8, 0..0));
    assert_eq!(grid.changed, [4]);
    // 22 tiles: the last grid row (2 tiles) gains
    let after = window(&all, 0..23, 23);
    let grid = before.changes(&after, None, None).in_grid_rows(4, 20, 23);
    assert_eq!((grid.added, grid.removed), (5..6, 0..0));
}

#[test]
fn a_jump_across_a_million_rows_tells_only_the_rows_of_the_two_windows() {
    let all = rows(20);
    let top = RowWindow::new(0, 1_000_000, all.clone());
    let bottom = RowWindow::new(999_980, 1_000_000, all);
    let jumped = top.changes(&bottom, None, None);
    let expected: Vec<usize> = (0..20).chain(999_980..1_000_000).collect();
    assert_eq!(jumped.changed, expected);
    assert_eq!((jumped.added, jumped.removed), (0..0, 0..0));
    // and back, in order
    assert_eq!(bottom.changes(&top, None, None).changed, expected);
    // the same window again: nothing
    assert!(top.changes(&top.clone(), None, None).changed.is_empty());
}

#[test]
fn many_rows_added_where_the_view_is_are_told_as_a_reset_and_other_changes_one_by_one() {
    use locate64_gui::row_window::{ADDED_AT_ONCE, Changes};
    let many = Changes {
        added: 5_000..5_000 + 2 * ADDED_AT_ONCE,
        ..Changes::default()
    };
    assert!(many.is_reset(true));
    // the view is far from the end: the rows below it are not built either way
    assert!(!many.is_reset(false));
    let few = Changes {
        added: 5_000..5_010,
        changed: vec![4_999],
        ..Changes::default()
    };
    assert!(!few.is_reset(true));
    let notify = slint::ModelNotify::default();
    assert!(few.notify(&notify, true));
    assert!(!Changes::default().notify(&notify, true));
}
