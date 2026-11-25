//! Streaming mode (search-window/07): batches merge in sorted position, the
//! anchor row stays put, Cancel keeps partial Hits.
use crate::common;
use common::*;
use locate64_core::search_window::{
    ClickModifier, Column, Key, MessageArg, Modifiers, Platform, SearchWindow,
    SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Hit, Index, Query};

fn srv() -> SourceId {
    SourceId::new("srv")
}

/// Hits named `f-<letter>` (in `/d`), found with the Query `f-`.
fn hits(letters: &[&str]) -> Vec<Hit> {
    let index: Index = index_of(
        std::iter::once(dir("/d", 1))
            .chain(letters.iter().map(|l| file(&format!("/d/f-{l}"), 1, 1))),
    );
    index.search(&Query::parse("f-").unwrap())
}

/// The queued commands without view-settings persistence (search-window/13).
fn search_commands(w: &mut SearchWindow) -> Vec<Cmd> {
    w.drain_commands()
        .into_iter()
        .filter(|c| !matches!(c, Cmd::PersistViewSettings { .. }))
        .collect()
}

fn names(w: &SearchWindow) -> Vec<String> {
    w.view()
        .rows
        .iter()
        .map(|r| r.hit.name().to_string())
        .collect()
}

fn batch(generation: u64, letters: &[&str]) -> Ev {
    Ev::StreamBatchReceived {
        generation,
        source: srv(),
        hits: hits(letters),
    }
}

fn trailer(generation: u64, total: u64, capped: bool, complete: bool) -> Ev {
    Ev::StreamTrailerReceived {
        generation,
        source: srv(),
        total,
        capped,
        complete,
    }
}

/// A Server-only window sorted by Name, with a started stream. Returns the generation.
fn streaming_window() -> (SearchWindow, u64) {
    let mut w = SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform::default(),
    );
    w.send(Ev::ColumnClicked(Column::Name));
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    let generation = 1;
    w.send(Ev::StreamStarted {
        generation,
        source: srv(),
    });
    (w, generation)
}

/// The Hits received so far, as the progress text reports them.
fn count_of(w: &SearchWindow) -> Option<u64> {
    w.view().streaming.map(|s| match s.progress.args[0].1 {
        MessageArg::Number(n) => n,
        ref other => panic!("count is not a number: {other:?}"),
    })
}

#[test]
fn batches_are_inserted_in_sorted_position_for_a_column_sort() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["d", "b"]));
    assert_eq!(names(&w), ["f-b", "f-d"]);
    w.send(batch(g, &["c", "a", "e"]));
    assert_eq!(names(&w), ["f-a", "f-b", "f-c", "f-d", "f-e"]);
}

#[test]
fn batches_are_inserted_in_ranked_order_by_default() {
    let mut w = SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(batch(1, &["z"]));
    w.send(batch(1, &["a"]));
    assert_eq!(names(&w), ["f-a", "f-z"]);
}

#[test]
fn the_anchor_row_keeps_its_screen_position_as_hits_arrive_above_it() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["m", "n", "o"]));
    // The host shows from row 1: "f-n" is the top visible row.
    w.send(Ev::ScrollPositionChanged {
        top_row: 1,
        visible_rows: 10,
    });
    assert_eq!(w.view().scroll_top, 1);
    w.send(batch(g, &["a", "b", "z"]));
    let v = w.view();
    assert_eq!(names(&w), ["f-a", "f-b", "f-m", "f-n", "f-o", "f-z"]);
    // Two Hits arrived above f-n, so the view starts two rows lower.
    assert_eq!(v.scroll_top, 3);
    assert_eq!(v.rows[v.scroll_top].hit.name(), "f-n");
    assert_eq!(v.new_above, 2);
}

#[test]
fn hits_arriving_below_the_anchor_change_nothing_on_screen() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b"]));
    w.send(Ev::ScrollPositionChanged {
        top_row: 1,
        visible_rows: 10,
    });
    w.send(batch(g, &["x", "y"]));
    let v = w.view();
    assert_eq!(v.scroll_top, 1);
    assert_eq!(v.new_above, 0);
}

