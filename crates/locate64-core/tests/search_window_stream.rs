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

// A million Hits (native-ui-overhaul/19): the model does work for the rows around the scroll
// position, not for every Hit, on every event.

/// Hits `f-<n>` for each `n` of `ns`, in `/d`, found with the Query `f-`.
fn numbered(ns: impl Iterator<Item = u32>) -> Vec<Hit> {
    let index: Index = index_of(
        std::iter::once(dir("/d", 1)).chain(ns.map(|n| file(&format!("/d/f-{n:07}"), 1, 1))),
    );
    index.search(&Query::parse("f-").unwrap())
}

/// The `k`-th of 1 000 000 distinct numbers, scattered so that every batch lands all over the order.
fn scattered(k: u32) -> u32 {
    (u64::from(k) * 7919 % 1_000_003) as u32
}

#[test]
fn a_million_hits_streamed_in_batches_of_a_thousand_cost_each_hit_one_sort_and_a_window_of_rows_per_event()
 {
    let (mut w, g) = streaming_window();
    let mut shown = 0;
    for b in 0..1000u32 {
        let hits = numbered((b * 1000..(b + 1) * 1000).map(scattered));
        w.send(Ev::StreamBatchReceived {
            generation: g,
            source: srv(),
            hits,
        });
        let v = w.view_window();
        assert_eq!(v.row_count, ((b + 1) * 1000) as usize);
        shown += v.rows.len();
    }
    let window = locate64_core::search_window::VIEW_WINDOW_MIN_MARGIN;
    let work = w.work();
    // each view built the rows of the window, never more
    assert!(shown <= 1000 * window, "{shown} rows shown");
    assert!(
        work.rows_built <= 1000 * window as u64,
        "{} rows built",
        work.rows_built
    );
    // the order grew by merging each batch: every Hit went through a sort once
    assert_eq!(work.hits_ordered, 1_000_000);
    // and what the view says is the sorted order
    let v = w.view_window();
    let names: Vec<&str> = v.rows.iter().map(|r| r.hit.name()).collect();
    assert_eq!(names[0], "f-0000000");
    assert!(names.windows(2).all(|p| p[0] < p[1]));
}

#[test]
fn events_that_change_neither_the_hits_nor_the_sort_do_not_order_the_rows_again() {
    let (mut w, g) = streaming_window();
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: numbered((0..5000).map(scattered)),
    });
    w.view_window();
    let before = w.work();
    for top_row in [0, 50, 4000, 10] {
        w.send(Ev::ScrollPositionChanged {
            top_row,
            visible_rows: 30,
        });
        w.view_window();
    }
    w.send(Ev::PreviewToggled);
    w.view_window();
    let after = w.work();
    assert_eq!(after.hits_ordered, before.hits_ordered);
    assert_eq!(after.orders_sorted, before.orders_sorted);
    assert_eq!(after.orders_merged, before.orders_merged);
}

/// A small deterministic random source (xorshift).
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// The Hits of one Source: names from a small set (so that names tie), sizes and times from a
/// small set (so that those tie too), each Published path once.
fn tied_hits(dice: &mut Dice, count: usize) -> Vec<Hit> {
    let entries: Vec<_> = (0..count)
        .map(|n| {
            let name = ["a", "B", "b", "c", "É", "é"][dice.below(6)];
            let path = format!("/d{}/f-{name}-{}", dice.below(4), n % 3);
            let entry = file(&path, dice.below(4) as u64, dice.below(3) as i64);
            (path, entry)
        })
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_values()
        .collect::<Vec<_>>();
    let index = index_of(entries);
    index.search(&Query::parse("f-").unwrap())
}

fn rows_of(w: &SearchWindow) -> Vec<(String, String)> {
    w.view()
        .rows
        .iter()
        .map(|r| {
            (
                r.source.as_str().to_string(),
                r.hit.published_path().to_string(),
            )
        })
        .collect()
}

/// A window of a local Source and two Servers with the Sort `clicks` chose and a search started.
fn mixed_window(clicks: &[Column]) -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("s1", "One", "media"),
            Source::server("s2", "Two", "media"),
        ],
        Platform::default(),
    );
    for c in clicks {
        w.send(Ev::ColumnClicked(*c));
    }
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::EnterPressed);
    w.drain_commands();
    for s in ["s1", "s2"] {
        w.send(Ev::StreamStarted {
            generation: 1,
            source: SourceId::new(s),
        });
    }
    w
}

