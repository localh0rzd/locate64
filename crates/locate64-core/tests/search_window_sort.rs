use crate::common;
use common::*;
use locate64_core::Index;
use locate64_core::Query;
use locate64_core::search_window::{
    Column, Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source,
    SourceId, compare_hits_by,
};
use locate64_core::{Direction, Order, SortKey};

fn fixture() -> Index {
    index_of([
        dir("/d", 1),
        file("/d/report", 50, 10),
        file("/d/Report.txt", 1, 20),
        file("/d/reports.txt", 9, 20),
        file("/d/a-report-b.txt", 5, 30),
    ])
}

fn home() -> SourceId {
    SourceId::new("home")
}

fn window_with(index: &Index, query: &str, capped: bool) -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged(query.into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: index.search(&Query::parse(query).unwrap()),
        capped,
    });
    w.drain_commands(); // the History pause timer
    w
}

fn names(w: &SearchWindow) -> Vec<String> {
    w.view()
        .rows
        .iter()
        .map(|r| r.hit.name().to_string())
        .collect()
}

#[test]
fn default_view_is_ranked_with_default_columns() {
    let w = window_with(&fixture(), "report", false);
    let v = w.view();
    assert_eq!(v.sort, Order::Ranked);
    assert_eq!(
        v.columns,
        [Column::Name, Column::Path, Column::Size, Column::Modified]
    );
    assert_eq!(
        names(&w),
        ["report", "Report.txt", "reports.txt", "a-report-b.txt"]
    );
}

#[test]
fn clicking_a_column_sorts_ascending_then_descending() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Size, Direction::Ascending)
    );
    assert_eq!(
        names(&w),
        ["Report.txt", "a-report-b.txt", "reports.txt", "report"]
    );
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Size, Direction::Descending)
    );
    assert_eq!(
        names(&w),
        ["report", "reports.txt", "a-report-b.txt", "Report.txt"]
    );
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Size, Direction::Ascending)
    );
}

#[test]
fn clicking_another_column_starts_ascending_again() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::ColumnClicked(Column::Modified));
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Modified, Direction::Ascending)
    );
}

#[test]
fn sort_reset_returns_to_ranked_order() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::SortReset);
    assert_eq!(w.view().sort, Order::Ranked);
    assert_eq!(
        names(&w),
        ["report", "Report.txt", "reports.txt", "a-report-b.txt"]
    );
}

#[test]
fn equal_keys_keep_path_order_in_either_direction() {
    let mut w = window_with(&fixture(), "report", false);
    // Report.txt and reports.txt share mtime 20.
    w.send(Ev::ColumnClicked(Column::Modified));
    assert_eq!(
        names(&w),
        ["report", "Report.txt", "reports.txt", "a-report-b.txt"]
    );
    w.send(Ev::ColumnClicked(Column::Modified));
    assert_eq!(
        names(&w),
        ["a-report-b.txt", "Report.txt", "reports.txt", "report"]
    );
}

#[test]
fn size_sort_interleaves_folders_at_folder_size_with_files() {
    let index = index_of([
        dir("/d", 1),
        dir("/d/r-dir", 2),
        file("/d/r-dir/x", 30, 3),
        file("/d/r-small", 5, 4),
        file("/d/r-big", 100, 5),
    ]);
    let mut w = window_with(&index, "r-", false);
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(names(&w), ["r-small", "r-dir", "r-big"]);
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(names(&w), ["r-big", "r-dir", "r-small"]);
}

#[test]
fn sort_survives_a_new_search_and_unsortable_columns_are_ignored() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnAdded(Column::Flags));
    w.send(Ev::ColumnClicked(Column::Flags));
    assert_eq!(w.view().sort, Order::Ranked);
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::QueryChanged("reports".into()));
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Size, Direction::Ascending)
    );
}

#[test]
fn optional_columns_can_be_added_and_removed() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnAdded(Column::Ext));
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnAdded(Column::Ext)); // already shown
    assert_eq!(
        w.view().columns,
        [
            Column::Name,
            Column::Path,
            Column::Size,
            Column::Modified,
            Column::Ext,
            Column::Created
        ]
    );
    w.send(Ev::ColumnRemoved(Column::Ext));
    w.send(Ev::ColumnRemoved(Column::Name)); // default columns stay
    assert_eq!(
        w.view().columns,
        [
            Column::Name,
            Column::Path,
            Column::Size,
            Column::Modified,
            Column::Created
        ]
    );
}

