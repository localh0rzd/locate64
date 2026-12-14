use crate::common;
use common::*;
use locate64_core::search_window::{
    Message, MessageArg, Mode, Platform, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Hit, Index, Query, UpdateOutcome, UpdatePhase};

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
            order: locate64_core::Order::Ranked,
            generation,
            source: home(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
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
        capped: false,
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
        capped: false,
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
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    assert!(w.view().rows.is_empty());
    assert_eq!(w.view().mode, Mode::Results);
    assert_eq!(w.view().status, None);

    w.send(Ev::LocalHitsReceived {
        generation: new,
        capped: false,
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
        capped: false,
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
            capped: false,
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
        capped: false,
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
        capped: false,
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
        vec![
            Source::local("home"),
            Source::server("srv", "Work", "media"),
        ],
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
            order: locate64_core::Order::Ranked,
            generation: g1,
            source: home(),
            query: "r".into(),
            parsed: Query::parse("r").unwrap()
        }],
        "local runs after 150 ms, Server does not"
    );
    w.send(Ev::ServerPauseElapsed { generation: g1 });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g1,
            source: srv(),
            query: "r".into(),
            time_zone: None,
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
        order: locate64_core::Order::Ranked,
        generation: g,
        source: srv(),
        query: "report".into(),
        time_zone: None,
    }));
    assert!(cmds.contains(&Cmd::RunLocalSearch {
        order: locate64_core::Order::Ranked,
        generation: g,
        source: home(),
        query: "report".into(),
        parsed: Query::parse("report").unwrap()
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
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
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
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(page(g, 0, all[..3].to_vec(), false));
    w.send(page(g, 3, all[3..].to_vec(), false));
    assert_eq!(w.view().rows.len(), 7);
}

#[test]
fn the_same_file_from_two_sources_stays_two_hits() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "z");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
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
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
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
fn the_cap_is_the_servers_total_when_the_first_page_is_partial_and_capped() {
    let index = fixture();
    let all = run(&index, "report");
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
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
    assert_eq!(status.args, [("cap", MessageArg::Number(1_000_000))]);
}

#[test]
fn there_is_no_final_count_while_a_server_search_is_scheduled_or_running() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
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
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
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
        searching_commands(&mut w),
        [Cmd::CancelServerSearch {
            generation: g,
            source: srv()
        }]
    );
    // The cancelled search is not cancelled twice; only the re-check's search is.
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    w.drain_commands();
    let (_, cmds) = type_text(&mut w, "reports");
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, Cmd::CancelServerSearch { .. }))
            .count(),
        1
    );
}

#[test]
fn a_server_only_search_that_finishes_with_no_pages_shows_a_count_of_zero() {
    let mut w = SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform::default(),
    );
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
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    assert_eq!(
        w.view().status.unwrap().args,
        [("count", MessageArg::Number(14))]
    );
}

// ---- Sources sidebar and health (search-window/09) ----

use locate64_core::search_window::{SourceHealth, SourceKind};

fn row_of(w: &SearchWindow, id: &SourceId) -> locate64_core::search_window::SourceRow {
    w.view()
        .sidebar
        .rows
        .into_iter()
        .find(|r| &r.source == id)
        .expect("a sidebar row")
}

#[test]
fn the_sidebar_lists_every_source_with_checked_state_and_health() {
    let mut w = mixed();
    let rows = w.view().sidebar.rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0].source.clone(), rows[0].kind),
        (home(), SourceKind::Local)
    );
    assert_eq!(
        (rows[1].source.clone(), rows[1].kind),
        (srv(), SourceKind::Server)
    );
    assert!(
        rows.iter()
            .all(|r| r.checked && r.health == SourceHealth::Reachable)
    );
    assert!(
        rows.iter()
            .all(|r| r.last_synced.is_none() && r.update.line.is_none())
    );
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert!(!row_of(&w, &srv()).checked);
}

#[test]
fn sidebar_rows_show_last_synced() {
    let mut w = mixed();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(7200),
    });
    assert_eq!(
        row_of(&w, &srv()).last_synced,
        Some(Message {
            id: "sidebar-last-synced",
            args: vec![
                ("age", MessageArg::Number(2)),
                ("age_unit", MessageArg::Text("hours".into()))
            ]
        })
    );
}

#[test]
fn collapsing_the_sidebar_is_part_of_the_view_state() {
    let mut w = mixed();
    assert!(!w.view().sidebar.collapsed);
    w.send(Ev::SidebarToggled);
    assert!(w.view().sidebar.collapsed);
    w.send(Ev::SidebarToggled);
    assert!(!w.view().sidebar.collapsed);
}

/// A mixed window with both Sources answered for "report".
fn answered() -> (SearchWindow, u64, Index) {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    w.send(page(g, 0, run(&index, "report"), false));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    w.drain_commands();
    (w, g, index)
}

#[test]
fn rechecking_a_server_source_searches_only_that_source() {
    let (mut w, g, _) = answered();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert!(w.view().rows.iter().all(|r| r.source == home()));
    w.drain_commands();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            time_zone: None,
        }]
    );
}

#[test]
fn rechecking_a_local_source_searches_only_that_source_and_shows_its_new_hits() {
    let (mut w, g, index) = answered();
    w.send(Ev::SourceToggled {
        source: home(),
        checked: false,
    });
    w.drain_commands();
    w.send(Ev::SourceToggled {
        source: home(),
        checked: true,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RunLocalSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: home(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
        }]
    );
    assert!(
        w.view().rows.iter().all(|r| r.source == srv()),
        "no stale home Hits"
    );
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    assert!(w.view().rows.iter().any(|r| r.source == home()));
}