#[test]
fn batches_merged_one_by_one_give_the_order_of_sorting_everything_at_once() {
    let sorts: [&[Column]; 6] = [
        &[],
        &[Column::Name],
        &[Column::Name, Column::Name],
        &[Column::Path],
        &[Column::Size, Column::Size],
        &[Column::Modified],
    ];
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    for seed in 0..60 {
        let clicks = sorts[seed % sorts.len()];
        let mut whole = mixed_window(clicks);
        let mut merged = mixed_window(clicks);
        let count = 10 + dice.below(30);
        let local = tied_hits(&mut dice, count);
        let mut servers: Vec<(&str, Vec<Hit>)> = ["s1", "s2"]
            .into_iter()
            .map(|s| {
                let count = 20 + dice.below(80);
                (s, tied_hits(&mut dice, count))
            })
            .collect();
        let local_event = Ev::LocalHitsReceived {
            generation: 1,
            source: SourceId::new("home"),
            hits: local,
            capped: false,
        };
        // the same Hits, each Server's in arrival order, in one batch or cut at random
        for (source, hits) in &servers {
            whole.send(Ev::StreamBatchReceived {
                generation: 1,
                source: SourceId::new(*source),
                hits: hits.clone(),
            });
        }
        whole.send(local_event.clone());
        // a local answer arrives in the middle of the batches
        let mut pending: Vec<Ev> = Vec::new();
        for (source, hits) in &mut servers {
            let mut rest = std::mem::take(hits);
            while !rest.is_empty() {
                let cut = (1 + dice.below(25)).min(rest.len());
                let tail = rest.split_off(cut);
                pending.push(Ev::StreamBatchReceived {
                    generation: 1,
                    source: SourceId::new(*source),
                    hits: std::mem::replace(&mut rest, tail),
                });
            }
        }
        let local_at = dice.below(pending.len());
        pending.insert(local_at, local_event);
        // each Server's batches stay in order; the Servers' interleave at random
        let (s1, s2): (Vec<_>, Vec<_>) = pending.into_iter().partition(|e| match e {
            Ev::StreamBatchReceived { source, .. } => source.as_str() == "s1",
            _ => dice.below(2) == 0,
        });
        let (mut s1, mut s2) = (s1.into_iter().peekable(), s2.into_iter().peekable());
        while s1.peek().is_some() || s2.peek().is_some() {
            let next = if s2.peek().is_none() || (s1.peek().is_some() && dice.below(2) == 0) {
                s1.next()
            } else {
                s2.next()
            };
            merged.send(next.unwrap());
            // every other event is looked at, as a host does
            if dice.below(2) == 0 {
                merged.view_window();
            }
        }
        assert_eq!(
            rows_of(&merged),
            rows_of(&whole),
            "seed {seed}, sort {clicks:?}"
        );
        // the Hits are found again by their identity, wherever they sit
        let rows = merged.view().rows;
        assert_eq!(merged.row_at(rows.len()), None);
        for (k, row) in rows.iter().enumerate() {
            assert_eq!(merged.row_at(k).as_ref(), Some(row), "seed {seed}, row {k}");
        }
        for k in [0, rows.len() / 3, rows.len() / 2, rows.len() - 1] {
            merged.send(Ev::HitClicked {
                hit: rows[k].key(),
                modifier: ClickModifier::Plain,
            });
            let v = merged.view();
            assert_eq!(v.focused_row, Some(k), "seed {seed}, row {k}");
            assert!(v.rows[k].selected);
            assert_eq!(v.selection.count, 1);
        }
    }
}

fn hit_key(n: u32) -> locate64_core::search_window::HitKey {
    locate64_core::search_window::HitKey::new(srv(), format!("/d/f-{n:07}"))
}

#[test]
fn a_hit_that_is_not_there_is_found_absent_without_looking_at_the_other_hits() {
    let (mut w, g) = streaming_window();
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: numbered((0..20_000).map(scattered)),
    });
    w.view_window();
    w.send(Ev::HitClicked {
        hit: hit_key(scattered(5)),
        modifier: ClickModifier::Plain,
    });
    let before = w.work();
    // an absent Hit: clicked, asked for a context menu, selected with Ctrl, and a batch that
    // makes the window check its selection
    let absent = hit_key(2_000_000);
    w.send(Ev::HitClicked {
        hit: absent.clone(),
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::ContextMenuRequested {
        hit: absent.clone(),
    });
    w.send(Ev::HitClicked {
        hit: absent,
        modifier: ClickModifier::Toggle,
    });
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: numbered((20_000..20_100).map(scattered)),
    });
    w.view_window();
    assert_eq!(w.work().hits_scanned, before.hits_scanned);
}

