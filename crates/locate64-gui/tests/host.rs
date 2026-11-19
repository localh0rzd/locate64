use locate64_core::search_window::{
    Mode, Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, SourceId,
};
use locate64_core::{Config, update};
use locate64_gui::LocalSearcher;
use locate64_gui::format::{empty_state_text, row_cells};

struct Setup {
    _tree: tempfile::TempDir,
    data: tempfile::TempDir,
    config: Config,
}

fn setup(update_first: bool) -> Setup {
    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("report.txt"), "x").unwrap();
    std::fs::write(tree.path().join("other.txt"), "x").unwrap();
    let data = tempfile::tempdir().unwrap();
    let toml = format!(
        "[databases.home]\n[[databases.home.roots]]\nscan_path = '{}'\n",
        tree.path().display()
    );
    let config = Config::parse(&toml).unwrap();
    if update_first {
        update(config.database("home").unwrap(), data.path()).unwrap();
    }
    Setup {
        _tree: tree,
        data,
        config,
    }
}

/// Plays the host: executes commands until the model has nothing more to ask.
fn settle(w: &mut SearchWindow, searcher: &LocalSearcher) {
    let mut pending = w.drain_commands();
    while let Some(cmd) = pending.pop() {
        let event = match cmd {
            Cmd::ScheduleDebounce { generation, .. } => Some(Ev::DebounceElapsed { generation }),
            Cmd::RunLocalSearch {
                generation,
                source,
                query,
            } => searcher.run(generation, &source, &query),
            // This host has only local Sources.
            Cmd::ScheduleServerPause { .. }
            | Cmd::StartServerSearch { .. }
            | Cmd::CancelServerSearch { .. } => None,
        };
        if let Some(event) = event {
            w.send(event);
        }
        pending.extend(w.drain_commands());
    }
}

fn window(searcher: &LocalSearcher) -> SearchWindow {
    SearchWindow::new(searcher.sources(), Platform::default())
}

#[test]
fn searcher_has_one_source_per_configured_database() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    assert_eq!(searcher.sources().len(), 1);
}

#[test]
fn typing_then_debounce_then_search_shows_local_hits_as_cells() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let mut w = window(&searcher);

    w.send(Ev::QueryChanged("report".into()));
    settle(&mut w, &searcher);

    let view = w.view();
    assert_eq!(view.mode, Mode::Results);
    assert_eq!(view.rows.len(), 1);
    let cells = row_cells(&view.rows[0]);
    assert_eq!(cells.name, "report.txt");
    assert!(cells.path.ends_with("/report.txt"));
    assert_eq!(cells.size, "1 B");
}

#[test]
fn never_updated_database_yields_no_hits_instead_of_failing() {
    let s = setup(false);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let mut w = window(&searcher);
    w.send(Ev::QueryChanged("report".into()));
    settle(&mut w, &searcher);
    assert!(w.view().rows.is_empty());
}

#[test]
fn unparsable_query_yields_no_hits() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let mut w = window(&searcher);
    w.send(Ev::QueryChanged("/(unclosed/".into()));
    settle(&mut w, &searcher);
    assert!(w.view().rows.is_empty());
}

#[test]
fn no_hits_message_waits_for_the_search_to_return() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let mut w = window(&searcher);
    assert_eq!(empty_state_text(&w.view(), 1), Some("Type to search"));

    w.send(Ev::QueryChanged("nomatchatall".into()));
    assert_eq!(empty_state_text(&w.view(), 1), None, "search still pending");

    settle(&mut w, &searcher);
    assert_eq!(empty_state_text(&w.view(), 1), Some("No Hits"));
}

#[test]
fn a_superseded_search_is_not_run() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let source = SourceId::new("home");
    searcher.supersede_before(2);
    assert!(searcher.run(1, &source, "report").is_none());
    assert!(searcher.run(2, &source, "report").is_some());
}

#[test]
fn a_config_without_databases_says_so_when_typing() {
    let searcher = LocalSearcher::open(
        std::path::Path::new("/nonexistent"),
        &Config::parse("").unwrap(),
    );
    let mut w = window(&searcher);
    w.send(Ev::QueryChanged("report".into()));
    assert_eq!(
        empty_state_text(&w.view(), searcher.sources().len()),
        Some("No Databases configured")
    );
}
