mod common;
use common::*;
use locate64_core::search_window::{
    MessageArg, Mode, Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev,
    Source, SourceId,
};
use locate64_core::{Hit, Index, Query};

fn fixture() -> Index {
    index_of([
        dir("/d", 1),
        dir("/d/z", 2),
        file("/d/a-report-b.txt", 5, 30),
        file("/d/report", 50, 10),
        file("/d/Report.txt", 1, 20),
        file("/d/reports.txt", 9, 20),
        file("/d/z/report", 7, 40),
        file("/d/x-report", 7, 41),
        dir("/d/x", 3),
        file("/d/x/report", 7, 42),
    ])
}

fn window() -> SearchWindow {
    SearchWindow::new(vec![Source::local("home")], Platform::default())
}

fn home() -> SourceId {
    SourceId::new("home")
}

/// Plays the host: runs a local-search command against the fixture Index.
fn run(index: &Index, query: &str) -> Vec<Hit> {
    index.search(&Query::parse(query).unwrap())
}

fn row_paths(w: &SearchWindow) -> Vec<String> {
    w.view()
        .rows
        .iter()
        .map(|r| r.hit.published_path().to_string())
        .collect()
}

/// Types, fires the debounce and returns the local-search command's generation.
fn type_and_debounce(w: &mut SearchWindow, text: &str) -> u64 {
    w.send(Ev::QueryChanged(text.into()));
    let Some(Cmd::ScheduleDebounce { generation, .. }) = w.drain_commands().pop() else {
        panic!("expected a debounce request");
    };
    w.send(Ev::DebounceElapsed { generation });
    generation
}

#[test]
fn typing_requests_a_150ms_debounce_for_local_sources() {
    let mut w = window();
    w.send(Ev::QueryChanged("report".into()));
    let cmds = w.drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [Cmd::ScheduleDebounce { delay_ms: 150, .. }]
    ));
    assert!(w.drain_commands().is_empty(), "drain empties the queue");
}

#[test]
fn debounce_elapsed_emits_a_local_search_command() {
    let mut w = window();
    let generation = type_and_debounce(&mut w, "report");
    assert_eq!(
        w.drain_commands(),
        [Cmd::RunLocalSearch {
            generation,
            source: home(),
            query: "report".into()
        }]
    );
}

#[test]
fn hits_are_shown_in_ranked_order() {
    let index = fixture();
    let mut w = window();
    let generation = type_and_debounce(&mut w, "report");
    w.drain_commands();
    let mut hits = run(&index, "report");
    hits.reverse(); // the model, not the host, owns the order
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits,
    });
    assert_eq!(w.view().mode, Mode::Results);
    assert_eq!(
        row_paths(&w),
        [
            "/d/report",
            "/d/x/report",
            "/d/z/report",
            "/d/Report.txt",
            "/d/reports.txt",
            "/d/a-report-b.txt",
            "/d/x-report",
        ]
    );
}

#[test]
fn an_empty_query_shows_the_start_panel_and_clearing_returns_to_it() {
    let index = fixture();
    let mut w = window();
    assert_eq!(w.view().mode, Mode::StartPanel);
    let generation = type_and_debounce(&mut w, "report");
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits: run(&index, "report"),
    });
    assert_eq!(w.view().mode, Mode::Results);

    w.drain_commands();
    w.send(Ev::QueryChanged(String::new()));
    assert_eq!(w.view().mode, Mode::StartPanel);
    assert!(w.view().rows.is_empty());
    assert!(w.drain_commands().is_empty(), "nothing to search for");
}

#[test]
fn results_of_an_older_generation_are_dropped() {
    let index = fixture();
    let mut w = window();
    let old = type_and_debounce(&mut w, "report");
    let new = type_and_debounce(&mut w, "z");
    assert_ne!(old, new);
    w.send(Ev::LocalHitsReceived {
        generation: old,
        source: home(),
        hits: run(&index, "report"),
    });
    assert!(w.view().rows.is_empty());
    assert_eq!(w.view().mode, Mode::Results);
    assert_eq!(w.view().status, None);

    w.send(Ev::LocalHitsReceived {
        generation: new,
        source: home(),
        hits: run(&index, "z"),
    });
    assert_eq!(row_paths(&w), ["/d/z"]);
}

#[test]
fn a_superseded_debounce_timer_does_not_start_a_search() {
    let mut w = window();
    w.send(Ev::QueryChanged("r".into()));
    let Some(Cmd::ScheduleDebounce {
        generation: old, ..
    }) = w.drain_commands().pop()
    else {
        panic!("expected a debounce request")
    };
    w.send(Ev::QueryChanged("re".into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: old });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn user_facing_text_is_a_fluent_message_id_with_arguments() {
    let index = fixture();
    let mut w = window();
    let generation = type_and_debounce(&mut w, "report");
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits: run(&index, "report"),
    });
    let status = w.view().status.expect("status after results");
    assert_eq!(status.id, "status-hit-count");
    assert_eq!(status.args, [("count", MessageArg::Number(7))]);
}