/// The queued commands without view-settings requests, which a Source toggle
/// can add (search-window/13).
fn searching_commands(w: &mut SearchWindow) -> Vec<Cmd> {
    w.drain_commands()
        .into_iter()
        .filter(|c| !matches!(c, Cmd::LoadViewSettings { .. }))
        .collect()
}

#[test]
fn checking_a_source_with_no_query_or_a_pending_search_emits_nothing() {
    let mut w = mixed();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    assert!(searching_commands(&mut w).is_empty());
    let (_g, _) = type_text(&mut w, "report");
    w.drain_commands();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    assert!(
        searching_commands(&mut w).is_empty(),
        "the pending timers will cover it"
    );
}

#[test]
fn index_updated_refreshes_only_that_database() {
    let (mut w, g, _) = answered();
    w.send(Ev::IndexUpdated { source: srv() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            time_zone: None,
        }]
    );
    w.send(Ev::IndexUpdated { source: home() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RunLocalSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: home(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
        }]
    );
}

#[test]
fn a_succeeded_local_update_refreshes_that_database_and_no_other() {
    let (mut w, g, _) = answered();
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Succeeded,
        now: at(9),
    });
    assert_eq!(
        searching_commands(&mut w),
        [Cmd::RunLocalSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: home(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
        }]
    );
    let before = w.view().rows.iter().filter(|r| r.source == srv()).count();
    assert!(before > 0);
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: vec![],
    });
    let rows = w.view().rows;
    assert_eq!(rows.iter().filter(|r| r.source == home()).count(), 0);
    assert_eq!(rows.iter().filter(|r| r.source == srv()).count(), before);
}

#[test]
fn a_local_update_ending_during_a_local_search_searches_again_after_the_answer() {
    let mut w = mixed();
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Succeeded,
        now: at(9),
    });
    assert!(searching_commands(&mut w).is_empty());
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: vec![],
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RunLocalSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: home(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
        }]
    );
}

#[test]
fn a_failed_or_cancelled_local_update_does_not_search_again() {
    let (mut w, _, _) = answered();
    for outcome in [UpdateOutcome::Failed, UpdateOutcome::Cancelled] {
        w.send(Ev::UpdateFinished {
            source: home(),
            outcome,
            now: at(9),
        });
        assert!(!w.drain_commands().iter().any(|c| matches!(
            c,
            Cmd::RunLocalSearch { .. } | Cmd::StartServerSearch { .. }
        )));
    }
}

#[test]
fn a_succeeded_local_update_of_an_unchecked_source_stays_without_hits() {
    let (mut w, _, _) = answered();
    w.send(Ev::SourceToggled {
        source: home(),
        checked: false,
    });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Succeeded,
        now: at(9),
    });
    assert!(searching_commands(&mut w).is_empty());
}

#[test]
fn a_succeeded_server_update_alone_does_not_search_the_server_twice() {
    // the Server's IndexUpdated is the one refresh per Index version
    let (mut w, _, _) = answered();
    w.send(Ev::UpdateFinished {
        source: srv(),
        outcome: UpdateOutcome::Succeeded,
        now: at(9),
    });
    assert!(searching_commands(&mut w).is_empty());
}

#[test]
fn index_updated_of_an_unchecked_source_or_without_a_query_does_nothing() {
    let (mut w, _, _) = answered();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    w.drain_commands();
    w.send(Ev::IndexUpdated { source: srv() });
    assert!(w.drain_commands().is_empty());
    let mut fresh = mixed();
    fresh.send(Ev::IndexUpdated { source: home() });
    assert!(fresh.drain_commands().is_empty());
}

#[test]
fn a_refresh_replaces_that_sources_hits_and_keeps_the_others() {
    let (mut w, g, index) = answered();
    let before = w.view().rows.len();
    w.send(Ev::IndexUpdated { source: srv() });
    w.send(page(g, 0, run(&index, "report")[..2].to_vec(), false));
    let rows = w.view().rows;
    assert_eq!(rows.iter().filter(|r| r.source == srv()).count(), 2);
    assert_eq!(
        rows.iter().filter(|r| r.source == home()).count(),
        before - 7
    );
}

// ---- Source health ----

fn typed_and_started(w: &mut SearchWindow, text: &str) -> u64 {
    let (g, _) = type_text(w, text);
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.drain_commands();
    g
}

#[test]
fn a_failing_server_search_keeps_other_hits_and_warns_in_status_bar_and_sidebar() {
    let index = fixture();
    let mut w = mixed();
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    let v = w.view();
    assert_eq!(v.rows.len(), 7, "the home Hits stay");
    assert_eq!(row_of(&w, &srv()).health, SourceHealth::Unreachable);
    assert_eq!(row_of(&w, &home()).health, SourceHealth::Reachable);
    let warning = v.warning.as_ref().expect("a warning");
    assert_eq!(warning.id, "warning-sources-unreachable");
    assert_eq!(warning.args, [("count", MessageArg::Number(1))]);
    assert!(v.status.is_some(), "the search is no longer pending");
    assert_eq!(
        w.drain_commands(),
        [Cmd::ScheduleHistoryPause {
            generation: g,
            delay_ms: 2000
        }],
        "no synced index, no fallback; only the History pause"
    );
}

