//! Web-only behaviour of the search window: the header, the per-Database
//! "search locally" toggle, sync and metered connections (search-window/15).
use locate64_core::search_window::{
    DatabaseStorage, Header, Language, LanguageChoice, Platform, SearchWindow,
    SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceId, SourceRow,
    StorageEstimate, StorageProblem, SyncConfirmation, SyncTrigger, UserMenuItem, Viewer,
};

fn media() -> SourceId {
    SourceId::new("media")
}

fn docs() -> SourceId {
    SourceId::new("docs")
}

fn web_platform(metered: bool) -> Platform {
    Platform {
        web: true,
        local_search: true,
        metered_connection: metered,
        server_name: Some("Home server".into()),
        ..Platform::default()
    }
}

fn web(metered: bool) -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::server("media", "srv", "Media"),
            Source::server("docs", "srv", "Docs"),
        ],
        web_platform(metered),
    )
}

fn row(w: &SearchWindow, id: &SourceId) -> SourceRow {
    w.view()
        .sidebar
        .rows
        .into_iter()
        .find(|r| &r.source == id)
        .expect("row")
}

fn toggle_on(w: &mut SearchWindow, source: &SourceId) {
    w.send(Ev::SearchLocallyToggled {
        source: source.clone(),
        enabled: true,
    });
}

/// Turns "search locally" on and confirms it; a sync was requested.
fn enable(w: &mut SearchWindow, source: &SourceId) {
    toggle_on(w, source);
    w.send(Ev::ExportSizeReceived {
        source: source.clone(),
        bytes: 1,
        stored_bytes: None,
    });
    w.send(Ev::SearchLocallyConfirmed {
        source: source.clone(),
    });
    w.drain_commands();
}

/// A locally searched Database whose sync has finished.
fn synced(metered: bool) -> SearchWindow {
    let mut w = web(metered);
    enable(&mut w, &media());
    finish_sync(&mut w, &media());
    w.drain_commands();
    w
}

/// The host's report of a finished sync: the swap, then the end.
fn finish_sync(w: &mut SearchWindow, source: &SourceId) {
    w.send(Ev::LastSyncedChanged {
        source: source.clone(),
        age_secs: Some(0),
    });
    w.send(Ev::SyncFinished {
        source: source.clone(),
    });
}

fn syncs(commands: &[Cmd]) -> Vec<(SourceId, SyncTrigger)> {
    commands
        .iter()
        .filter_map(|c| match c {
            Cmd::SyncSource { source, trigger } => Some((source.clone(), *trigger)),
            _ => None,
        })
        .collect()
}

// --- header -----------------------------------------------------------

fn header_user(platform: Platform) -> Option<String> {
    SearchWindow::new(vec![], platform)
        .view()
        .header
        .unwrap()
        .user
}

#[test]
fn the_web_header_names_the_signed_in_user_and_not_the_guest() {
    let signed_in = |user: &str, account: Option<&str>| Platform {
        user: Some(user.into()),
        oidc_account: account.map(Into::into),
        ..web_platform(false)
    };
    assert_eq!(header_user(signed_in("a", None)).as_deref(), Some("a"));
    // the Admin through the admin group: which provider account it was
    assert_eq!(
        header_user(signed_in("admin", Some("a"))).as_deref(),
        Some("admin (a)")
    );
    assert_eq!(header_user(web_platform(false)), None);
    let guest = Platform {
        viewer: Viewer::Guest,
        user: Some("a".into()),
        ..web_platform(false)
    };
    assert_eq!(header_user(guest), None);
}

#[test]
fn the_web_header_has_the_server_name_user_menu_and_language_picker() {
    let w = web(false);
    assert_eq!(
        w.view().header,
        Some(Header {
            server_name: Some("Home server".into()),
            guest: false,
            user: None,
            user_menu: vec![
                UserMenuItem::Account,
                UserMenuItem::AccountSavedSearches,
                UserMenuItem::SignOut,
            ],
            languages: vec![
                LanguageChoice {
                    language: Language::En,
                    selected: true
                },
                LanguageChoice {
                    language: Language::De,
                    selected: false
                },
            ],
        })
    );
}

#[test]
fn native_has_no_header() {
    let w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    assert_eq!(w.view().header, None);
}

#[test]
fn choosing_a_language_selects_it_and_asks_the_host_to_switch() {
    let mut w = web(false);
    w.send(Ev::LanguageChosen(Language::De));
    let selected: Vec<_> = w
        .view()
        .header
        .unwrap()
        .languages
        .into_iter()
        .filter(|l| l.selected)
        .map(|l| l.language)
        .collect();
    assert_eq!(selected, [Language::De]);
    assert_eq!(
        w.drain_commands(),
        [Cmd::SetLanguage {
            language: Language::De
        }]
    );
}

#[test]
fn unknown_language_codes_do_not_parse_at_the_host_boundary() {
    assert_eq!(Language::from_code("de"), Some(Language::De));
    assert_eq!(Language::from_code("xx"), None);
    assert_eq!(Language::De.code(), "de");
}

#[test]
fn choosing_the_language_already_shown_does_nothing() {
    let mut w = web(false);
    w.send(Ev::LanguageChosen(Language::En));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_platform_language_is_the_one_selected_at_start() {
    let w = SearchWindow::new(
        vec![],
        Platform {
            language: Language::De,
            ..web_platform(false)
        },
    );
    assert!(w.view().header.unwrap().languages[1].selected);
}

#[test]
fn user_menu_items_become_commands() {
    let mut w = web(false);
    for item in [UserMenuItem::AccountSavedSearches, UserMenuItem::SignOut] {
        w.send(Ev::UserMenuItemChosen { item, server: None });
        assert_eq!(
            w.drain_commands(),
            [Cmd::UserMenuAction { item, server: None }]
        );
    }
}

#[test]
fn native_ignores_header_events() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::UserMenuItemChosen {
        item: UserMenuItem::SignOut,
        server: None,
    });
    w.send(Ev::LanguageChosen(Language::De));
    assert!(w.drain_commands().is_empty());
}

// --- search locally ---------------------------------------------------

#[test]
fn only_a_web_servers_databases_have_a_search_locally_toggle() {
    let w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("media", "srv", "Media"),
        ],
        web_platform(false),
    );
    let rows = w.view().sidebar.rows;
    assert!(rows[0].search_locally.is_none(), "local Database");
    let toggle = rows[1].search_locally.clone().expect("Server Database");
    assert!(!toggle.enabled);

    let native = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform::default(),
    );
    assert!(native.view().sidebar.rows[0].search_locally.is_none());
}

#[test]
fn turning_search_locally_on_asks_for_the_export_size_and_does_not_sync() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    assert_eq!(
        w.drain_commands(),
        [Cmd::LookUpExportSize { source: media() }]
    );
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert_eq!(
        toggle.confirmation,
        Some(SyncConfirmation {
            export_size: None,
            stored_bytes: None,
            lookup_failed: false,
            metered: false,
        })
    );
    assert!(!toggle.syncing);
}

