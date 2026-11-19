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