#[test]
fn an_unreachable_source_with_a_synced_index_falls_back_to_it_and_the_warning_gives_its_age() {
    let index = fixture();
    let mut w = mixed();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(7200),
    });
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RunLocalSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
        }]
    );
    assert!(w.view().status.is_none(), "the fallback is still running");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: vec![],
    });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: srv(),
        hits: run(&index, "report"),
    });
    let v = w.view();
    assert_eq!(v.rows.len(), 7);
    assert_eq!(
        v.status.as_ref().unwrap().args,
        [("count", MessageArg::Number(7))],
        "counted from the Synced index"
    );
    let warning = v.warning.as_ref().unwrap();
    assert_eq!(warning.id, "warning-sources-unreachable-synced");
    assert_eq!(
        warning.args,
        [
            ("count", MessageArg::Number(1)),
            ("age", MessageArg::Number(2)),
            ("age_unit", MessageArg::Text("hours".into()))
        ]
    );
}

#[test]
fn later_searches_use_the_synced_index_while_the_server_stays_unreachable() {
    let mut w = mixed();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(60),
    });
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    w.drain_commands();
    let (g2, _) = type_text(&mut w, "reports");
    w.send(Ev::DebounceElapsed { generation: g2 });
    w.send(Ev::ServerPauseElapsed { generation: g2 });
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::RunLocalSearch {
        order: locate64_core::Order::Ranked,
        generation: g2,
        source: srv(),
        query: "reports".into(),
        parsed: Query::parse("reports").unwrap()
    }));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::StartServerSearch { .. }))
    );
}

#[test]
fn a_server_answering_again_clears_the_warning() {
    let mut w = mixed();
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    assert!(w.view().warning.is_some());
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Reachable,
    });
    assert!(w.view().warning.is_none());
    assert_eq!(row_of(&w, &srv()).health, SourceHealth::Reachable);
}

#[test]
fn an_unchecked_unreachable_source_raises_no_warning_but_keeps_its_sidebar_health() {
    let mut w = mixed();
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Unreachable,
    });
    assert!(w.view().warning.is_some());
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    assert!(w.view().warning.is_none());
    assert_eq!(row_of(&w, &srv()).health, SourceHealth::Unreachable);
}

#[test]
fn a_stale_failure_is_ignored() {
    let mut w = mixed();
    let g = typed_and_started(&mut w, "report");
    type_text(&mut w, "reports");
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    assert_eq!(row_of(&w, &srv()).health, SourceHealth::Reachable);
}

#[test]
fn rechecking_a_server_after_typing_while_it_was_unchecked_schedules_its_pause() {
    let mut w = mixed();
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: false,
    });
    let (g, cmds) = type_text(&mut w, "report");
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::ScheduleServerPause { .. }))
    );
    w.send(Ev::SourceToggled {
        source: srv(),
        checked: true,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::ScheduleServerPause {
            generation: g,
            delay_ms: 400
        }]
    );
    w.send(Ev::ServerPauseElapsed { generation: g });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            time_zone: None,
        }]
    );
}

#[test]
fn a_server_row_carries_its_servers_label_so_databases_group_under_it() {
    let w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("work-a", "Work", "a"),
            Source::server("work-b", "Work", "b"),
        ],
        Platform::default(),
    );
    let labels: Vec<_> = w
        .view()
        .sidebar
        .rows
        .into_iter()
        .map(|r| r.server)
        .collect();
    assert_eq!(
        labels,
        [None, Some("Work".to_string()), Some("Work".to_string())]
    );
}

#[test]
fn an_index_updated_during_a_running_search_refreshes_when_it_answers() {
    let mut w = mixed();
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::IndexUpdated { source: srv() });
    assert!(w.drain_commands().is_empty(), "not restarted while running");
    w.send(page(g, 0, vec![], false));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            time_zone: None,
        }]
    );
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert!(w.drain_commands().is_empty(), "refreshed once");
}

#[test]
fn an_index_updated_during_a_local_search_refreshes_when_it_answers() {
    let mut w = mixed();
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::IndexUpdated { source: home() });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: vec![],
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RunLocalSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: home(),
            query: "report".into(),
            parsed: Query::parse("report").unwrap()
        }]
    );
}

#[test]
fn a_source_turning_reachable_again_is_searched_again() {
    let (mut w, g, _) = answered();
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Unreachable,
    });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Reachable,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            time_zone: None,
        }]
    );
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Reachable,
    });
    assert!(w.drain_commands().is_empty(), "only on the change");
}

#[test]
fn ages_are_bucketed_into_minutes_hours_or_days() {
    let mut w = mixed();
    let cases = [
        (59, 0, "minutes"),
        (120, 2, "minutes"),
        (3600, 1, "hours"),
        (86_399, 23, "hours"),
        (172_800, 2, "days"),
    ];
    for (secs, age, unit) in cases {
        w.send(Ev::LastSyncedChanged {
            source: srv(),
            age_secs: Some(secs),
        });
        assert_eq!(
            row_of(&w, &srv()).last_synced.unwrap().args,
            [
                ("age", MessageArg::Number(age)),
                ("age_unit", MessageArg::Text(unit.into()))
            ],
            "{secs}s"
        );
    }
}

fn report(source: &SourceId, files: u64, previous: Option<u64>, secs: u64) -> Ev {
    Ev::UpdateProgressReported {
        source: source.clone(),
        report: scan_report(files, previous, secs),
    }
}

#[test]
fn a_sidebar_row_shows_the_compact_update_line() {
    let mut w = mixed();
    assert!(row_of(&w, &home()).update.can_start);
    w.send(report(&home(), 400, Some(1000), 5));
    let row = row_of(&w, &home());
    assert_eq!(row.update.line.unwrap().id, "update-compact-estimate");
    assert!(row.update.can_stop && !row.update.can_start);
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Succeeded,
        now: at(6),
    });
    assert_eq!(row_of(&w, &home()).update.line, None);
}