#[test]
fn the_export_size_is_shown_and_only_confirming_emits_a_sync() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.drain_commands();
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 123_456_789,
        stored_bytes: None,
    });
    assert!(
        w.drain_commands().is_empty(),
        "the answer alone syncs nothing"
    );
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert_eq!(toggle.confirmation.unwrap().export_size, Some(123_456_789));

    w.send(Ev::SearchLocallyConfirmed { source: media() });
    assert_eq!(syncs(&w.drain_commands()), [(media(), SyncTrigger::Manual)]);
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert!(toggle.enabled);
    assert!(toggle.syncing);
    assert_eq!(toggle.confirmation, None);
}

#[test]
fn confirming_before_the_export_size_is_known_does_nothing() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.drain_commands();
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    assert!(w.drain_commands().is_empty());
    assert!(
        row(&w, &media())
            .search_locally
            .unwrap()
            .confirmation
            .is_some()
    );
}

#[test]
fn a_failed_size_lookup_cannot_be_confirmed_but_can_be_declined() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.drain_commands();
    w.send(Ev::ExportSizeFailed { source: media() });
    let confirmation = row(&w, &media())
        .search_locally
        .unwrap()
        .confirmation
        .unwrap();
    assert!(confirmation.lookup_failed);
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::SearchLocallyDeclined { source: media() });
    assert_eq!(row(&w, &media()).search_locally.unwrap().confirmation, None);
}

#[test]
fn declining_leaves_the_toggle_off_and_syncs_nothing() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 5,
        stored_bytes: None,
    });
    w.drain_commands();
    w.send(Ev::SearchLocallyDeclined { source: media() });
    assert!(w.drain_commands().is_empty());
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert!(!toggle.enabled);
    assert_eq!(toggle.confirmation, None);
}

#[test]
fn turning_the_toggle_off_while_confirming_closes_the_question() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.drain_commands();
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert_eq!(row(&w, &media()).search_locally.unwrap().confirmation, None);
    assert!(syncs(&w.drain_commands()).is_empty());
}

#[test]
fn search_locally_is_ignored_on_native_and_for_local_databases() {
    let mut native = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform::default(),
    );
    toggle_on(&mut native, &media());
    assert!(native.drain_commands().is_empty());

    let mut w = SearchWindow::new(vec![Source::local("home")], web_platform(false));
    w.send(Ev::SearchLocallyToggled {
        source: SourceId::new("home"),
        enabled: true,
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn turning_search_locally_off_discards_the_synced_index() {
    let mut w = synced(false);
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::DiscardSyncedIndex { source: media() },
            Cmd::PersistSearchLocally { sources: vec![] }
        ]
    );
    let r = row(&w, &media());
    assert!(!r.search_locally.unwrap().enabled);
    assert!(r.last_synced.is_none());
}

#[test]
fn a_restored_toggle_is_on_without_asking_or_syncing() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: None,
    });
    assert!(w.drain_commands().is_empty());
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert!(toggle.enabled);
    assert_eq!(toggle.confirmation, None);
}

// --- metered connections ----------------------------------------------

#[test]
fn a_metered_connection_never_syncs_automatically_but_flags_a_sync_as_available() {
    let mut w = synced(true);
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty());
    assert!(row(&w, &media()).search_locally.unwrap().sync_available);
}

#[test]
fn on_a_metered_connection_a_manual_sync_works_and_clears_the_hint() {
    let mut w = synced(true);
    w.send(Ev::IndexUpdated { source: media() });
    w.drain_commands();
    w.send(Ev::SyncRequested { source: media() });
    assert_eq!(syncs(&w.drain_commands()), [(media(), SyncTrigger::Manual)]);
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert!(toggle.syncing);
    assert!(!toggle.sync_available);
}

#[test]
fn the_confirmation_warns_on_a_metered_connection_and_a_confirmed_sync_still_starts() {
    let mut w = web(true);
    toggle_on(&mut w, &media());
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 9,
        stored_bytes: None,
    });
    let confirmation = row(&w, &media())
        .search_locally
        .unwrap()
        .confirmation
        .unwrap();
    assert!(confirmation.metered);
    w.drain_commands();
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    assert_eq!(syncs(&w.drain_commands()), [(media(), SyncTrigger::Manual)]);
}

#[test]
fn a_metered_connection_never_starts_a_sync_on_its_own_through_any_event() {
    let mut w = web(true);
    let mut all = Vec::new();
    toggle_on(&mut w, &media());
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: None,
    });
    w.send(Ev::IndexUpdated { source: media() });
    w.send(Ev::SyncProgressChanged {
        source: media(),
        percent: None,
    });
    w.send(Ev::SyncFailed { source: media() });
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(0),
    });
    w.send(Ev::SyncFinished { source: media() });
    w.send(Ev::IndexUpdated { source: media() });
    all.extend(w.drain_commands());
    assert!(syncs(&all).is_empty());
}

// --- automatic sync on a metered-free connection -----------------------

#[test]
fn index_updated_syncs_a_locally_searched_database_automatically() {
    let mut w = synced(false);
    w.send(Ev::IndexUpdated { source: media() });
    assert_eq!(
        syncs(&w.drain_commands()),
        [(media(), SyncTrigger::Automatic)]
    );
}

#[test]
fn index_updated_does_not_sync_a_database_not_searched_locally() {
    let mut w = web(false);
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty());
}

#[test]
fn index_updated_during_a_sync_syncs_once_more_after_it() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::IndexUpdated { source: media() });
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty(), "one sync at a time");
    finish_sync(&mut w, &media());
    assert_eq!(
        syncs(&w.drain_commands()),
        [(media(), SyncTrigger::Automatic)],
        "exactly one follow-up"
    );
}

#[test]
fn a_manual_sync_request_while_syncing_is_ignored() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SyncRequested { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty());
}

#[test]
fn sync_progress_and_failure_reach_the_row() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SyncProgressChanged {
        source: media(),
        percent: Some(40),
    });
    assert_eq!(row(&w, &media()).sync_progress, Some(40));
    w.send(Ev::SyncFailed { source: media() });
    let r = row(&w, &media());
    assert_eq!(r.sync_progress, None);
    let toggle = r.search_locally.unwrap();
    assert!(toggle.sync_failed && !toggle.syncing);
    // The failure is cleared by the next sync.
    w.send(Ev::SyncRequested { source: media() });
    assert!(!row(&w, &media()).search_locally.unwrap().sync_failed);
}

// --- local search after sync -------------------------------------------

fn kinds(commands: &[Cmd]) -> Vec<&'static str> {
    commands
        .iter()
        .filter_map(|c| match c {
            Cmd::ScheduleDebounce { .. } => Some("debounce"),
            Cmd::ScheduleServerPause { .. } => Some("pause"),
            Cmd::RunLocalSearch { .. } => Some("local"),
            Cmd::StartServerSearch { .. } => Some("server"),
            _ => None,
        })
        .collect()
}

#[test]
fn a_database_not_yet_synced_is_still_searched_on_the_server() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::QueryChanged("txt".into()));
    let cmds = w.drain_commands();
    assert!(kinds(&cmds).contains(&"pause"));
}