#[test]
fn a_selected_row_is_the_anchor_even_when_it_is_not_the_top_row() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["b", "c", "d", "e"]));
    let c = w.view().rows[1].key();
    w.send(Ev::HitClicked {
        hit: c,
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::ScrollPositionChanged {
        top_row: 0,
        visible_rows: 10,
    });
    // The selected f-c, not the top row f-b, is the anchor.
    w.send(batch(g, &["a", "bb"]));
    let v = w.view();
    assert_eq!(names(&w), ["f-a", "f-b", "f-bb", "f-c", "f-d", "f-e"]);
    // Both new Hits sit above f-c.
    assert_eq!(v.new_above, 2);
    assert_eq!(v.scroll_top, 2);
}

#[test]
fn activating_the_pill_jumps_to_the_top_and_resets_the_count() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["m", "n"]));
    w.send(Ev::ScrollPositionChanged {
        top_row: 1,
        visible_rows: 10,
    });
    w.send(batch(g, &["a"]));
    assert_eq!(w.view().new_above, 1);
    w.send(Ev::NewAboveActivated);
    let v = w.view();
    assert_eq!(v.new_above, 0);
    assert_eq!(v.scroll_top, 0);
    // The count starts again from the new position.
    w.send(batch(g, &["0"]));
    assert_eq!(w.view().new_above, 1);
}

#[test]
fn scrolling_back_to_the_top_resets_the_count() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["m", "n"]));
    w.send(Ev::ScrollPositionChanged {
        top_row: 1,
        visible_rows: 10,
    });
    w.send(batch(g, &["a"]));
    w.send(Ev::ScrollPositionChanged {
        top_row: 0,
        visible_rows: 10,
    });
    assert_eq!(w.view().new_above, 0);
}

#[test]
fn the_status_bar_shows_streaming_progress_with_cancel_until_the_trailer() {
    let (mut w, g) = streaming_window();
    assert_eq!(count_of(&w), Some(0));
    w.send(batch(g, &["a", "b"]));
    w.send(batch(g, &["c"]));
    let v = w.view();
    assert_eq!(count_of(&w), Some(3));
    assert_eq!(v.streaming.unwrap().progress.id, "status-streaming");
    assert_eq!(v.status, None);
    assert!(!v.complete);
    w.send(trailer(g, 3, false, true));
    let v = w.view();
    assert_eq!(v.streaming, None);
    assert_eq!(v.status.unwrap().id, "status-hit-count");
    assert!(v.complete);
}

#[test]
fn the_trailers_totals_replace_the_running_count() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b"]));
    w.send(trailer(g, 2, true, false));
    let v = w.view();
    let status = v.status.unwrap();
    assert_eq!(status.id, "status-hit-count-capped");
    assert_eq!(status.args, vec![("cap", MessageArg::Number(2))]);
    assert!(!v.complete);
    assert_eq!(v.rows.len(), 2);
}

#[test]
fn cancel_emits_a_cancel_command_keeps_the_hits_and_marks_the_result_incomplete() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b"]));
    w.drain_commands();
    w.send(Ev::StreamCancelRequested);
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::CancelServerSearch {
            generation: g,
            source: srv()
        }]
    );
    let v = w.view();
    assert_eq!(names(&w), ["f-a", "f-b"]);
    assert_eq!(v.streaming, None);
    assert!(!v.complete);
    let status = v.status.unwrap();
    assert_eq!(status.id, "status-hit-count-incomplete");
    assert_eq!(status.args, vec![("count", MessageArg::Number(2))]);
}

#[test]
fn escape_cancels_a_stream_and_does_nothing_otherwise() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a"]));
    w.drain_commands();
    w.send(Ev::KeyPressed {
        key: Key::Escape,
        modifiers: Modifiers::default(),
    });
    assert_eq!(w.drain_commands().len(), 1);
    assert!(!w.view().complete);
    // Nothing left to cancel.
    w.send(Ev::KeyPressed {
        key: Key::Escape,
        modifiers: Modifiers::default(),
    });
    assert_eq!(w.drain_commands(), vec![]);
}

#[test]
fn late_batches_after_cancel_are_ignored() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a"]));
    w.send(Ev::StreamCancelRequested);
    w.send(batch(g, &["b"]));
    w.send(trailer(g, 2, false, true));
    assert_eq!(names(&w), ["f-a"]);
    assert!(!w.view().complete);
}