#[test]
fn update_now_on_a_row_starts_it_and_shows_queued() {
    let mut w = mixed();
    w.send(Ev::UpdateRequested { source: home() });
    assert_eq!(w.drain_commands(), [Cmd::StartUpdate { source: home() }]);
    assert_eq!(row_of(&w, &home()).update.line.unwrap().id, "update-queued");
    w.send(Ev::UpdateRequested { source: home() });
    assert_eq!(w.drain_commands(), []);
}

#[test]
fn update_all_queues_every_idle_local_database_and_no_server_one() {
    let mut w = SearchWindow::new(
        vec![
            Source::local("a"),
            Source::local("b"),
            Source::local("c"),
            Source::server("srv", "Work", "media"),
        ],
        Platform::default(),
    );
    assert!(w.view().sidebar.can_update_all);
    w.send(report(&SourceId::new("b"), 1, None, 1));
    w.send(Ev::UpdateAllRequested);
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::StartUpdate {
                source: SourceId::new("a")
            },
            Cmd::StartUpdate {
                source: SourceId::new("c")
            },
        ]
    );
    assert!(!w.view().sidebar.can_update_all);
}

#[test]
fn stop_on_a_queued_row_dequeues_and_on_a_running_row_stops() {
    let mut w = mixed();
    w.send(Ev::UpdateRequested { source: home() });
    w.drain_commands();
    w.send(Ev::UpdateStopRequested { source: home() });
    assert_eq!(w.drain_commands(), [Cmd::StopUpdate { source: home() }]);
    assert_eq!(row_of(&w, &home()).update.line, None);
    w.send(report(&home(), 5, None, 1));
    w.send(Ev::UpdateStopRequested { source: home() });
    assert_eq!(w.drain_commands(), [Cmd::StopUpdate { source: home() }]);
    assert_eq!(
        row_of(&w, &home()).update.line.unwrap().id,
        "update-stopping"
    );
    // nothing to stop on an idle row
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Cancelled,
        now: at(2),
    });
    w.drain_commands();
    w.send(Ev::UpdateStopRequested { source: home() });
    assert_eq!(w.drain_commands(), []);
}

#[test]
fn the_row_asks_for_confirmation_only_after_a_minute() {
    let mut w = mixed();
    w.send(report(&home(), 5, None, 60));
    assert!(!row_of(&w, &home()).update.stop_needs_confirmation);
    w.send(report(&home(), 6, None, 61));
    assert!(row_of(&w, &home()).update.stop_needs_confirmation);
}

#[test]
fn non_admin_server_rows_show_the_phase_and_no_controls_until_the_admin_signs_in() {
    let mut w = mixed();
    w.send(Ev::UpdatePhaseReported {
        source: srv(),
        phase: UpdatePhase::Writing,
    });
    let row = row_of(&w, &srv());
    assert_eq!(row.update.line.unwrap().id, "update-phase-writing");
    assert!(!row.update.can_start && !row.update.can_stop);
    w.send(Ev::UpdateRequested { source: srv() });
    w.send(Ev::UpdateStopRequested { source: srv() });
    assert_eq!(w.drain_commands(), []);
    w.send(Ev::UpdateFinished {
        source: srv(),
        outcome: UpdateOutcome::Succeeded,
        now: at(1),
    });
    w.send(Ev::ServerAdminChanged {
        server: "Work".into(),
        admin: true,
    });
    assert!(row_of(&w, &srv()).update.can_start);
    w.send(Ev::UpdateRequested { source: srv() });
    assert_eq!(w.drain_commands(), [Cmd::StartUpdate { source: srv() }]);
}

#[test]
fn finishing_notifies_for_a_failure_and_a_long_hand_started_update_only() {
    let mut w = mixed();
    w.send(report(&home(), 5, None, 1));
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Failed,
        now: at(2),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::NotifyUpdate {
            server: None,
            source: home(),
            outcome: UpdateOutcome::Failed
        }]
    );
    // timer-started: silent
    w.send(report(&home(), 5, None, 1));
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Succeeded,
        now: at(100),
    });
    assert_eq!(w.drain_commands(), []);
    // by hand, 31 s
    w.send(Ev::UpdateRequested { source: home() });
    w.drain_commands();
    w.send(report(&home(), 5, None, 1));
    w.send(Ev::UpdateFinished {
        source: home(),
        outcome: UpdateOutcome::Succeeded,
        now: at(31),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::NotifyUpdate {
            server: None,
            source: home(),
            outcome: UpdateOutcome::Succeeded
        }]
    );
}

#[test]
fn a_server_back_during_its_synced_fallback_is_searched_after_the_fallback_answers() {
    let mut w = mixed();
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(60),
    });
    let g = typed_and_started(&mut w, "report");
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    w.drain_commands();
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Reachable,
    });
    assert!(w.drain_commands().is_empty(), "not while the fallback runs");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: srv(),
        hits: vec![],
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartServerSearch {
            order: locate64_core::Order::Ranked,
            generation: g,
            source: srv(),
            query: "report".into(),
            time_zone: None,
        }]
    );
}