#[test]
fn removing_the_sorted_column_resets_to_ranked_order() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnClicked(Column::Created));
    w.send(Ev::ColumnRemoved(Column::Created));
    assert_eq!(w.view().sort, Order::Ranked);
}

fn local_order(cmds: &[Cmd]) -> Vec<(u64, Order)> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::RunLocalSearch {
                generation, order, ..
            } => Some((*generation, *order)),
            _ => None,
        })
        .collect()
}

#[test]
fn sorting_a_capped_result_searches_again_in_the_new_order() {
    let mut w = window_with(&fixture(), "report", true);
    let by_size = Order::By(SortKey::Size, Direction::Ascending);
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(local_order(&w.drain_commands()), [(2, by_size)]);
    // The previous rows stay until the new search answers; the status is pending.
    assert!(!w.view().rows.is_empty());
    assert!(w.view().status.is_none());
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(
        local_order(&w.drain_commands()),
        [(3, Order::By(SortKey::Size, Direction::Descending))]
    );
    w.send(Ev::SortReset);
    assert_eq!(local_order(&w.drain_commands()), [(4, Order::Ranked)]);
    w.send(Ev::SortReset);
    assert!(w.drain_commands().is_empty(), "no change, no search");
}

#[test]
fn removing_the_sorted_column_of_a_capped_result_searches_again_in_ranked_order() {
    let mut w = window_with(&fixture(), "report", true);
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnClicked(Column::Created));
    w.drain_commands();
    w.send(Ev::ColumnRemoved(Column::Created));
    assert_eq!(local_order(&w.drain_commands()), [(3, Order::Ranked)]);
}

#[test]
fn sorting_a_complete_result_does_not_search_again() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: None,
    });
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::SortReset);
    // Only view-settings persistence (search-window/13), no search.
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 2, "{cmds:?}");
    assert!(
        cmds.iter()
            .all(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );
}

#[test]
fn searches_started_after_a_sort_carry_its_order() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnClicked(Column::Modified));
    w.send(Ev::QueryChanged("reports".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    assert_eq!(
        local_order(&w.drain_commands()),
        [(2, Order::By(SortKey::Modified, Direction::Ascending))]
    );
}

#[test]
fn a_capped_server_result_is_searched_again_with_the_new_order_and_the_old_search_cancelled() {
    let mut w = SearchWindow::new(
        vec![Source::server("media@srv", "srv", "media")],
        Platform::default(),
    );
    let srv = SourceId::new("media@srv");
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: srv.clone(),
        offset: 0,
        hits: fixture().search(&Query::parse("report").unwrap()),
        total: 4,
        capped: true,
    });
    // Still streaming pages of generation 1 when the user clicks.
    w.send(Ev::ColumnClicked(Column::Size));
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::CancelServerSearch {
        generation: 1,
        source: srv.clone()
    }));
    assert!(cmds.contains(&Cmd::StartServerSearch {
        generation: 2,
        source: srv,
        query: "report".into(),
        order: Order::By(SortKey::Size, Direction::Ascending),
        time_zone: None,
    }));
}

#[test]
fn clicking_a_hidden_column_does_nothing() {
    let mut w = window_with(&fixture(), "report", false);
    w.send(Ev::ColumnClicked(Column::Created));
    assert_eq!(w.view().sort, Order::Ranked);
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnClicked(Column::Created));
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Created, Direction::Ascending)
    );
}

#[test]
fn columns_tell_the_ui_whether_they_sort_and_whether_they_can_be_removed() {
    assert_eq!(Column::Size.sort_key(), Some(SortKey::Size));
    assert_eq!(Column::Ext.sort_key(), None);
    assert_eq!(Column::Type.sort_key(), None);
    assert_eq!(Column::Flags.sort_key(), None);
    assert!(Column::Name.is_default());
    assert!(!Column::Created.is_default());
}

#[test]
fn the_sort_comparator_is_exposed_for_reuse() {
    let hits = fixture().search(&Query::parse("report").unwrap());
    let mut hits = hits;
    let order = Order::By(SortKey::Size, Direction::Descending);
    hits.sort_by(|a, b| compare_hits_by(order, a, b));
    let sizes: Vec<_> = hits.iter().map(|h| h.size()).collect();
    assert_eq!(sizes, [Some(50), Some(9), Some(5), Some(1)]);
}