#[test]
fn after_sync_a_database_uses_the_local_debounce_path() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        web_platform(false),
    );
    enable(&mut w, &media());
    finish_sync(&mut w, &media());
    w.drain_commands();
    w.send(Ev::QueryChanged("txt".into()));
    let cmds = w.drain_commands();
    assert_eq!(kinds(&cmds), ["debounce"], "no Server pause for it");
    w.send(Ev::DebounceElapsed { generation: 1 });
    let cmds = w.drain_commands();
    assert_eq!(kinds(&cmds), ["local"]);
    assert!(matches!(
        &cmds[0],
        Cmd::RunLocalSearch { source, .. } if *source == media()
    ));
    w.send(Ev::EnterPressed);
    assert!(
        kinds(&w.drain_commands()).is_empty(),
        "Enter starts no Server search"
    );
}

#[test]
fn other_databases_keep_the_server_path() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    let cmds = w.drain_commands();
    assert_eq!(
        kinds(&cmds),
        ["debounce", "pause"],
        "docs is still on the Server"
    );
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let cmds = w.drain_commands();
    let started: Vec<_> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::StartServerSearch { source, .. } => Some(source.as_str().to_string()),
            Cmd::RunLocalSearch { source, .. } => Some(format!("local:{}", source.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(started, ["local:media", "docs"]);
}

#[test]
fn a_sync_finishing_mid_search_swaps_the_server_search_for_a_local_one() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    finish_sync(&mut w, &media());
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(
        c,
        Cmd::CancelServerSearch { source, .. } if *source == media()
    )));
    assert!(cmds.iter().any(|c| matches!(
        c,
        Cmd::RunLocalSearch { source, .. } if *source == media()
    )));
}

#[test]
fn turning_search_locally_off_returns_to_the_server_path() {
    let mut w = synced(false);
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    w.drain_commands();
    w.send(Ev::QueryChanged("txt".into()));
    assert_eq!(kinds(&w.drain_commands()), ["debounce", "pause"]);
}

#[test]
fn a_finished_resync_refreshes_the_hits_of_the_locally_searched_database() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: vec![],
        capped: false,
    });
    w.send(Ev::IndexUpdated { source: media() });
    w.drain_commands();
    finish_sync(&mut w, &media());
    let cmds = w.drain_commands();
    let local: Vec<_> = cmds
        .iter()
        .filter(|c| matches!(c, Cmd::RunLocalSearch { .. }))
        .collect();
    assert_eq!(
        local.len(),
        1,
        "searched again against the new Synced index"
    );
}

#[test]
fn a_ticking_last_synced_age_does_not_search_again() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: vec![],
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(60),
    });
    assert!(kinds(&w.drain_commands()).is_empty());
}

// --- review findings ---------------------------------------------------

fn run_to_answer(w: &mut SearchWindow, generation: u64) {
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation });
    w.send(Ev::ServerPauseElapsed { generation });
}

#[test]
fn a_last_synced_tick_during_a_sync_does_not_end_it() {
    let mut w = synced(false);
    w.send(Ev::IndexUpdated { source: media() });
    assert_eq!(syncs(&w.drain_commands()).len(), 1);
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(61),
    });
    assert!(row(&w, &media()).search_locally.unwrap().syncing);
    assert!(syncs(&w.drain_commands()).is_empty(), "no second sync");
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty(), "still one at a time");
    w.send(Ev::SyncFinished { source: media() });
    assert_eq!(
        syncs(&w.drain_commands()),
        [(media(), SyncTrigger::Automatic)],
        "the update that arrived meanwhile is synced once"
    );
}

#[test]
fn a_last_synced_tick_after_a_failure_keeps_the_failure() {
    let mut w = synced(false);
    w.send(Ev::IndexUpdated { source: media() });
    w.send(Ev::SyncFailed { source: media() });
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(120),
    });
    assert!(row(&w, &media()).search_locally.unwrap().sync_failed);
}

#[test]
fn the_synced_index_swap_and_the_end_of_the_first_sync_search_once_in_either_order() {
    for swap_first in [true, false] {
        let mut w = web(false);
        enable(&mut w, &media());
        w.send(Ev::QueryChanged("txt".into()));
        w.send(Ev::DebounceElapsed { generation: 1 });
        w.send(Ev::ServerPauseElapsed { generation: 1 });
        w.drain_commands();
        let swap = Ev::LastSyncedChanged {
            source: media(),
            age_secs: Some(0),
        };
        let end = Ev::SyncFinished { source: media() };
        let (a, b) = if swap_first { (swap, end) } else { (end, swap) };
        w.send(a);
        w.send(b);
        let local = w
            .drain_commands()
            .into_iter()
            .filter(|c| matches!(c, Cmd::RunLocalSearch { .. }))
            .count();
        assert_eq!(local, 1, "swap_first = {swap_first}");
    }
}

#[test]
fn a_local_answer_for_the_old_path_is_ignored_after_a_same_generation_switch() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        web_platform(false),
    );
    enable(&mut w, &media());
    finish_sync(&mut w, &media());
    w.drain_commands();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    // The local search is in flight when the toggle goes off.
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    let cmds = w.drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::StartServerSearch { .. }))
    );
    let hit = |p: &str| {
        locate64_core::Index::load({
            let mut b = locate64_core::IndexBuilder::new();
            b.add(locate64_core::Entry {
                published_path: p.into(),
                kind: locate64_core::EntryKind::File,
                size: 1,
                mtime: 1,
                btime: None,
                flags: Default::default(),
            });
            b.build().unwrap()
        })
        .unwrap()
        .search_with(
            &locate64_core::Query::parse("txt").unwrap(),
            &locate64_core::SearchContext::utc(0),
        )
    };
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: media(),
        offset: 0,
        hits: hit("/a.txt"),
        total: 2,
        capped: false,
    });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: hit("/stale.txt"),
        capped: true,
    });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: media(),
        offset: 1,
        hits: hit("/b.txt"),
        total: 2,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: media(),
    });
    let view = w.view();
    let paths: Vec<_> = view.rows.iter().map(|r| r.hit.published_path()).collect();
    assert_eq!(paths, ["/a.txt", "/b.txt"]);
    assert!(view.complete, "the stale answer's cap is not sticky");
}

#[test]
fn a_cancelled_server_searchs_failure_after_the_switch_is_ignored() {
    let mut w = web(false);
    enable(&mut w, &media());
    run_to_answer(&mut w, 1);
    w.drain_commands();
    finish_sync(&mut w, &media());
    w.drain_commands();
    w.send(Ev::ServerSearchFailed {
        generation: 1,
        source: media(),
    });
    assert!(
        kinds(&w.drain_commands()).is_empty(),
        "no duplicate local search"
    );
    assert_eq!(
        row(&w, &media()).health,
        locate64_core::search_window::SourceHealth::Reachable
    );
}

#[test]
fn a_server_answer_nobody_asked_for_is_ignored() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::ServerSearchFailed {
        generation: 1,
        source: media(),
    });
    assert_eq!(
        row(&w, &media()).health,
        locate64_core::search_window::SourceHealth::Reachable
    );
}

#[test]
fn turning_search_locally_off_during_a_sync_cancels_it() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::CancelSync { source: media() },
            Cmd::DiscardSyncedIndex { source: media() }
        ]
    );
}

#[test]
fn no_cancel_is_sent_when_no_sync_runs() {
    let mut w = synced(false);
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::DiscardSyncedIndex { source: media() },
            Cmd::PersistSearchLocally { sources: vec![] }
        ]
    );
}