#[test]
fn the_sidebar_groups_local_sources_first_then_one_group_per_server() {
    let w = SearchWindow::new(
        vec![
            Source::server("a@x", "http://x", "a"),
            Source::local("home"),
            Source::server("b@y", "http://y", "b"),
            Source::server("c@x", "http://x", "c"),
        ],
        Platform::default(),
    );
    let groups = w.view().sidebar.groups;
    let shape: Vec<(Option<&str>, Vec<&str>)> = groups
        .iter()
        .map(|g| {
            (
                g.server.as_deref(),
                g.rows.iter().map(|r| r.display_name.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            (None, vec!["home"]),
            (Some("http://x"), vec!["a", "c"]),
            (Some("http://y"), vec!["b"]),
        ]
    );
}

#[test]
fn a_hit_row_names_its_source_for_the_source_column() {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("m@s", "srv.test", "media"),
        ],
        Platform::default(),
    );
    let sid = SourceId::new("m@s");
    w.send(Ev::QueryChanged("a".into()));
    let gen_ = match w.drain_commands().as_slice() {
        [Cmd::ScheduleDebounce { generation, .. }, ..] => *generation,
        other => panic!("{other:?}"),
    };
    w.send(Ev::DebounceElapsed { generation: gen_ });
    w.send(Ev::ServerPauseElapsed { generation: gen_ });
    let hits = run(&index_of(vec![file("/a", 1, 1)]), "a");
    w.send(Ev::LocalHitsReceived {
        generation: gen_,
        capped: false,
        source: SourceId::new("home"),
        hits: hits.clone(),
    });
    w.send(Ev::ServerPageReceived {
        generation: gen_,
        source: sid,
        offset: 0,
        hits,
        total: 1,
        capped: false,
    });
    let mut names: Vec<String> = w
        .view()
        .rows
        .iter()
        .map(|r| r.source_name.to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["home", "media (srv.test)"]);
}

// ---- status bar, Hit cap and malformed Queries (search-window/02) ----

fn show_local_hits(w: &mut SearchWindow, text: &str, hits: Vec<Hit>, capped: bool) -> u64 {
    let generation = type_and_debounce(w, text);
    w.drain_commands();
    w.send(Ev::LocalHitsReceived {
        generation,
        source: home(),
        hits,
        capped,
    });
    generation
}

#[test]
fn a_capped_local_result_shows_the_capped_status_and_is_not_complete() {
    let index = fixture();
    let mut w = window();
    show_local_hits(&mut w, "report", run(&index, "report"), true);
    let v = w.view();
    let status = v.status.unwrap();
    assert_eq!(status.id, "status-hit-count-capped");
    assert_eq!(status.args, [("cap", MessageArg::Number(10_000))]);
    assert!(!v.complete);
}

#[test]
fn an_uncapped_result_is_complete() {
    let index = fixture();
    let mut w = window();
    show_local_hits(&mut w, "report", run(&index, "report"), false);
    let v = w.view();
    assert_eq!(v.status.unwrap().id, "status-hit-count");
    assert!(v.complete);
}

#[test]
fn the_time_taken_is_the_slowest_sources_reported_time() {
    let index = fixture();
    let mut w = SearchWindow::new(
        vec![Source::local("home"), Source::local("work")],
        Platform::default(),
    );
    let g = type_and_debounce(&mut w, "report");
    assert_eq!(w.view().elapsed_ms, None);
    for (id, ms) in [("home", 12), ("work", 30)] {
        w.send(Ev::SearchTimed {
            generation: g,
            source: SourceId::new(id),
            elapsed_ms: ms,
        });
        w.send(Ev::LocalHitsReceived {
            generation: g,
            source: SourceId::new(id),
            hits: run(&index, "report"),
            capped: false,
        });
    }
    assert_eq!(w.view().elapsed_ms, Some(30));
}

#[test]
fn a_stale_timing_is_ignored() {
    let mut w = window();
    let old = type_and_debounce(&mut w, "report");
    type_and_debounce(&mut w, "reports");
    w.send(Ev::SearchTimed {
        generation: old,
        source: home(),
        elapsed_ms: 5,
    });
    assert_eq!(w.view().elapsed_ms, None);
}

#[test]
fn a_malformed_query_shows_an_error_and_keeps_the_previous_hits() {
    let index = fixture();
    let mut w = window();
    show_local_hits(&mut w, "report", run(&index, "report"), false);
    let before = row_paths(&w);
    w.drain_commands();
    w.send(Ev::QueryChanged("report (".into()));
    let v = w.view();
    assert_eq!(v.query, "report (");
    let error = v.query_error.expect("parse error");
    assert_eq!(error.id, "query-error-unclosed-paren");
    assert_eq!(error.args, [("position", MessageArg::Number(7))]);
    assert_eq!(row_paths(&w), before);
    assert!(v.status.is_some(), "the previous status stays");
    assert!(w.drain_commands().is_empty(), "no search for a bad Query");
}

#[test]
fn a_bad_size_value_is_a_query_error_and_fixing_it_clears_the_error() {
    let index = fixture();
    let mut w = window();
    show_local_hits(&mut w, "report", run(&index, "report"), false);
    w.send(Ev::QueryChanged("report size:abc".into()));
    assert!(w.view().query_error.is_some());
    w.send(Ev::QueryChanged("reports".into()));
    assert_eq!(w.view().query_error, None);
    assert!(matches!(
        w.drain_commands().last(),
        Some(Cmd::ScheduleDebounce { .. })
    ));
}

#[test]
fn clearing_a_malformed_query_returns_to_the_start_panel_without_error() {
    let mut w = window();
    w.send(Ev::QueryChanged("(".into()));
    assert!(w.view().query_error.is_some());
    w.send(Ev::QueryChanged("".into()));
    let v = w.view();
    assert_eq!(v.query_error, None);
    assert_eq!(v.mode, Mode::StartPanel);
}

