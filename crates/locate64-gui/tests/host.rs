use locate64_core::search_window::LOCAL_HIT_LIMIT;
use locate64_core::search_window::{
    Mode, Platform, SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, SourceId,
};
use locate64_core::{Config, Direction, Order, Query, SortKey, update};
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
            Cmd::ScheduleWork {} => Some(Ev::WorkTick),
            Cmd::RunLocalSearch {
                generation,
                source,
                parsed,
                order,
                ..
            } => {
                for event in searcher.run(generation, &source, &parsed, order) {
                    w.send(event);
                }
                None
            }
            // This host has only local Sources.
            Cmd::ScheduleServerPause { .. }
            | Cmd::StartServerSearch { .. }
            | Cmd::CancelServerSearch { .. } => None,
            // No selection events are sent in these tests.
            Cmd::CheckPathsExist { .. }
            | Cmd::Open { .. }
            | Cmd::OpenFolder { .. }
            | Cmd::OpenWith { .. }
            | Cmd::CopyToClipboard { .. }
            | Cmd::CopyAsFile { .. }
            | Cmd::DragOut { .. }
            | Cmd::ShellMenu { .. }
            | Cmd::Download { .. }
            | Cmd::CopyLink { .. }
            | Cmd::CopyHitLinks { .. }
            | Cmd::OpenUrl { .. }
            | Cmd::AddWebLink { .. }
            | Cmd::OpenAddFolder { .. }
            | Cmd::AppendHistory { .. }
            | Cmd::StoreHistory { .. }
            | Cmd::ScheduleHistoryPause { .. }
            | Cmd::SaveSearch { .. }
            | Cmd::LoadViewSettings { .. }
            | Cmd::LoadAccountSavedSearches { .. }
            | Cmd::PersistViewSettings { .. }
            // TODO(search-window/16): web-only commands, never sent to the native GUI.
            | Cmd::EstimateStorage { .. }
            | Cmd::LookUpExportSize { .. }
            | Cmd::PersistSearchLocally { .. }
            | Cmd::SyncSource { .. }
            | Cmd::CancelSync { .. }
            | Cmd::DiscardSyncedIndex { .. }
            | Cmd::SetLanguage { .. }
            | Cmd::UserMenuAction { .. }
            | Cmd::SignInForHitLink { .. }
            | Cmd::OpenSettings { .. } => None,
            // Syncs run in the host service (sync_host.rs), not in this test host.
            Cmd::SyncNow { .. } => None,
            // Updates run in the host service (update_host.rs), not in this test host.
            Cmd::StartUpdate { .. } | Cmd::StopUpdate { .. } | Cmd::NotifyUpdate { .. } => None,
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
    assert_eq!(view.rows[0].hit.name(), "report.txt");
    assert!(view.rows[0].path.ends_with("/report.txt"));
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
    assert_eq!(
        empty_state_text(&w.view()),
        None,
        "the Start panel shows instead"
    );

    w.send(Ev::QueryChanged("nomatchatall".into()));
    assert_eq!(empty_state_text(&w.view()), None, "search still pending");

    settle(&mut w, &searcher);
    assert_eq!(
        empty_state_text(&w.view()).as_deref(),
        Some("No Hits in home")
    );
}

#[test]
fn a_superseded_search_is_not_run() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let source = SourceId::new("home");
    searcher.supersede_before(2);
    let query = Query::parse("report").unwrap();
    assert!(searcher.run(1, &source, &query, Order::Ranked).is_empty());
    assert!(!searcher.run(2, &source, &query, Order::Ranked).is_empty());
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
        empty_state_text(&w.view()).as_deref(),
        Some("No Databases configured")
    );
}

#[test]
fn a_local_search_reports_its_time_before_its_hits() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let events = searcher.run(
        1,
        &SourceId::new("home"),
        &Query::parse("report").unwrap(),
        Order::Ranked,
    );
    assert!(matches!(
        events.as_slice(),
        [
            Ev::SearchTimed { .. },
            Ev::LocalHitsReceived { capped: false, .. }
        ]
    ));
}

#[test]
fn a_local_result_over_the_limit_is_truncated_and_flagged_capped() {
    let tree = tempfile::tempdir().unwrap();
    for i in 0..=LOCAL_HIT_LIMIT {
        std::fs::write(tree.path().join(format!("f{i}.txt")), "").unwrap();
    }
    let data = tempfile::tempdir().unwrap();
    let config = Config::parse(&format!(
        "[databases.home]\n[[databases.home.roots]]\nscan_path = '{}'\n",
        tree.path().display()
    ))
    .unwrap();
    update(config.database("home").unwrap(), data.path()).unwrap();
    let searcher = LocalSearcher::open(data.path(), &config);
    let events = searcher.run(
        1,
        &SourceId::new("home"),
        &Query::parse("txt").unwrap(),
        Order::Ranked,
    );
    let Some(Ev::LocalHitsReceived { hits, capped, .. }) = events.last() else {
        panic!("expected the Hits");
    };
    assert_eq!(hits.len(), LOCAL_HIT_LIMIT);
    assert!(capped);
}