#[test]
fn equal_hits_from_two_sources_stay_in_source_order() {
    let (a, b) = (fixture(), fixture());
    let mut w = SearchWindow::new(
        vec![Source::local("a"), Source::local("b")],
        Platform::default(),
    );
    let generation = type_and_debounce(&mut w, "report");
    for (id, index) in [("b", &b), ("a", &a)] {
        w.send(Ev::LocalHitsReceived {
            generation,
            source: SourceId::new(id),
            hits: run(index, "report"),
        });
    }
    let sources: Vec<_> = w
        .view()
        .rows
        .iter()
        .take(4)
        .map(|r| {
            (
                r.hit.published_path().to_string(),
                r.source.as_str().to_string(),
            )
        })
        .collect();
    assert_eq!(
        sources,
        [
            ("/d/report".into(), "a".into()),
            ("/d/report".into(), "b".into()),
            ("/d/x/report".into(), "a".into()),
            ("/d/x/report".into(), "b".into()),
        ]
    );
}

#[test]
fn hits_for_an_unknown_source_are_ignored() {
    let mut w = window();
    let generation = type_and_debounce(&mut w, "report");
    w.send(Ev::LocalHitsReceived {
        generation,
        source: SourceId::new("nope"),
        hits: run(&fixture(), "report"),
    });
    assert!(w.view().rows.is_empty());
    assert_eq!(w.view().status, None);
}

#[test]
fn previous_rows_stay_while_the_next_search_is_pending() {
    let index = fixture();
    let mut w = window();
    let generation = type_and_debounce(&mut w, "report");
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits: run(&index, "report"),
    });
    let before = row_paths(&w);
    w.send(Ev::QueryChanged("reports".into()));
    assert_eq!(row_paths(&w), before);
    assert_eq!(w.view().status, None);
}

#[test]
fn the_start_panel_has_no_status() {
    assert_eq!(window().view().status, None);
}

// ---- Server Sources (search-window/06) ----

fn mixed() -> SearchWindow {
    SearchWindow::new(
        vec![Source::local("home"), Source::server("srv")],
        Platform::default(),
    )
}

fn srv() -> SourceId {
    SourceId::new("srv")
}

/// Types and returns (generation, commands) after the keystroke.
fn type_text(w: &mut SearchWindow, text: &str) -> (u64, Vec<Cmd>) {
    w.send(Ev::QueryChanged(text.into()));
    let cmds = w.drain_commands();
    let generation = cmds
        .iter()
        .find_map(|c| match c {
            Cmd::ScheduleDebounce { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("a debounce request");
    (generation, cmds)
}

fn page(generation: u64, offset: u64, hits: Vec<Hit>, capped: bool) -> Ev {
    let total = offset + hits.len() as u64;
    page_of(generation, offset, hits, total, capped)
}

fn page_of(generation: u64, offset: u64, hits: Vec<Hit>, total: u64, capped: bool) -> Ev {
    Ev::ServerPageReceived {
        generation,
        source: srv(),
        offset,
        hits,
        total,
        capped,
    }
}

#[test]
fn server_search_starts_only_on_the_typing_pause_not_per_keystroke() {
    let mut w = mixed();
    let (g1, cmds) = type_text(&mut w, "r");
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::ScheduleServerPause { generation, .. } if *generation == g1))
    );
    w.send(Ev::DebounceElapsed { generation: g1 });
    let cmds = w.drain_commands();
    assert_eq!(
        cmds,
        [Cmd::RunLocalSearch {
            generation: g1,
            source: home(),
            query: "r".into()
        }],
        "local runs after 150 ms, Server does not"
    );
    w.send(Ev::ServerPauseElapsed { generation: g1 });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            generation: g1,
            source: srv(),
            query: "r".into()
        }]
    );
}

#[test]
fn a_pause_timer_of_a_superseded_query_starts_nothing() {
    let mut w = mixed();
    let (old, _) = type_text(&mut w, "r");
    type_text(&mut w, "re");
    w.send(Ev::ServerPauseElapsed { generation: old });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn enter_starts_server_search_at_once_and_the_later_timers_do_not_repeat_it() {
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::EnterPressed);
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::StartServerSearch {
        generation: g,
        source: srv(),
        query: "report".into()
    }));
    assert!(cmds.contains(&Cmd::RunLocalSearch {
        generation: g,
        source: home(),
        query: "report".into()
    }));
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_newer_search_cancels_the_in_flight_server_search_and_drops_its_late_pages() {
    let index = fixture();
    let mut w = mixed();
    let (old, _) = type_text(&mut w, "report");
    w.send(Ev::ServerPauseElapsed { generation: old });
    w.drain_commands();
    let (new, cmds) = type_text(&mut w, "reports");
    assert!(cmds.contains(&Cmd::CancelServerSearch {
        generation: old,
        source: srv()
    }));
    w.send(page(old, 0, run(&index, "report"), false));
    assert!(w.view().rows.is_empty());
    w.send(Ev::ServerPauseElapsed { generation: new });
    w.send(page(new, 0, run(&index, "reports"), false));
    assert_eq!(row_paths(&w), ["/d/reports.txt"]);
}