#[test]
fn zero_hits_say_no_hits_and_name_the_searched_sources() {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("m", "srv.test", "media"),
        ],
        Platform::default(),
    );
    w.send(Ev::SourceToggled {
        source: SourceId::new("m"),
        checked: false,
    });
    show_local_hits(&mut w, "zzz", vec![], false);
    let notice = w.view().notice.expect("notice");
    assert_eq!(notice.id, "notice-no-hits");
    assert_eq!(
        notice.args,
        [("sources", MessageArg::List(vec!["home".into()]))]
    );
}

#[test]
fn no_notice_while_the_search_is_pending_or_hits_exist() {
    let index = fixture();
    let mut w = window();
    type_and_debounce(&mut w, "report");
    assert_eq!(w.view().notice, None);
    let g = w.view(); // keep the borrow checker simple
    drop(g);
    show_local_hits(&mut w, "report", run(&index, "report"), false);
    assert_eq!(w.view().notice, None);
}

#[test]
fn with_no_source_checked_the_window_says_so() {
    let mut w = window();
    w.send(Ev::SourceToggled {
        source: home(),
        checked: false,
    });
    w.send(Ev::QueryChanged("report".into()));
    assert_eq!(w.view().notice.unwrap().id, "notice-no-source-selected");
}

#[test]
fn without_any_source_the_window_says_no_databases() {
    let mut w = SearchWindow::new(vec![], Platform::default());
    w.send(Ev::QueryChanged("report".into()));
    assert_eq!(w.view().notice.unwrap().id, "notice-no-databases");
}

#[test]
fn the_start_panel_has_no_notice() {
    assert_eq!(window().view().notice, None);
}

#[test]
fn an_unfinished_search_is_not_complete_and_neither_is_the_start_panel() {
    let index = fixture();
    let mut w = window();
    assert!(!w.view().complete, "start panel");
    let g = type_and_debounce(&mut w, "report");
    assert!(!w.view().complete, "pending");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "report"),
        capped: false,
    });
    assert!(w.view().complete);
}

#[test]
fn no_hits_names_only_sources_that_answered() {
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "zzz");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: vec![],
        capped: false,
    });
    w.send(Ev::ServerSearchFailed {
        generation: g,
        source: srv(),
    });
    assert_eq!(
        w.view().notice.unwrap().args,
        [("sources", MessageArg::List(vec!["home".into()]))]
    );
}

#[test]
fn a_timing_arriving_first_does_not_clear_the_previous_hits() {
    let index = fixture();
    let mut w = window();
    show_local_hits(&mut w, "report", run(&index, "report"), false);
    let before = row_paths(&w);
    let g = type_and_debounce(&mut w, "reports");
    w.send(Ev::SearchTimed {
        generation: g,
        source: home(),
        elapsed_ms: 3,
    });
    assert_eq!(row_paths(&w), before);
    w.send(Ev::LocalHitsReceived {
        generation: g,
        source: home(),
        hits: run(&index, "reports"),
        capped: false,
    });
    assert_eq!(w.view().elapsed_ms, Some(3));
}

#[test]
fn query_error_positions_count_characters_not_bytes() {
    let mut w = window();
    w.send(Ev::QueryChanged("\u{fc}\u{fc} (a".into()));
    let error = w.view().query_error.unwrap();
    assert_eq!(error.id, "query-error-unclosed-paren");
    assert_eq!(error.args, [("position", MessageArg::Number(3))]);
}

#[test]
fn query_errors_have_a_message_id_per_kind() {
    for (text, id) in [
        ("size:abc", "query-error-invalid-size"),
        ("modified:zzz", "query-error-invalid-date"),
        ("\"abc", "query-error-unterminated-quote"),
        ("()", "query-error-empty-parens"),
    ] {
        let mut w = window();
        w.send(Ev::QueryChanged(text.into()));
        assert_eq!(w.view().query_error.expect(text).id, id, "{text}");
    }
}

#[test]
fn a_sidebar_group_is_unreachable_when_all_its_sources_are() {
    use locate64_core::search_window::{SearchWindowEvent as Ev, SourceHealth, SourceId};
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("a@x", "http://x", "a"),
            Source::server("c@x", "http://x", "c"),
            Source::server("b@y", "http://y", "b"),
        ],
        Platform::default(),
    );
    for id in ["a@x", "c@x", "b@y"] {
        w.send(Ev::SourceHealthChanged {
            source: SourceId::new(id),
            health: SourceHealth::Unreachable,
        });
    }
    w.send(Ev::SourceHealthChanged {
        source: SourceId::new("b@y"),
        health: SourceHealth::Reachable,
    });
    let down: Vec<bool> = w
        .view()
        .sidebar
        .groups
        .iter()
        .map(|g| g.unreachable)
        .collect();
    assert_eq!(down, [false, true, false]);
}

fn syncing_window() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("srv", "Work", "media").marked_for_sync(),
            Source::server("other", "Work", "other"),
        ],
        Platform::default(),
    )
}

#[test]
fn only_a_database_marked_for_syncing_offers_sync_now() {
    let w = syncing_window();
    let offers = |id: &str| row_of(&w, &SourceId::new(id)).can_sync_now;
    assert!(offers("srv"));
    assert!(!offers("other"), "not marked");
    assert!(!offers("home"), "a local Database has nothing to sync");
}

#[test]
fn a_guest_servers_databases_are_never_syncable() {
    let w = SearchWindow::new(
        vec![
            Source::server("srv", "Public", "media")
                .marked_for_sync()
                .as_guest(),
        ],
        Platform::default(),
    );
    assert!(!row_of(&w, &srv()).can_sync_now);
}