#[test]
fn sync_reports_for_a_database_whose_toggle_is_off_are_ignored() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    w.drain_commands();
    w.send(Ev::SyncProgressChanged {
        source: media(),
        percent: Some(50),
    });
    w.send(Ev::SyncFailed { source: media() });
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(0),
    });
    w.send(Ev::SyncFinished { source: media() });
    let r = row(&w, &media());
    assert_eq!(r.sync_progress, None);
    assert!(r.last_synced.is_none());
    let t = r.search_locally.unwrap();
    assert!(!t.sync_failed && !t.syncing && !t.enabled);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn re_enabling_during_the_old_sync_cancels_before_starting_one_new_sync() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    toggle_on(&mut w, &media());
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 1,
        stored_bytes: None,
    });
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    let cmds = w.drain_commands();
    let cancel = cmds
        .iter()
        .position(|c| matches!(c, Cmd::CancelSync { .. }))
        .expect("cancel");
    let sync = cmds
        .iter()
        .position(|c| matches!(c, Cmd::SyncSource { .. }))
        .expect("sync");
    assert!(cancel < sync);
    assert_eq!(syncs(&cmds).len(), 1);
}

#[test]
fn a_metered_change_applies_to_open_confirmations_and_automatic_syncs() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.send(Ev::MeteredConnectionChanged(true));
    assert!(
        row(&w, &media())
            .search_locally
            .unwrap()
            .confirmation
            .unwrap()
            .metered
    );

    let mut w = synced(false);
    w.send(Ev::MeteredConnectionChanged(true));
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty());
    assert!(row(&w, &media()).search_locally.unwrap().sync_available);

    // Becoming unmetered starts nothing by itself; the next update does.
    w.send(Ev::MeteredConnectionChanged(false));
    assert!(syncs(&w.drain_commands()).is_empty());
    w.send(Ev::IndexUpdated { source: media() });
    assert_eq!(
        syncs(&w.drain_commands()),
        [(media(), SyncTrigger::Automatic)]
    );
}

#[test]
fn native_server_groups_carry_the_user_menu_and_web_groups_do_not() {
    let sources = || {
        vec![
            Source::local("home"),
            Source::server("media", "srv", "Media"),
        ]
    };
    let native = SearchWindow::new(sources(), Platform::default());
    let groups = native.view().sidebar.groups;
    assert!(groups[0].user_menu.is_empty(), "local Databases");
    assert_eq!(
        groups[1].user_menu,
        [
            UserMenuItem::Account,
            UserMenuItem::AccountSavedSearches,
            UserMenuItem::SignOut
        ]
    );
    let web = SearchWindow::new(sources(), web_platform(false));
    assert!(
        web.view()
            .sidebar
            .groups
            .iter()
            .all(|g| g.user_menu.is_empty())
    );
}

#[test]
fn native_user_menu_actions_name_their_server_and_unknown_servers_are_ignored() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform::default(),
    );
    w.send(Ev::UserMenuItemChosen {
        item: UserMenuItem::SignOut,
        server: Some("srv".into()),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::UserMenuAction {
            item: UserMenuItem::SignOut,
            server: Some("srv".into())
        }]
    );
    w.send(Ev::UserMenuItemChosen {
        item: UserMenuItem::SignOut,
        server: Some("other".into()),
    });
    w.send(Ev::UserMenuItemChosen {
        item: UserMenuItem::SignOut,
        server: None,
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_confirmation_reports_how_much_is_already_stored() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 100,
        stored_bytes: Some(60),
    });
    let c = row(&w, &media())
        .search_locally
        .unwrap()
        .confirmation
        .unwrap();
    assert_eq!((c.export_size, c.stored_bytes), (Some(100), Some(60)));
}

#[test]
fn restoring_a_toggle_that_changes_no_search_path_searches_nothing() {
    let mut w = web(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    // Enabled but not synced: still the Server path, so no new search.
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: None,
    });
    assert!(kinds(&w.drain_commands()).is_empty());
}

#[test]
fn restoring_an_already_synced_database_moves_it_to_the_local_path() {
    let mut w = web(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: Some(5),
    });
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::RunLocalSearch { .. })));
    assert!(row(&w, &media()).last_synced.is_some());
}

#[test]
fn a_last_synced_report_before_the_restore_is_ignored_not_trusted() {
    let mut w = web(false);
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(5),
    });
    assert!(row(&w, &media()).last_synced.is_none());
}

#[test]
fn turning_off_a_database_never_synced_does_not_search_again() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert!(kinds(&w.drain_commands()).is_empty());
}

#[test]
fn a_path_switch_in_a_failed_sync_does_not_stop_the_next_sync_refreshing() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        web_platform(false),
    );
    enable(&mut w, &media());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    // The swap lands, then the sync is reported failed.
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(0),
    });
    w.send(Ev::SyncFailed { source: media() });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: vec![],
        capped: false,
    });
    w.send(Ev::SyncRequested { source: media() });
    w.drain_commands();
    w.send(Ev::SyncFinished { source: media() });
    let local = w
        .drain_commands()
        .into_iter()
        .filter(|c| matches!(c, Cmd::RunLocalSearch { .. }))
        .count();
    assert_eq!(local, 1);
}

#[test]
fn index_updated_does_not_search_a_synced_index_that_has_not_changed() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: vec![],
        capped: false,
    });
    w.drain_commands();
    w.send(Ev::IndexUpdated { source: media() });
    assert!(kinds(&w.drain_commands()).is_empty());
}

#[test]
fn a_failed_size_lookup_is_retried_by_turning_the_toggle_on_again() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.drain_commands();
    toggle_on(&mut w, &media());
    assert!(
        w.drain_commands().is_empty(),
        "no retry while it is pending"
    );
    w.send(Ev::ExportSizeFailed { source: media() });
    toggle_on(&mut w, &media());
    assert_eq!(
        w.drain_commands(),
        [Cmd::LookUpExportSize { source: media() }]
    );
    let c = row(&w, &media())
        .search_locally
        .unwrap()
        .confirmation
        .unwrap();
    assert!(!c.lookup_failed);
}

#[test]
fn a_late_export_size_after_declining_changes_nothing() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.send(Ev::SearchLocallyDeclined { source: media() });
    w.drain_commands();
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 5,
        stored_bytes: None,
    });
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    let t = row(&w, &media()).search_locally.unwrap();
    assert!(t.confirmation.is_none() && !t.enabled);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_manual_sync_request_after_a_failure_starts_a_sync() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SyncFailed { source: media() });
    w.send(Ev::SyncRequested { source: media() });
    assert_eq!(syncs(&w.drain_commands()), [(media(), SyncTrigger::Manual)]);
}

#[test]
fn index_updated_after_a_restore_syncs_automatically() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: None,
    });
    w.send(Ev::IndexUpdated { source: media() });
    assert_eq!(
        syncs(&w.drain_commands()),
        [(media(), SyncTrigger::Automatic)]
    );
}

#[test]
fn a_server_search_carries_the_platforms_time_zone() {
    let zone_of = |time_zone: Option<&str>| {
        let mut w = SearchWindow::new(
            vec![Source::server("media", "srv", "Media")],
            Platform {
                time_zone: time_zone.map(str::to_string),
                ..web_platform(false)
            },
        );
        w.send(Ev::QueryChanged("modified:2023-11-15".into()));
        w.send(Ev::EnterPressed);
        let sent: Vec<Option<String>> = w
            .drain_commands()
            .into_iter()
            .filter_map(|c| match c {
                Cmd::StartServerSearch { time_zone, .. } => Some(time_zone),
                _ => None,
            })
            .collect();
        assert_eq!(sent.len(), 1);
        sent.into_iter().next().unwrap()
    };
    assert_eq!(zone_of(Some("Asia/Tokyo")), Some("Asia/Tokyo".to_string()));
    assert_eq!(zone_of(None), None);
}