#[test]
fn a_finished_server_search_is_not_cancelled_by_the_next_keystroke() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(page(g, 0, run(&index, "report"), false));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    w.drain_commands();
    let (_, cmds) = type_text(&mut w, "reports");
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::CancelServerSearch { .. }))
    );
}

#[test]
fn local_hits_show_first_and_server_hits_join_in_one_ranked_list() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "report")[..1].to_vec(),
    });
    assert_eq!(w.view().rows.len(), 1);
    w.send(page(g, 0, run(&index, "report"), false));
    let rows = w.view().rows;
    assert_eq!(
        rows.len(),
        1 + 7,
        "the home Hit stays, the Server's join it"
    );
    assert!(
        rows.windows(2)
            .all(|p| p[0].hit.rank_class() <= p[1].hit.rank_class())
    );
}

#[test]
fn later_pages_of_the_same_search_append_to_the_servers_hits() {
    let index = fixture();
    let all = run(&index, "report");
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(page(g, 0, all[..3].to_vec(), false));
    w.send(page(g, 3, all[3..].to_vec(), false));
    assert_eq!(w.view().rows.len(), 7);
}

#[test]
fn the_same_file_from_two_sources_stays_two_hits() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "z");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "z"),
    });
    w.send(page(g, 0, run(&index, "z"), false));
    let rows = w.view().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].hit.published_path(), rows[1].hit.published_path());
    assert_ne!(rows[0].source, rows[1].source);
}

#[test]
fn the_source_column_shows_only_with_more_than_one_source_checked() {
    let mut w = mixed();
    assert!(w.view().show_source_column);
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert!(!w.view().show_source_column);
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    assert!(w.view().show_source_column);
    assert!(!window().view().show_source_column);
}

#[test]
fn unchecking_a_source_removes_its_hits_and_stops_searching_it() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "z");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "z"),
    });
    w.send(page(g, 0, run(&index, "z"), false));
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert_eq!(w.view().rows.len(), 1);
    assert_eq!(w.view().rows[0].source, home());
    w.drain_commands();
    let (g2, _) = type_text(&mut w, "zz");
    w.send(Ev::ServerPauseElapsed { generation: g2 });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_capped_server_result_is_reflected_in_the_status_bar() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(page(g, 0, run(&index, "report"), true));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    let status = w.view().status.expect("status");
    assert_eq!(status.id, "status-hit-count-capped");
    let (g, _) = type_text(&mut w, "reports");
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(page(g, 0, run(&index, "reports"), false));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert_eq!(w.view().status.unwrap().id, "status-hit-count");
}

#[test]
fn the_status_count_is_the_servers_total_when_the_first_page_is_partial_and_capped() {
    let index = fixture();
    let all = run(&index, "report");
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: all[..2].to_vec(),
    });
    w.send(page_of(g, 0, all[..3].to_vec(), 1_000_000, true));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert_eq!(w.view().rows.len(), 5);
    let status = w.view().status.unwrap();
    assert_eq!(status.id, "status-hit-count-capped");
    assert_eq!(status.args, [("count", MessageArg::Number(1_000_002))]);
}

#[test]
fn there_is_no_final_count_while_a_server_search_is_scheduled_or_running() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "report"),
    });
    assert_eq!(w.view().status, None, "Server search still scheduled");
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(page(g, 0, run(&index, "report"), false));
    assert_eq!(w.view().status, None, "Server search still running");
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert!(w.view().status.is_some());
}

#[test]
fn duplicate_and_out_of_order_pages_are_ignored() {
    let index = fixture();
    let all = run(&index, "report");
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(page_of(g, 0, all[..3].to_vec(), 7, false));
    w.send(page_of(g, 5, all[5..].to_vec(), 7, false)); // gap
    assert_eq!(w.view().rows.len(), 3);
    w.send(page_of(g, 3, all[3..5].to_vec(), 7, false));
    w.send(page_of(g, 3, all[3..5].to_vec(), 7, false)); // duplicate
    assert_eq!(w.view().rows.len(), 5);
}

#[test]
fn unchecking_a_source_with_a_running_server_search_cancels_it() {
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.drain_commands();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::CancelServerSearch {
            generation: g,
            source: srv()
        }]
    );
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    let (_, cmds) = type_text(&mut w, "reports");
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::CancelServerSearch { .. }))
    );
}

#[test]
fn a_server_only_search_that_finishes_with_no_pages_shows_a_count_of_zero() {
    let mut w = SearchWindow::new(vec![Source::server("srv")], Platform::default());
    let (g, _) = type_text(&mut w, "nothing");
    w.send(Ev::ServerPauseElapsed { generation: g });
    assert_eq!(w.view().status, None);
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    let status = w.view().status.expect("status after finish");
    assert_eq!(status.args, [("count", MessageArg::Number(0))]);
}

#[test]
fn there_is_no_count_while_a_started_local_search_has_not_answered() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(page(g, 0, run(&index, "report"), false));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert_eq!(w.view().status, None, "local Hits still outstanding");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "report"),
    });
    assert_eq!(
        w.view().status.unwrap().args,
        [("count", MessageArg::Number(14))]
    );
}