#[test]
fn choosing_sync_now_asks_the_host_to_sync_that_database() {
    let mut w = syncing_window();
    w.send(Ev::SyncNowRequested { source: srv() });
    assert_eq!(w.drain_commands(), [Cmd::SyncNow { source: srv() }]);
    // pressing it again while the sync runs is the host's to coalesce
    w.send(Ev::SyncNowRequested { source: srv() });
    assert_eq!(w.drain_commands(), [Cmd::SyncNow { source: srv() }]);
}

#[test]
fn sync_now_on_a_row_that_does_not_offer_it_does_nothing() {
    let mut w = syncing_window();
    for id in ["other", "home", "nope"] {
        w.send(Ev::SyncNowRequested {
            source: SourceId::new(id),
        });
    }
    assert_eq!(w.drain_commands(), []);
}

#[test]
fn the_row_shows_the_sync_progress_and_then_the_new_last_synced() {
    let mut w = syncing_window();
    w.send(Ev::SyncProgressChanged {
        source: srv(),
        percent: Some(40),
    });
    let line = row_of(&w, &srv()).sync_line.expect("a progress line");
    assert_eq!(line.id, "sidebar-syncing");
    assert_eq!(line.args, vec![("percent", MessageArg::Number(40))]);
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(0),
    });
    w.send(Ev::SyncFinished { source: srv() });
    let row = row_of(&w, &srv());
    assert_eq!(row.sync_line, None);
    assert_eq!(row.last_synced.unwrap().id, "sidebar-last-synced");
}

#[test]
fn a_failed_sync_says_so_on_the_row_until_the_next_sync_runs_or_ends() {
    let mut w = syncing_window();
    let progress = |percent| Ev::SyncProgressChanged {
        source: srv(),
        percent,
    };
    w.send(Ev::LastSyncedChanged {
        source: srv(),
        age_secs: Some(600),
    });
    w.send(progress(Some(0)));
    w.send(Ev::SyncFailed { source: srv() });
    let row = row_of(&w, &srv());
    assert_eq!(row.sync_line.unwrap().id, "sidebar-sync-failed");
    assert_eq!(row.last_synced.unwrap().id, "sidebar-last-synced");
    assert_eq!(
        row.health,
        locate64_core::search_window::SourceHealth::Reachable
    );
    w.send(progress(Some(10)));
    assert_eq!(row_of(&w, &srv()).sync_line.unwrap().id, "sidebar-syncing");
    w.send(Ev::SyncFinished { source: srv() });
    assert_eq!(row_of(&w, &srv()).sync_line, None);
}

#[test]
fn the_web_never_emits_sync_now_whether_or_not_it_searches_locally() {
    for local_search in [false, true] {
        let mut w = SearchWindow::new(
            vec![Source::server("srv", "Work", "media").marked_for_sync()],
            Platform {
                web: true,
                local_search,
                ..Platform::default()
            },
        );
        assert!(!row_of(&w, &srv()).can_sync_now);
        w.send(Ev::SyncNowRequested { source: srv() });
        assert_eq!(w.drain_commands(), [], "local_search {local_search}");
    }
}

#[test]
fn the_web_row_has_no_sync_line_even_while_it_syncs_locally() {
    let mut w = SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform {
            web: true,
            local_search: true,
            ..Platform::default()
        },
    );
    w.send(Ev::SearchLocallyRestored {
        source: srv(),
        age_secs: Some(5),
    });
    w.send(Ev::SyncProgressChanged {
        source: srv(),
        percent: Some(30),
    });
    let row = row_of(&w, &srv());
    assert_eq!(row.sync_progress, Some(30));
    assert_eq!(row.sync_line, None);
    w.send(Ev::SyncFailed { source: srv() });
    assert_eq!(row_of(&w, &srv()).sync_line, None);
}

// -- searching flag (web-ui-polish/03) --

#[test]
fn searching_is_false_in_the_start_panel_and_true_from_the_keystroke_until_the_answer() {
    let index = fixture();
    let mut w = window();
    assert!(!w.view().searching);
    let (g, _) = type_text(&mut w, "report");
    assert!(w.view().searching, "debounce included");
    w.send(Ev::DebounceElapsed { generation: g });
    assert!(w.view().searching, "search running");
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    assert!(!w.view().searching);
    w.send(Ev::QueryChanged(String::new()));
    assert!(!w.view().searching, "back in the Start panel");
}

#[test]
fn searching_stays_until_both_sources_have_answered() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "report");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: run(&index, "report"),
    });
    assert!(w.view().searching, "Server pause still scheduled");
    w.send(Ev::ServerPauseElapsed { generation: g });
    assert!(w.view().searching, "Server search running");
    w.send(page(g, 0, run(&index, "report"), false));
    assert!(w.view().searching, "pages arrived, search not finished");
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert!(!w.view().searching);
}

#[test]
fn searching_ends_when_the_server_search_fails() {
    let mut w = SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::EnterPressed);
    assert!(w.view().searching);
    w.send(Ev::ServerSearchFailed {
        generation: 1,
        source: srv(),
    });
    assert!(!w.view().searching);
}

#[test]
fn searching_lasts_through_a_streams_hits_and_ends_at_its_finish() {
    let (mut w, g) = streaming_window();
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: run(&fixture(), "report"),
    });
    assert!(w.view().searching, "Hits received, stream still running");
    w.send(Ev::StreamTrailerReceived {
        generation: g,
        source: srv(),
        total: 1,
        capped: false,
        complete: true,
    });
    assert!(!w.view().searching);
}