// --- Platform::local_search off (the first web release) ------------------

fn server_only() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::server("media", "srv", "Media"),
            Source::server("docs", "srv", "Docs"),
        ],
        Platform {
            local_search: false,
            ..web_platform(false)
        },
    )
}

#[test]
fn without_local_search_no_row_has_a_search_locally_toggle() {
    let w = server_only();
    for r in w.view().sidebar.rows {
        assert_eq!(r.search_locally, None, "{:?}", r.source);
    }
    for g in w.view().sidebar.groups {
        for r in g.rows {
            assert_eq!(r.search_locally, None);
        }
    }
}

#[test]
fn without_local_search_toggling_and_syncing_events_are_ignored() {
    let mut w = server_only();
    w.send(Ev::Opened);
    w.drain_commands();
    toggle_on(&mut w, &media());
    w.send(Ev::SyncRequested { source: media() });
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: Some(5),
    });
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    let commands = w.drain_commands();
    assert!(
        !commands.iter().any(|c| matches!(
            c,
            Cmd::LookUpExportSize { .. }
                | Cmd::SyncSource { .. }
                | Cmd::CancelSync { .. }
                | Cmd::DiscardSyncedIndex { .. }
        )),
        "{commands:?}"
    );
    assert_eq!(row(&w, &media()).search_locally, None);
    assert_eq!(row(&w, &media()).last_synced, None);
}

#[test]
fn without_local_search_index_updated_never_syncs() {
    let mut w = server_only();
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty());
}

#[test]
fn without_local_search_the_header_and_user_menu_still_work() {
    let mut w = server_only();
    assert!(w.view().header.is_some());
    w.send(Ev::LanguageChosen(Language::De));
    assert_eq!(
        w.drain_commands(),
        [Cmd::SetLanguage {
            language: Language::De
        }]
    );
    w.send(Ev::MeteredConnectionChanged(true));
}

#[test]
fn without_local_search_sync_reports_are_ignored_and_never_fall_back_to_a_synced_index() {
    let mut w = server_only();
    w.send(Ev::QueryChanged("report".into()));
    w.drain_commands();
    w.send(Ev::SyncProgressChanged {
        source: media(),
        percent: Some(40),
    });
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(60),
    });
    w.send(Ev::SyncFinished { source: media() });
    w.send(Ev::SyncFailed { source: media() });
    w.send(Ev::SourceHealthChanged {
        source: media(),
        health: locate64_core::search_window::SourceHealth::Unreachable,
    });
    let r = row(&w, &media());
    assert_eq!(r.sync_progress, None);
    assert_eq!(r.last_synced, None);
    assert_eq!(r.search_locally, None);
    let commands = w.drain_commands();
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Cmd::RunLocalSearch { .. } | Cmd::SyncSource { .. })),
        "{commands:?}"
    );
}

// ---- storage problems (export-sync/10) ----

#[test]
fn a_refused_persist_is_a_source_health_warning() {
    let mut w = synced(false);
    assert_eq!(w.view().warning, None);
    w.send(Ev::SourceStorageChanged {
        source: media(),
        problem: Some(StorageProblem::Refused),
    });
    let warning = w.view().warning.expect("warning");
    assert_eq!(warning.id, "warning-storage-refused");
    assert_eq!(
        row(&w, &media()).storage_warning.map(|m| m.id),
        Some("warning-storage-refused")
    );
    // Cleared once the problem is gone (a sync stored the Chunks again).
    w.send(Ev::SourceStorageChanged {
        source: media(),
        problem: None,
    });
    assert_eq!(w.view().warning, None);
    assert_eq!(row(&w, &media()).storage_warning, None);
}

#[test]
fn eviction_is_a_warning_and_wins_over_a_refusal() {
    let mut w = synced(false);
    w.send(Ev::SourceStorageChanged {
        source: media(),
        problem: Some(StorageProblem::Refused),
    });
    w.send(Ev::SourceStorageChanged {
        source: docs(),
        problem: Some(StorageProblem::Evicted),
    });
    let warning = w.view().warning.expect("warning");
    assert_eq!(warning.id, "warning-storage-evicted");
}

#[test]
fn a_damaged_stored_index_that_was_deleted_is_a_warning_of_its_own() {
    let mut w = synced(false);
    w.send(Ev::SourceStorageChanged {
        source: media(),
        problem: Some(StorageProblem::Damaged),
    });
    assert_eq!(
        w.view().warning.expect("warning").id,
        "warning-storage-damaged"
    );
    w.send(Ev::SourceStorageChanged {
        source: docs(),
        problem: Some(StorageProblem::Evicted),
    });
    assert_eq!(
        w.view().warning.expect("warning").id,
        "warning-storage-evicted"
    );
}

#[test]
fn unavailable_storage_is_a_warning() {
    let mut w = synced(false);
    w.send(Ev::SourceStorageChanged {
        source: media(),
        problem: Some(StorageProblem::Unavailable),
    });
    assert_eq!(
        w.view().warning.expect("warning").id,
        "warning-storage-unavailable"
    );
}

#[test]
fn storage_warnings_ignore_unknown_sources_and_unchecked_ones() {
    let mut w = synced(false);
    w.send(Ev::SourceStorageChanged {
        source: SourceId::new("nope"),
        problem: Some(StorageProblem::Refused),
    });
    assert_eq!(w.view().warning, None);
}

#[test]
fn a_guest_has_no_search_locally_toggle() {
    let mut platform = web_platform(false);
    platform.viewer = locate64_core::search_window::Viewer::Guest;
    let w = SearchWindow::new(vec![Source::server("media", "srv", "Media")], platform);
    assert_eq!(row(&w, &media()).search_locally, None);
}

// --- what the browser keeps of "search locally" (search-window/20) ---------

fn persisted(commands: &[Cmd]) -> Vec<Vec<SourceId>> {
    commands
        .iter()
        .filter_map(|c| match c {
            Cmd::PersistSearchLocally { sources } => Some(sources.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_synced_search_locally_database_is_persisted_for_the_next_visit() {
    let mut w = web(false);
    toggle_on(&mut w, &media());
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 1,
        stored_bytes: None,
    });
    w.send(Ev::SearchLocallyConfirmed { source: media() });
    // confirmed but not synced yet: an interrupted first sync leaves nothing to restore
    assert_eq!(persisted(&w.drain_commands()), Vec::<Vec<SourceId>>::new());
    finish_sync(&mut w, &media());
    assert_eq!(persisted(&w.drain_commands()), vec![vec![media()]]);
}

#[test]
fn the_persisted_set_is_only_sent_when_it_changes() {
    let mut w = synced(false);
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: Some(60),
    });
    w.send(Ev::SyncRequested { source: media() });
    finish_sync(&mut w, &media());
    assert_eq!(persisted(&w.drain_commands()), Vec::<Vec<SourceId>>::new());
}