#[test]
fn local_search_returns_hits_in_the_requested_order() {
    let s = setup(true);
    std::fs::write(s._tree.path().join("report-big.txt"), "xxxxx").unwrap();
    update(s.config.database("home").unwrap(), s.data.path()).unwrap();
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let source = SourceId::new("home");
    let query = Query::parse("report").unwrap();
    let names = |order| {
        let events = searcher.run(1, &source, &query, order);
        let Some(Ev::LocalHitsReceived { hits, .. }) = events.into_iter().last() else {
            panic!("hits expected");
        };
        hits.iter()
            .map(|h| h.name().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(Order::By(SortKey::Size, Direction::Descending)),
        ["report-big.txt", "report.txt"]
    );
    assert_eq!(
        names(Order::By(SortKey::Size, Direction::Ascending)),
        ["report.txt", "report-big.txt"]
    );
}

#[test]
fn a_local_search_counts_calendar_dates_in_the_zone_it_was_given() {
    let setup = setup(false);
    let file = std::fs::File::options()
        .write(true)
        .open(setup._tree.path().join("report.txt"))
        .unwrap();
    // 2023-11-14 22:13:00 UTC, which is 07:13 on the 15th in Tokyo
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_699_999_980))
        .unwrap();
    drop(file);
    update(setup.config.database("home").unwrap(), setup.data.path()).unwrap();
    let found = |zone: locate64_core::QueryZone| {
        let searcher = LocalSearcher::open(setup.data.path(), &setup.config).in_zone(zone);
        let query = Query::parse("report modified:2023-11-15").unwrap();
        let events = searcher.run(1, &SourceId::new("home"), &query, Order::Ranked);
        events
            .into_iter()
            .find_map(|e| match e {
                Ev::LocalHitsReceived { hits, .. } => Some(hits.len()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        found(locate64_core::QueryZone::from_name("Asia/Tokyo").unwrap()),
        1
    );
    assert_eq!(found(locate64_core::QueryZone::UTC), 0);
}

#[test]
fn a_reopened_database_searches_the_index_a_finished_update_wrote() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let mut w = window(&searcher);
    std::fs::write(s._tree.path().join("report-new.txt"), "x").unwrap();
    update(s.config.database("home").unwrap(), s.data.path()).unwrap();
    searcher.reopen(&SourceId::new("home"));
    w.send(Ev::QueryChanged("report".into()));
    settle(&mut w, &searcher);
    assert_eq!(w.view().rows.len(), 2);
}

#[test]
fn a_reopen_that_cannot_read_the_index_keeps_the_old_one() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let mut w = window(&searcher);
    std::fs::write(
        locate64_core::index_path(s.data.path(), "home"),
        b"not an index",
    )
    .unwrap();
    searcher.reopen(&SourceId::new("home"));
    w.send(Ev::QueryChanged("report".into()));
    settle(&mut w, &searcher);
    assert_eq!(w.view().rows.len(), 1);
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

/// A config with the Databases `names`, each over `tree`.
fn config_of(names: &[&str], tree: &std::path::Path) -> Config {
    let toml: String = names
        .iter()
        .map(|n| {
            format!(
                "[databases.{n}]\n[[databases.{n}.roots]]\nscan_path = '{}'\n",
                tree.display()
            )
        })
        .collect();
    Config::parse(&toml).unwrap()
}

#[test]
fn a_database_added_while_running_is_searchable_after_its_first_update() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let tree = s._tree.path();
    let both = config_of(&["home", "extra"], tree);
    searcher.set_databases(&names(&["extra", "home"]));
    assert_eq!(
        searcher.source_ids(),
        [SourceId::new("extra"), SourceId::new("home")]
    );
    let extra = SourceId::new("extra");
    let query = Query::parse("report").unwrap();
    let hits = |g| match searcher.run(g, &extra, &query, Order::Ranked).pop() {
        Some(Ev::LocalHitsReceived { hits, .. }) => hits.len(),
        other => panic!("{other:?}"),
    };
    // never updated: nothing yet
    assert_eq!(hits(1), 0);
    update(both.database("extra").unwrap(), s.data.path()).unwrap();
    searcher.reopen(&extra);
    assert_eq!(hits(2), 1);
}