#[test]
fn equal_keys_across_sources_keep_source_order() {
    let a = index_of([dir("/d", 1), file("/d/same", 5, 1)]);
    let b = index_of([dir("/d", 1), file("/d/same", 5, 1)]);
    let mut w = SearchWindow::new(
        vec![Source::local("a"), Source::local("b")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("same".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    // Answers arrive in reverse source order.
    for (id, index) in [("b", &b), ("a", &a)] {
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: SourceId::new(id),
            hits: index.search(&Query::parse("same").unwrap()),
            capped: false,
        });
    }
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::ColumnClicked(Column::Size));
    let sources: Vec<_> = w
        .view()
        .rows
        .iter()
        .map(|r| r.source.as_str().to_string())
        .collect();
    assert_eq!(sources, ["a", "b"]);
}

#[test]
fn sorting_while_a_local_search_is_in_flight_searches_again_in_the_new_order() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(
        local_order(&w.drain_commands()),
        [(2, Order::By(SortKey::Size, Direction::Ascending))]
    );
}

#[test]
fn sorting_while_a_server_search_is_in_flight_cancels_it_and_searches_again() {
    let mut w = SearchWindow::new(
        vec![Source::server("media@srv", "srv", "media")],
        Platform::default(),
    );
    let srv = SourceId::new("media@srv");
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Size));
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::CancelServerSearch {
        generation: 1,
        source: srv.clone()
    }));
    assert!(cmds.contains(&Cmd::StartServerSearch {
        generation: 2,
        source: srv,
        query: "report".into(),
        order: Order::By(SortKey::Size, Direction::Ascending),
        time_zone: None,
    }));
}

#[test]
fn sort_keys_and_directions_have_wire_names() {
    assert_eq!(SortKey::Name.wire_name(), "name");
    assert_eq!(SortKey::Path.wire_name(), "path");
    assert_eq!(SortKey::Size.wire_name(), "size");
    assert_eq!(SortKey::Modified.wire_name(), "modified");
    assert_eq!(SortKey::Created.wire_name(), "created");
    assert_eq!(Direction::Ascending.wire_name(), "asc");
    assert_eq!(Direction::Descending.wire_name(), "desc");
}

fn mixed_hits() -> Vec<locate64_core::Hit> {
    let index = index_of([
        dir("/d", 1),
        dir("/d/r-dir", 2),
        file("/d/r-dir/x", 30, 3),
        file("/d/r-small", 5, 4),
        file("/d/r-big", 100, 5),
    ]);
    index.search(&Query::parse("r-").unwrap())
}

#[test]
fn the_sort_comparator_mixes_folders_at_folder_size_with_files() {
    let mut hits = mixed_hits();
    hits.sort_by(|a, b| compare_hits_by(Order::By(SortKey::Size, Direction::Ascending), a, b));
    let names: Vec<_> = hits.iter().map(|h| h.name().to_string()).collect();
    assert_eq!(names, ["r-small", "r-dir", "r-big"]);
}

#[test]
fn size_sort_mixes_folders_and_files_of_a_server_source() {
    let hits = mixed_hits();
    let mut w = SearchWindow::new(
        vec![Source::server("m@a", "a.test", "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("r-".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::ColumnClicked(Column::Size));
    assert_eq!(names(&w), ["r-big", "r-dir", "r-small"]);
}

#[test]
fn the_windowed_view_holds_the_rows_around_the_scroll_position_in_sorted_order() {
    let mut entries = vec![dir("/d", 1)];
    for i in 0..1000u64 {
        entries.push(file(&format!("/d/f{i:04}.txt"), 1000 - i, 10));
    }
    let mut w = window_with(&index_of(entries), "f", false);
    w.send(Ev::ColumnClicked(Column::Size));
    w.send(Ev::ScrollPositionChanged {
        top_row: 500,
        visible_rows: 10,
    });
    let all = w.view();
    let part = w.view_window();
    assert_eq!(
        (all.rows_start, all.row_count, all.rows.len()),
        (0, 1000, 1000)
    );
    assert_eq!(part.row_count, 1000);
    assert!(part.rows_start > 0 && part.rows_start <= 500);
    let end = part.rows_start + part.rows.len();
    assert!((510..1000).contains(&end));
    assert_eq!(part.rows, all.rows[part.rows_start..end]);
    // the cached order follows a new sort
    w.send(Ev::ColumnClicked(Column::Size));
    let resorted = w.view();
    let mut reversed = all.rows.clone();
    reversed.reverse();
    assert_eq!(
        resorted
            .rows
            .iter()
            .map(|r| r.hit.name())
            .collect::<Vec<_>>(),
        reversed.iter().map(|r| r.hit.name()).collect::<Vec<_>>()
    );
}