#[test]
fn turning_search_locally_off_drops_the_database_from_the_persisted_set() {
    let mut w = synced(false);
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert_eq!(persisted(&w.drain_commands()), vec![Vec::<SourceId>::new()]);
}

#[test]
fn a_restored_database_is_persisted_and_an_index_that_vanished_is_not() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: Some(3600),
    });
    w.send(Ev::SearchLocallyRestored {
        source: docs(),
        age_secs: Some(60),
    });
    let sent = persisted(&w.drain_commands());
    assert_eq!(sent.last(), Some(&vec![media(), docs()]));
    // its index is gone (evicted): the next visit does not expect it
    w.send(Ev::LastSyncedChanged {
        source: docs(),
        age_secs: None,
    });
    assert_eq!(persisted(&w.drain_commands()), vec![vec![media()]]);
}

#[test]
fn without_local_search_nothing_is_persisted() {
    let mut w = server_only();
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: Some(1),
    });
    assert_eq!(persisted(&w.drain_commands()), Vec::<Vec<SourceId>>::new());
}

// --- catching up after a restore, and a Worker that cannot search (search-window/20 review) ---

fn restore(w: &mut SearchWindow, source: &SourceId, age: u64) {
    w.send(Ev::SearchLocallyRestoring {
        source: source.clone(),
    });
    w.send(Ev::SearchLocallyRestored {
        source: source.clone(),
        age_secs: Some(age),
    });
}

#[test]
fn a_restored_index_checks_for_a_newer_version_at_once_on_an_unmetered_connection() {
    let mut w = web(false);
    restore(&mut w, &media(), 3600);
    assert_eq!(
        syncs(&w.drain_commands()),
        vec![(media(), SyncTrigger::Automatic)]
    );
    assert!(row(&w, &media()).search_locally.unwrap().syncing);
}

#[test]
fn a_restored_index_on_a_metered_connection_only_shows_the_hint() {
    let mut w = web(true);
    restore(&mut w, &media(), 3600);
    assert!(syncs(&w.drain_commands()).is_empty());
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert!(toggle.sync_available && !toggle.syncing);
}

#[test]
fn an_index_version_announced_during_the_restore_is_synced_once_after_it() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyRestoring { source: media() });
    w.send(Ev::IndexUpdated { source: media() });
    assert!(syncs(&w.drain_commands()).is_empty());
    w.send(Ev::SearchLocallyRestored {
        source: media(),
        age_secs: Some(10),
    });
    assert_eq!(syncs(&w.drain_commands()).len(), 1);
}

#[test]
fn a_restore_that_found_no_index_checks_nothing() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyRestoring { source: media() });
    w.send(Ev::SearchLocallyRestoreEnded { source: media() });
    assert!(w.drain_commands().is_empty());
    assert!(!row(&w, &media()).search_locally.unwrap().enabled);
}

#[test]
fn the_kept_set_survives_a_failed_check_after_the_restore() {
    let mut w = web(false);
    restore(&mut w, &media(), 3600);
    assert_eq!(persisted(&w.drain_commands()), vec![vec![media()]]);
    w.send(Ev::SyncFailed { source: media() });
    assert_eq!(persisted(&w.drain_commands()), Vec::<Vec<SourceId>>::new());
    assert!(row(&w, &media()).search_locally.unwrap().sync_failed);
}

#[test]
fn a_restoring_database_is_loading_and_cannot_be_toggled_on() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyRestoring { source: media() });
    assert!(row(&w, &media()).search_locally.unwrap().restoring);
    toggle_on(&mut w, &media());
    let toggle = row(&w, &media()).search_locally.unwrap();
    assert_eq!(toggle.confirmation, None);
    assert!(w.drain_commands().is_empty());
    w.send(Ev::SearchLocallyRestoreEnded { source: media() });
    assert!(!row(&w, &media()).search_locally.unwrap().restoring);
    toggle_on(&mut w, &media());
    assert!(
        row(&w, &media())
            .search_locally
            .unwrap()
            .confirmation
            .is_some()
    );
}

#[test]
fn a_restored_database_is_no_longer_loading() {
    let mut w = web(false);
    restore(&mut w, &media(), 5);
    assert!(!row(&w, &media()).search_locally.unwrap().restoring);
}

#[test]
fn a_worker_that_cannot_search_sends_the_source_to_the_server_but_keeps_it_kept() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::LocalSearchUnavailable { source: media() });
    let cmds = w.drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::StartServerSearch { source, .. } if source == &media())),
        "{cmds:?}"
    );
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::RunLocalSearch { .. })));
    // the toggle and the kept set are untouched
    assert_eq!(persisted(&cmds), Vec::<Vec<SourceId>>::new());
    assert!(row(&w, &media()).search_locally.unwrap().enabled);
}

#[test]
fn a_source_the_worker_could_not_search_returns_to_local_search_after_a_sync() {
    let mut w = synced(false);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.send(Ev::LocalSearchUnavailable { source: media() });
    w.drain_commands();
    w.send(Ev::SyncRequested { source: media() });
    finish_sync(&mut w, &media());
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::RunLocalSearch { .. }))
    );
}

// ---- the Settings page's "Search locally" list (settings-window/23) ----

fn estimates(commands: &[Cmd]) -> Vec<Vec<SourceId>> {
    commands
        .iter()
        .filter_map(|c| match c {
            Cmd::EstimateStorage { sources } => Some(sources.clone()),
            _ => None,
        })
        .collect()
}

fn reported(usage: Option<u64>, quota: Option<u64>, databases: Vec<DatabaseStorage>) -> Ev {
    Ev::StorageEstimated {
        usage,
        quota,
        databases,
    }
}

#[test]
fn opening_the_list_asks_the_host_for_the_storage_of_every_database() {
    let mut w = web(false);
    assert_eq!(w.view().search_locally_storage, None);
    w.send(Ev::SearchLocallyListOpened);
    assert_eq!(estimates(&w.drain_commands()), vec![vec![media(), docs()]]);
}

#[test]
fn the_storage_report_fills_the_estimate_and_each_rows_figures() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyListOpened);
    w.send(reported(
        Some(40),
        Some(1000),
        vec![DatabaseStorage {
            source: media(),
            export_size: Some(500),
            stored_bytes: Some(40),
        }],
    ));
    assert_eq!(
        w.view().search_locally_storage,
        Some(StorageEstimate {
            usage: Some(40),
            quota: Some(1000)
        })
    );
    let m = row(&w, &media()).search_locally.unwrap();
    assert_eq!((m.export_size, m.stored_bytes), (Some(500), Some(40)));
    let d = row(&w, &docs()).search_locally.unwrap();
    assert_eq!((d.export_size, d.stored_bytes), (None, None));
}

#[test]
fn an_estimate_the_browser_cannot_give_is_reported_as_unknown() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyListOpened);
    w.send(reported(None, None, vec![]));
    assert_eq!(
        w.view().search_locally_storage,
        Some(StorageEstimate {
            usage: None,
            quota: None
        })
    );
}