#[test]
fn a_million_selected_hits_cost_no_more_per_scroll_or_batch_than_none() {
    let (mut w, g) = streaming_window();
    for b in 0..1000u32 {
        w.send(Ev::StreamBatchReceived {
            generation: g,
            source: srv(),
            hits: numbered((b * 1000..(b + 1) * 1000).map(scattered)),
        });
    }
    w.view_window();
    w.send(Ev::SelectAll);
    assert!(w.view_window().rows.iter().all(|r| r.selected));
    // what the selection comes to is made over work ticks
    while w
        .drain_commands()
        .iter()
        .any(|c| matches!(c, Cmd::ScheduleWork {}))
    {
        w.send(Ev::WorkTick);
    }
    let v = w.view_window();
    assert_eq!(v.selection.count, 1_000_000);
    // finding the selected Hits is one walk over the rows (the path checks and the summary
    // together), not one per event
    assert_eq!(w.work().picks_walked, 1_000_000);
    let before = w.work();
    for (n, top_row) in [0usize, 500_000, 999_000, 10, 2000].into_iter().enumerate() {
        w.send(Ev::ScrollPositionChanged {
            top_row,
            visible_rows: 30,
        });
        // a batch after Select all: more Hits, which are not selected
        let first = 2_000_000 + n as u32 * 1000;
        w.send(Ev::StreamBatchReceived {
            generation: g,
            source: srv(),
            hits: numbered((first..first + 1000).map(scattered)),
        });
        let v = w.view_window();
        assert_eq!(v.selection.count, 1_000_000);
        assert_eq!(v.row_count, 1_000_000 + (n + 1) * 1000);
    }
    w.send(Ev::PreviewToggled);
    w.send(Ev::DebounceElapsed { generation: 0 });
    w.send(Ev::HistoryPauseElapsed { generation: 0 });
    let v = w.view_window();
    assert_eq!(v.selection.count, 1_000_000);
    let after = w.work();
    assert_eq!(
        after.picks_walked, before.picks_walked,
        "walked the picks again"
    );
    assert_eq!(after.hits_scanned, before.hits_scanned);
    assert_eq!(after.orders_sorted, before.orders_sorted);
    let window = locate64_core::search_window::VIEW_WINDOW_MIN_MARGIN as u64;
    assert!(after.rows_built - before.rows_built <= 6 * (4 * window));
    w.send(Ev::SyncProgressChanged {
        source: srv(),
        percent: Some(50),
    });
    w.view_window();
    assert_eq!(w.work().picks_walked, before.picks_walked);
}

#[test]
fn select_all_survives_the_same_search_streaming_again_and_counts_again_at_its_end() {
    let (mut w, g) = streaming_window();
    let all = || numbered((0..2000u32).map(scattered));
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: all(),
    });
    w.send(Ev::SelectAll);
    assert_eq!(w.view_window().selection.count, 2000);
    // the Server's Index changed: the Hits stream again; they are selected by name now
    w.send(Ev::StreamStarted {
        generation: g,
        source: srv(),
    });
    assert_eq!(w.view_window().selection.count, 0);
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: all(),
    });
    w.send(trailer(g, 2000, false, true));
    let v = w.view_window();
    assert_eq!(v.selection.count, 2000);
    assert!(v.rows.iter().all(|r| r.selected));
}

#[test]
fn a_large_selection_that_streams_in_again_is_checked_when_the_stream_ends() {
    use locate64_core::search_window::RemapRule;
    for cancel in [false, true] {
        let mut w = SearchWindow::new(
            vec![Source::server("srv", "Work", "media")],
            Platform {
                can_copy_files: true,
                ..Platform::default()
            },
        );
        w.send(Ev::RemapRulesChanged {
            server: "Work".into(),
            rules: vec![RemapRule::new("/d", "/mnt/nas")],
        });
        w.send(Ev::QueryChanged("f-".into()));
        w.send(Ev::EnterPressed);
        w.drain_commands();
        let g = 1;
        w.send(Ev::StreamStarted {
            generation: g,
            source: srv(),
        });
        let all = || numbered((0..300u32).map(scattered));
        w.send(Ev::StreamBatchReceived {
            generation: g,
            source: srv(),
            hits: all(),
        });
        w.send(Ev::SelectAll);
        w.view_window();
        w.drain_commands();
        // streams again: the 300 Hits are named (more than a few), then arrive again
        w.send(Ev::StreamStarted {
            generation: g,
            source: srv(),
        });
        w.send(Ev::StreamBatchReceived {
            generation: g,
            source: srv(),
            hits: all(),
        });
        w.view_window();
        let checked = |w: &mut SearchWindow| -> usize {
            w.drain_commands()
                .iter()
                .map(|c| match c {
                    Cmd::CheckPathsExist { paths, .. } => paths.len(),
                    _ => 0,
                })
                .sum()
        };
        assert_eq!(checked(&mut w), 0, "while it streams the paths wait");
        if cancel {
            w.send(Ev::StreamCancelRequested);
        } else {
            w.send(trailer(g, 300, false, true));
        }
        assert_eq!(w.view_window().selection.count, 300, "cancel: {cancel}");
        assert_eq!(checked(&mut w), 300, "cancel: {cancel}");
    }
}