#[test]
fn searching_ends_when_a_stream_is_cancelled() {
    let (mut w, _) = streaming_window();
    assert!(w.view().searching, "streaming");
    w.send(Ev::StreamCancelRequested);
    assert!(!w.view().searching);
}

/// A Server-only window with a started stream; returns the generation.
fn streaming_window() -> (SearchWindow, u64) {
    let mut w = SearchWindow::new(
        vec![Source::server("srv", "Work", "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::EnterPressed);
    w.send(Ev::StreamStarted {
        generation: 1,
        source: srv(),
    });
    (w, 1)
}

// ---- The Server's Databases change while the window is open (web-ui-polish/04) ----

fn listed(names: &[&str]) -> Vec<locate64_core::search_window::ListedDatabase> {
    names
        .iter()
        .map(|n| locate64_core::search_window::ListedDatabase {
            id: SourceId::new(*n),
            display_name: n.to_string(),
            marked_for_sync: false,
        })
        .collect()
}

fn listed_marked(
    names: &[&str],
    marked: &[&str],
) -> Vec<locate64_core::search_window::ListedDatabase> {
    let mut all = listed(names);
    for db in &mut all {
        db.marked_for_sync = marked.contains(&db.display_name.as_str());
    }
    all
}

#[test]
fn a_database_marked_for_syncing_while_the_window_is_open_offers_sync_now_at_once() {
    let mut w = mixed();
    let offers = |w: &SearchWindow| row_of(w, &SourceId::new("srv")).can_sync_now;
    assert!(!offers(&w));
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: listed_marked(&["srv"], &["srv"]),
    });
    assert!(offers(&w), "marked: Sync now is offered");
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: listed_marked(&["srv"], &[]),
    });
    assert!(!offers(&w), "unmarked: Sync now is gone");
}

#[test]
fn a_database_that_joins_marked_offers_sync_now() {
    let mut w = mixed();
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: listed_marked(&["srv", "photos"], &["photos"]),
    });
    assert!(row_of(&w, &SourceId::new("photos")).can_sync_now);
}

fn sidebar_ids(w: &SearchWindow) -> Vec<(String, bool)> {
    w.view()
        .sidebar
        .rows
        .iter()
        .map(|r| (r.source.as_str().to_string(), r.checked))
        .collect()
}

#[test]
fn a_new_database_of_a_server_joins_the_sidebar_checked() {
    let mut w = mixed();
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: listed(&["media", "photos"]),
    });
    assert_eq!(
        sidebar_ids(&w),
        [
            ("home".into(), true),
            ("media".into(), true),
            ("photos".into(), true)
        ]
    );
    let row = row_of(&w, &SourceId::new("photos"));
    assert_eq!(row.server.as_deref(), Some("Work"));
}

#[test]
fn a_new_database_is_searched_at_once_when_a_search_is_showing() {
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "z");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.drain_commands();
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: listed(&["media", "photos"]),
    });
    let cmds = w.drain_commands();
    assert!(
        cmds.iter().any(
            |c| matches!(c, Cmd::StartServerSearch { source, .. } if source.as_str() == "photos")
        ),
        "{cmds:?}"
    );
}

#[test]
fn a_database_of_a_guest_server_with_no_kept_source_is_still_the_guests() {
    let mut w = mixed();
    w.send(Ev::ServerAdminChanged {
        server: "Work".into(),
        admin: true,
    });
    // the Guest's Server lists nothing, then one Database
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: true,
        databases: vec![],
    });
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: true,
        databases: listed(&["photos"]),
    });
    assert!(!row_of(&w, &SourceId::new("photos")).update.can_start);
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: listed(&["photos", "docs"]),
    });
    assert!(row_of(&w, &SourceId::new("docs")).update.can_start);
}

#[test]
fn a_removed_database_leaves_the_sidebar_and_its_hits_go() {
    let index = fixture();
    let mut w = mixed();
    let (g, _) = type_text(&mut w, "z");
    w.send(Ev::DebounceElapsed { generation: g });
    w.send(Ev::ServerPauseElapsed { generation: g });
    w.send(Ev::LocalHitsReceived {
        generation: g,
        capped: false,
        source: home(),
        hits: run(&index, "z"),
    });
    w.send(page(g, 0, run(&index, "z"), false));
    assert_eq!(w.view().rows.len(), 2);
    w.drain_commands();
    w.send(Ev::ServerDatabasesChanged {
        server: "Work".into(),
        guest: false,
        databases: vec![],
    });
    assert_eq!(sidebar_ids(&w), [("home".into(), true)]);
    assert_eq!(w.view().rows.len(), 1);
    assert_eq!(w.view().rows[0].source, home());
    // the running search of the removed Database is cancelled
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::CancelServerSearch { source, .. } if *source == srv()))
    );
}

#[test]
fn databases_of_other_servers_and_unchanged_ones_keep_their_state() {
    let mut w = SearchWindow::new(
        vec![
            Source::server("a", "One", "a"),
            Source::server("b", "Two", "b"),
        ],
        Platform::default(),
    );
    w.send(Ev::SourceToggled {
        source: SourceId::new("a"),
        checked: false,
    });
    w.send(Ev::ServerDatabasesChanged {
        server: "One".into(),
        guest: false,
        databases: listed(&["a", "c"]),
    });
    assert_eq!(
        sidebar_ids(&w),
        [("a".into(), false), ("c".into(), true), ("b".into(), true)]
    );
}