#[test]
fn a_stream_cut_off_without_a_trailer_is_marked_incomplete_and_keeps_its_hits() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b"]));
    w.send(Ev::StreamCutOff {
        generation: g,
        source: srv(),
    });
    let v = w.view();
    assert_eq!(names(&w), ["f-a", "f-b"]);
    assert_eq!(v.streaming, None);
    assert!(!v.complete);
    assert_eq!(v.status.unwrap().id, "status-hit-count-incomplete");
}

#[test]
fn batches_of_an_older_search_are_dropped_and_a_new_query_ends_the_stream() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a"]));
    w.drain_commands();
    w.send(Ev::QueryChanged("f-a".into()));
    assert!(w.drain_commands().iter().any(|c| matches!(
        c,
        Cmd::CancelServerSearch { generation, .. } if *generation == g
    )));
    w.send(batch(g, &["b"]));
    assert_eq!(w.view().streaming, None);
    assert_eq!(names(&w), ["f-a"]); // previous rows stay until the new search answers
}

#[test]
fn an_off_screen_selection_does_not_anchor_the_view() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["b", "c", "d", "e", "f", "g"]));
    // Select f-b, then scroll so that only f-e and f-f are visible.
    let b = w.view().rows[0].key();
    w.send(Ev::HitClicked {
        hit: b,
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::ScrollPositionChanged {
        top_row: 3,
        visible_rows: 2,
    });
    // f-bb lands between the selection and the view, f-a above both.
    w.send(batch(g, &["a", "bb"]));
    let v = w.view();
    assert_eq!(v.rows[v.scroll_top].hit.name(), "f-e");
    assert_eq!(v.rows[v.scroll_top + 1].hit.name(), "f-f");
    assert_eq!(v.new_above, 2);
}

#[test]
fn a_column_click_during_a_stream_resorts_locally_without_touching_the_search() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["b", "a"]));
    w.send(Ev::ScrollPositionChanged {
        top_row: 1,
        visible_rows: 10,
    });
    w.send(batch(g, &["0"]));
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Name)); // Name ascending to descending
    assert_eq!(search_commands(&mut w), vec![]);
    let v = w.view();
    assert!(v.streaming.is_some());
    assert_eq!((v.scroll_top, v.new_above), (0, 0));
    assert_eq!(names(&w), ["f-b", "f-a", "f-0"]);
    w.send(batch(g, &["c"]));
    assert_eq!(names(&w), ["f-c", "f-b", "f-a", "f-0"]);
}

#[test]
fn a_column_click_on_a_capped_stream_result_does_not_search_again() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b"]));
    w.send(trailer(g, 2, true, false));
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Name));
    assert_eq!(search_commands(&mut w), vec![]);
    assert_eq!(names(&w), ["f-b", "f-a"]);
}

#[test]
fn a_column_click_while_a_new_querys_paged_search_runs_restarts_it() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b"]));
    w.send(trailer(g, 2, true, false));
    w.send(Ev::QueryChanged("f-a".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Name));
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::StartServerSearch { .. }))
    );
}

#[test]
fn a_resort_that_researches_a_capped_local_source_leaves_the_stream_running() {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("srv", "Work", "media"),
        ],
        Platform::default(),
    );
    w.send(Ev::ColumnClicked(Column::Name));
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: hits(&["l"]),
        capped: true,
    });
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    w.send(batch(1, &["a"]));
    w.drain_commands();
    w.send(Ev::ColumnClicked(Column::Name));
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::RunLocalSearch { .. })));
    assert!(!cmds.iter().any(|c| matches!(
        c,
        Cmd::CancelServerSearch { .. } | Cmd::StartServerSearch { .. }
    )));
    assert!(w.view().streaming.is_some());
    w.send(batch(1, &["b"]));
    assert_eq!(w.view().rows.len(), 3);
}

#[test]
fn a_server_search_ending_mid_stream_ends_streaming() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a"]));
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    assert_eq!(w.view().streaming, None);

    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a"]));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert_eq!(w.view().streaming, None);
}

#[test]
fn the_scroll_position_never_points_past_the_rows() {
    let (mut w, g) = streaming_window();
    w.send(batch(g, &["a", "b", "c"]));
    w.send(Ev::ScrollPositionChanged {
        top_row: 2,
        visible_rows: 10,
    });
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert_eq!(w.view().scroll_top, 0);
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    assert_eq!(w.view().scroll_top, 0);
    w.send(Ev::ScrollPositionChanged {
        top_row: 9,
        visible_rows: 10,
    });
    assert_eq!(w.view().scroll_top, 0); // no rows
}