#[test]
fn the_guest_and_a_platform_without_local_search_are_not_asked() {
    let mut off = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            local_search: false,
            ..web_platform(false)
        },
    );
    off.send(Ev::SearchLocallyListOpened);
    assert!(estimates(&off.drain_commands()).is_empty());
    off.send(reported(Some(1), Some(2), vec![]));
    assert_eq!(off.view().search_locally_storage, None);

    let mut guest = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            viewer: locate64_core::Viewer::Guest,
            ..web_platform(false)
        },
    );
    guest.send(Ev::SearchLocallyListOpened);
    assert!(estimates(&guest.drain_commands()).is_empty());
    guest.send(reported(Some(1), Some(2), vec![]));
    assert_eq!(guest.view().search_locally_storage, None);
}

#[test]
fn a_report_nobody_asked_for_is_ignored() {
    let mut w = web(false);
    w.send(reported(Some(1), Some(2), vec![]));
    assert_eq!(w.view().search_locally_storage, None);
    w.send(Ev::SearchLocallyListOpened);
    w.send(Ev::SearchLocallyListClosed);
    w.send(reported(Some(1), Some(2), vec![]));
    assert_eq!(w.view().search_locally_storage, None);
}

#[test]
fn the_figures_are_asked_again_while_the_list_is_open_when_a_sync_ends_or_a_toggle_goes_off() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SearchLocallyListOpened);
    w.drain_commands();
    finish_sync(&mut w, &media());
    assert_eq!(estimates(&w.drain_commands()).len(), 1);
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    assert_eq!(estimates(&w.drain_commands()).len(), 1);
    // closed: nothing is asked
    w.send(Ev::SearchLocallyListClosed);
    enable(&mut w, &media());
    finish_sync(&mut w, &media());
    assert!(estimates(&w.drain_commands()).is_empty());
}

#[test]
fn turning_a_toggle_off_clears_its_stored_bytes_but_keeps_the_export_size() {
    let mut w = web(false);
    enable(&mut w, &media());
    w.send(Ev::SearchLocallyListOpened);
    w.send(reported(
        Some(40),
        Some(1000),
        vec![DatabaseStorage {
            source: media(),
            export_size: Some(500),
            stored_bytes: Some(40),
        }],
    ));
    w.send(Ev::SearchLocallyToggled {
        source: media(),
        enabled: false,
    });
    let m = row(&w, &media()).search_locally.unwrap();
    assert_eq!((m.export_size, m.stored_bytes), (Some(500), None));
}

#[test]
fn the_figures_are_asked_again_when_a_sync_fails_a_restore_ends_or_the_index_is_gone() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyListOpened);
    enable(&mut w, &media());
    w.drain_commands();
    w.send(Ev::SyncFailed { source: media() });
    assert_eq!(estimates(&w.drain_commands()).len(), 1);
    w.send(Ev::LastSyncedChanged {
        source: media(),
        age_secs: None,
    });
    assert_eq!(estimates(&w.drain_commands()).len(), 1);
    let mut r = web(false);
    r.send(Ev::SearchLocallyListOpened);
    r.drain_commands();
    r.send(Ev::SearchLocallyRestored {
        source: docs(),
        age_secs: Some(5),
    });
    assert_eq!(estimates(&r.drain_commands()).len(), 1);
}

#[test]
fn a_looked_up_export_size_shows_in_the_row_and_an_unknown_one_does_not_erase_it() {
    let mut w = web(false);
    w.send(Ev::SearchLocallyListOpened);
    toggle_on(&mut w, &media());
    w.send(Ev::ExportSizeReceived {
        source: media(),
        bytes: 700,
        stored_bytes: None,
    });
    assert_eq!(
        row(&w, &media()).search_locally.unwrap().export_size,
        Some(700)
    );
    w.send(reported(
        Some(1),
        Some(2),
        vec![DatabaseStorage {
            source: media(),
            export_size: None,
            stored_bytes: Some(9),
        }],
    ));
    let m = row(&w, &media()).search_locally.unwrap();
    assert_eq!((m.export_size, m.stored_bytes), (Some(700), Some(9)));
}

// --- a busy Worker (search-window/24) ----------------------------------

/// Both Databases searched locally and synced.
fn both_synced() -> SearchWindow {
    let mut w = web(false);
    for id in [media(), docs()] {
        enable(&mut w, &id);
        finish_sync(&mut w, &id);
    }
    w.drain_commands();
    w
}

fn started_on(commands: &[Cmd]) -> Vec<String> {
    commands
        .iter()
        .filter_map(|c| match c {
            Cmd::StartServerSearch { source, .. } => Some(format!("server:{}", source.as_str())),
            Cmd::RunLocalSearch { source, .. } => Some(format!("local:{}", source.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn while_the_worker_loads_one_source_another_local_source_is_searched_on_the_server() {
    let mut w = both_synced();
    w.send(Ev::LocalEngineBusy { source: media() });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    // The Source that is itself loading keeps its path; docs goes to the Server.
    assert_eq!(
        started_on(&w.drain_commands()),
        ["local:media", "server:docs"]
    );

    w.send(Ev::LocalEngineFree { source: media() });
    w.send(Ev::QueryChanged("txts".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    assert_eq!(
        started_on(&w.drain_commands()),
        ["local:media", "local:docs"],
        "free again: searched locally"
    );
}

/// The Hits of a one-Entry index at `path` for the Query `txt`.
fn hit(path: &str) -> Vec<locate64_core::Hit> {
    let mut b = locate64_core::IndexBuilder::new();
    b.add(locate64_core::Entry {
        published_path: path.into(),
        kind: locate64_core::EntryKind::File,
        size: 1,
        mtime: 1,
        btime: None,
        flags: Default::default(),
    });
    locate64_core::Index::load(b.build().unwrap())
        .unwrap()
        .search_with(
            &locate64_core::Query::parse("txt").unwrap(),
            &locate64_core::SearchContext::utc(0),
        )
}

fn paths_of(w: &SearchWindow, source: &SourceId) -> Vec<String> {
    w.view()
        .rows
        .iter()
        .filter(|r| &r.source == source)
        .map(|r| r.path.clone())
        .collect()
}

fn count_status(w: &SearchWindow) -> Option<(&'static str, u64)> {
    use locate64_core::search_window::MessageArg;
    w.view().status.map(|m| {
        let n = m.args.iter().find_map(|(k, v)| match (*k, v) {
            ("count", MessageArg::Number(n)) => Some(*n),
            _ => None,
        });
        (m.id, n.expect("count"))
    })
}

#[test]
fn a_local_search_queued_behind_the_busy_worker_moves_to_the_server_and_its_late_answer_is_dropped()
{
    let mut w = both_synced();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::LocalEngineBusy { source: media() });
    assert_eq!(kinds(&w.drain_commands()), ["pause"]);
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    assert_eq!(started_on(&w.drain_commands()), ["server:docs"]);

    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: docs(),
        offset: 0,
        hits: hit("/a.txt"),
        total: 1,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: docs(),
    });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: docs(),
        hits: hit("/b.txt"),
        capped: false,
    });
    assert_eq!(
        paths_of(&w, &docs()),
        ["/a.txt"],
        "the late local answer is dropped"
    );
    assert_eq!(count_status(&w), None, "media still searching");
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: vec![],
        capped: false,
    });
    assert_eq!(count_status(&w), Some(("status-hit-count", 1)));
}