#[test]
fn a_database_removed_while_running_is_gone_and_a_kept_one_keeps_its_index() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    searcher.set_databases(&names(&["other"]));
    assert_eq!(searcher.source_ids(), [SourceId::new("other")]);
    searcher.set_databases(&names(&["home"]));
    // "home" was dropped and opened again from its stored Index
    let query = Query::parse("report").unwrap();
    let events = searcher.run(1, &SourceId::new("home"), &query, Order::Ranked);
    assert!(matches!(
        events.last(),
        Some(Ev::LocalHitsReceived { hits, .. }) if hits.len() == 1
    ));
    searcher.set_databases(&[]);
    assert!(searcher.sources().is_empty());
}

fn hits(searcher: &LocalSearcher, text: &str) -> usize {
    let mut w = window(searcher);
    w.send(Ev::QueryChanged(text.into()));
    settle(&mut w, searcher);
    w.view().rows.len()
}

#[test]
fn an_index_written_by_another_process_is_found_by_a_database_that_had_none() {
    let s = setup(false);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    assert_eq!(hits(&searcher, "report"), 0);
    assert!(searcher.reopen_changed().is_empty(), "nothing written yet");

    update(s.config.database("home").unwrap(), s.data.path()).unwrap();

    assert_eq!(searcher.reopen_changed(), [SourceId::new("home")]);
    assert_eq!(hits(&searcher, "report"), 1);
    assert!(searcher.reopen_changed().is_empty(), "seen once, not again");
}

#[test]
fn an_index_replaced_by_another_process_is_searched_at_its_new_version() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    assert_eq!(hits(&searcher, "fresh"), 0);
    assert!(searcher.reopen_changed().is_empty());

    std::fs::write(s._tree.path().join("fresh.txt"), "x").unwrap();
    update(s.config.database("home").unwrap(), s.data.path()).unwrap();

    assert_eq!(searcher.reopen_changed(), [SourceId::new("home")]);
    assert_eq!(hits(&searcher, "fresh"), 1);
}

#[test]
fn reopening_after_an_announced_update_counts_as_seen() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    std::fs::write(s._tree.path().join("fresh.txt"), "x").unwrap();
    update(s.config.database("home").unwrap(), s.data.path()).unwrap();
    searcher.reopen(&SourceId::new("home"));
    assert!(searcher.reopen_changed().is_empty());
}

#[test]
fn a_deleted_index_is_not_a_change_to_search_and_a_read_error_is_tried_again() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let path = locate64_core::index_path(s.data.path(), "home");
    let good = std::fs::read(&path).unwrap();
    // gone: nothing to open, nothing announced, the working Index stays
    std::fs::remove_file(&path).unwrap();
    assert!(searcher.reopen_changed().is_empty());
    assert_eq!(hits(&searcher, "report"), 1);
    // written badly: not opened, not counted as seen
    std::fs::write(&path, b"not an index").unwrap();
    assert!(searcher.reopen_changed().is_empty());
    // mended: found at the next look
    std::fs::write(&path, good).unwrap();
    assert_eq!(searcher.reopen_changed(), [SourceId::new("home")]);
}

#[test]
fn an_index_a_look_already_opened_is_not_opened_again_by_the_announced_update() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    update(s.config.database("home").unwrap(), s.data.path()).unwrap();
    assert_eq!(searcher.reopen_changed().len(), 1);
    assert!(!searcher.reopen_if_changed(&SourceId::new("home")));
    update(s.config.database("home").unwrap(), s.data.path()).unwrap();
    assert!(searcher.reopen_if_changed(&SourceId::new("home")));
}

#[test]
fn an_index_that_cannot_be_parsed_is_not_opened_again_while_it_stays_the_same_file() {
    let s = setup(true);
    let searcher = LocalSearcher::open(s.data.path(), &s.config);
    let path = locate64_core::index_path(s.data.path(), "home");
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, vec![0u8; good.len()]).unwrap();
    assert!(searcher.reopen_changed().is_empty(), "broken: not opened");
    // good bytes under the same stamp (size, time, file): nothing says it changed, so the look
    // does not read it again; the broken file is not opened and logged at every look
    let broken_time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    std::io::Write::write_all(&mut &file, &good).unwrap();
    file.set_modified(broken_time).unwrap();
    drop(file);
    assert!(
        searcher.reopen_changed().is_empty(),
        "the same stamp is not tried again"
    );
    // a new write is a new stamp. The two writes can fall in one tick of the kernel's clock, so
    // the time is set clearly later
    std::fs::write(&path, &good).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(broken_time + std::time::Duration::from_secs(10))
        .unwrap();
    drop(file);
    assert_eq!(searcher.reopen_changed(), [SourceId::new("home")]);
}