#[test]
fn a_search_moved_to_the_server_keeps_the_status_away_until_it_answers() {
    let mut w = both_synced();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalEngineBusy { source: media() });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: hit("/m.txt"),
        capped: false,
    });
    assert_eq!(
        count_status(&w),
        None,
        "docs has not even started on the Server"
    );
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    assert_eq!(count_status(&w), None, "docs is searching");
}

#[test]
fn a_busy_report_between_the_query_and_the_debounce_still_searches_the_other_source() {
    let mut w = both_synced();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::LocalEngineBusy { source: media() });
    assert!(
        kinds(&w.drain_commands()).contains(&"pause"),
        "a Server pause is scheduled for the Source that moved"
    );
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let mut started = started_on(&w.drain_commands());
    started.sort();
    assert_eq!(started, ["local:media", "server:docs"]);
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: hit("/m.txt"),
        capped: false,
    });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: docs(),
        offset: 0,
        hits: hit("/d.txt"),
        total: 1,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: docs(),
    });
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
}

#[test]
fn a_free_report_between_the_debounce_and_the_server_pause_still_searches_the_other_source() {
    let mut w = both_synced();
    w.send(Ev::LocalEngineBusy { source: media() });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalEngineFree { source: media() });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let mut started = started_on(&w.drain_commands());
    started.sort();
    assert_eq!(started, ["local:docs", "local:media"]);
    for (id, path) in [(media(), "/m.txt"), (docs(), "/d.txt")] {
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: id,
            hits: hit(path),
            capped: false,
        });
    }
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
}

#[test]
fn a_busy_report_does_not_hide_the_status_of_searches_already_answered() {
    let mut w = both_synced();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    for id in [media(), docs()] {
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: id,
            hits: hit("/a.txt"),
            capped: false,
        });
    }
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
    w.send(Ev::LocalEngineBusy { source: media() });
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
    w.send(Ev::LocalEngineFree { source: media() });
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
}

#[test]
fn hits_the_server_answered_while_busy_are_still_counted_by_the_servers_total_after_free() {
    let mut w = both_synced();
    w.send(Ev::LocalEngineBusy { source: media() });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: media(),
        hits: vec![],
        capped: false,
    });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: docs(),
        offset: 0,
        hits: hit("/a.txt"),
        total: 5,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: docs(),
    });
    w.send(Ev::LocalEngineFree { source: media() });
    assert_eq!(count_status(&w), Some(("status-hit-count", 5)));
}

#[test]
fn an_unreachable_sources_local_search_in_flight_is_not_sent_again_when_the_worker_gets_busy() {
    let mut w = both_synced();
    w.send(Ev::SourceHealthChanged {
        source: docs(),
        health: locate64_core::search_window::SourceHealth::Unreachable,
    });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::LocalEngineBusy { source: media() });
    assert!(started_on(&w.drain_commands()).is_empty());
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: docs(),
        hits: hit("/a.txt"),
        capped: false,
    });
    assert_eq!(paths_of(&w, &docs()), ["/a.txt"]);
}

#[test]
fn a_source_with_no_reachable_server_waits_for_the_busy_worker() {
    let mut w = both_synced();
    w.send(Ev::SourceHealthChanged {
        source: docs(),
        health: locate64_core::search_window::SourceHealth::Unreachable,
    });
    w.send(Ev::LocalEngineBusy { source: media() });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let started = started_on(&w.drain_commands());
    assert!(started.contains(&"local:docs".to_string()), "{started:?}");
    assert!(!started.contains(&"server:docs".to_string()), "{started:?}");
}

/// Both Sources searched locally, media answered; docs' answer is in `docs_hits`.
fn answered_then_busy() -> SearchWindow {
    let mut w = both_synced();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    for id in [media(), docs()] {
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: id,
            hits: hit("/a.txt"),
            capped: false,
        });
    }
    w.drain_commands();
    w.send(Ev::LocalEngineBusy { source: media() });
    w
}

#[test]
fn a_server_pause_that_elapses_while_busy_does_not_search_an_answered_source_again() {
    let mut w = answered_then_busy();
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    assert!(started_on(&w.drain_commands()).is_empty());
    assert_eq!(paths_of(&w, &docs()), ["/a.txt"]);
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
}

#[test]
fn enter_while_busy_does_not_search_an_answered_source_again() {
    let mut w = answered_then_busy();
    w.send(Ev::EnterPressed);
    assert!(started_on(&w.drain_commands()).is_empty());
    assert_eq!(paths_of(&w, &docs()), ["/a.txt"]);
    assert_eq!(count_status(&w), Some(("status-hit-count", 2)));
}

#[test]
fn busy_then_free_before_the_pause_keeps_the_local_search_already_sent() {
    let mut w = both_synced();
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w.send(Ev::LocalEngineBusy { source: media() });
    w.send(Ev::LocalEngineFree { source: media() });
    assert!(
        started_on(&w.drain_commands()).is_empty(),
        "no second search"
    );
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: docs(),
        hits: hit("/a.txt"),
        capped: false,
    });
    assert_eq!(paths_of(&w, &docs()), ["/a.txt"], "the first answer shows");
}

// --- one way into Settings ---------------------------------------------

mod settings_entry {
    use super::*;
    use locate64_core::search_window::{Key, MenuAction, Modifiers};
    use locate64_core::settings_window::SettingsCategory;

    fn open_settings(category: Option<SettingsCategory>) -> Vec<Cmd> {
        vec![Cmd::OpenSettings { category }]
    }

    #[test]
    fn the_settings_menu_action_opens_settings_on_the_first_category() {
        let mut w = web(false);
        w.drain_commands();
        w.send(Ev::MenuAction(MenuAction::Settings));
        assert_eq!(w.drain_commands(), open_settings(None));
    }

    #[test]
    fn ctrl_comma_is_the_settings_shortcut_in_any_focus() {
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        let mut w = web(false);
        w.drain_commands();
        assert!(w.claims_key(Key::Char(','), ctrl));
        w.send(Ev::KeyPressed {
            key: Key::Char(','),
            modifiers: ctrl,
        });
        assert_eq!(w.drain_commands(), open_settings(None));
        // without Ctrl a comma stays with the text field
        assert!(!w.claims_key(Key::Char(','), Modifiers::default()));
    }

    #[test]
    fn the_user_menu_has_account_instead_of_api_tokens_and_it_opens_that_category() {
        let mut w = web(false);
        assert_eq!(
            w.view().header.unwrap().user_menu,
            [
                UserMenuItem::Account,
                UserMenuItem::AccountSavedSearches,
                UserMenuItem::SignOut
            ]
        );
        w.drain_commands();
        w.send(Ev::UserMenuItemChosen {
            item: UserMenuItem::Account,
            server: None,
        });
        assert_eq!(
            w.drain_commands(),
            open_settings(Some(SettingsCategory::Account))
        );
    }

    #[test]
    fn the_guests_sign_in_opens_the_sign_in_category() {
        let mut w = SearchWindow::new(
            vec![Source::server("media", "srv", "Media")],
            Platform {
                web: true,
                viewer: locate64_core::search_window::Viewer::Guest,
                ..Platform::default()
            },
        );
        w.drain_commands();
        w.send(Ev::UserMenuItemChosen {
            item: UserMenuItem::SignIn,
            server: None,
        });
        assert_eq!(
            w.drain_commands(),
            open_settings(Some(SettingsCategory::SignIn))
        );
    }
}
