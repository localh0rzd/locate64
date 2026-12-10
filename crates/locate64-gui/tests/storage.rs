//! The storage jobs of the host (view settings, Saved searches, User menu),
//! driven by the commands a real search window emits.

use locate64_core::search_window::{
    Platform, SavedSearch, SavedSearchStore, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceId, UserMenuItem, ViewMode, ViewSettings,
};
use locate64_core::{Config, TokenStorage};
use locate64_gui::server::TransportError;
use locate64_gui::server::{Method, Request, Response, ServerSearcher, TokenStore, Transport};
use locate64_gui::storage::{
    Lane, Storage, StorageJob, StorageQueue, UserMenuResult, job_for, user_menu_action,
};
use serde_json::json;
use std::sync::{Arc, Mutex};

const URL: &str = "http://srv.test";

#[derive(Clone, Default)]
struct Fake {
    seen: Arc<Mutex<Vec<Request>>>,
    saved_ok: bool,
}

impl Transport for Fake {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        self.seen.lock().unwrap().push(request.clone());
        let ok = |status, body| {
            Ok(Response {
                status,
                body,
                cookie: None,
                retry_after: None,
            })
        };
        let path = request.url.strip_prefix(URL).unwrap_or(&request.url);
        match (request.method, path) {
            (Method::Get, "/api/v1/databases") => ok(200, json!([{"name": "media"}])),
            (Method::Get, "/api/v1/saved-searches") => ok(
                200,
                json!([{"id": 3, "name": "docs", "query": "ext:pdf", "view_settings": {}}]),
            ),
            (Method::Post, "/api/v1/saved-searches") if self.saved_ok => ok(201, json!({"id": 12})),
            _ => Err("refused".into()),
        }
    }
}

struct Tokens;
impl TokenStore for Tokens {
    fn token(&self, _: &str, _: TokenStorage) -> Option<String> {
        Some("tok".into())
    }
}

fn storage(dir: &std::path::Path, saved_ok: bool) -> Storage {
    let config = Config::parse(&format!(
        "[servers.'{URL}']\nusername = 'ann'\ntoken_id = 7\ntoken_storage = 'file'\n"
    ))
    .unwrap();
    let servers = ServerSearcher::discover(
        &config,
        &Tokens,
        Box::new(Fake {
            saved_ok,
            ..Fake::default()
        }),
    );
    Storage::new(dir, Arc::new(servers))
}

fn window() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("media@srv", URL, "media"),
        ],
        Platform::default(),
    )
}

/// Runs every storage command the window has emitted and feeds the answers back.
fn settle(w: &mut SearchWindow, s: &Storage) {
    loop {
        let jobs: Vec<StorageJob> = w.drain_commands().iter().filter_map(job_for).collect();
        if jobs.is_empty() {
            return;
        }
        for job in jobs {
            for e in s.execute(job) {
                w.send(e);
            }
        }
    }
}

#[test]
fn opening_loads_the_view_settings_and_a_missing_file_means_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::Opened);
    let cmds = w.drain_commands();
    assert_eq!(
        cmds.iter().filter_map(job_for).collect::<Vec<_>>(),
        [StorageJob::LoadViewSettings(SourceId::new("home"))]
    );
    let events = s.execute(StorageJob::LoadViewSettings(SourceId::new("home")));
    assert_eq!(
        events,
        [Ev::ViewSettingsLoaded {
            database: SourceId::new("home"),
            settings: None
        }]
    );
}

#[test]
fn a_changed_view_is_persisted_and_comes_back_on_the_next_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::Opened);
    settle(&mut w, &s);
    w.send(Ev::ViewSwitched(ViewMode::List));
    settle(&mut w, &s);

    let mut again = SearchWindow::new(vec![Source::local("home")], Platform::default());
    again.send(Ev::Opened);
    settle(&mut again, &s);
    assert_eq!(again.view().view_mode, ViewMode::List);
}

#[test]
fn a_local_save_is_stored_and_answered() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let mut w = window();
    w.send(Ev::QueryChanged("ext:rs".into()));
    w.drain_commands();
    w.send(Ev::SaveSearchRequested {
        name: Some("rust".into()),
        store: SavedSearchStore::Local,
    });
    let cmds = w.drain_commands();
    let job = cmds.iter().find_map(job_for).expect("a SaveSearch command");
    let events = s.execute(job);
    assert!(matches!(
        events.as_slice(),
        [Ev::SaveSearchStored { id: None, .. }]
    ));
    for e in events {
        w.send(e);
    }
    // A later change goes out as a fresh save: nothing is stuck unanswered.
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::SaveSearch { .. }))
    );

    // Loaded again at the next start.
    let jobs = s.startup_jobs();
    assert!(jobs.contains(&StorageJob::LoadSavedSearches(SavedSearchStore::Local)));
    let mut fresh = window();
    for job in jobs {
        for e in s.execute(job) {
            fresh.send(e);
        }
    }
    assert!(
        fresh
            .view()
            .sidebar
            .saved_searches
            .iter()
            .any(|x| x.name == "rust" && x.query == "ext:rs")
    );
}

#[test]
fn an_unwritable_local_file_answers_failed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("saved-searches.json"), "garbage").unwrap();
    let s = storage(dir.path(), true);
    let search = SavedSearch {
        name: "a".into(),
        store: SavedSearchStore::Local,
        query: "x".into(),
        settings: ViewSettings::default(),
        id: None,
    };
    let key = search.key();
    assert_eq!(
        s.execute(StorageJob::SaveSearch(search)),
        [Ev::SaveSearchFailed { key }]
    );
}

#[test]
fn an_account_save_returns_the_servers_id_and_a_refusal_fails() {
    let dir = tempfile::tempdir().unwrap();
    let search = SavedSearch {
        name: "a".into(),
        store: SavedSearchStore::Account { server: URL.into() },
        query: "x".into(),
        settings: ViewSettings::default(),
        id: None,
    };
    let key = search.key();
    let ok = storage(dir.path(), true).execute(StorageJob::SaveSearch(search.clone()));
    assert_eq!(
        ok,
        [Ev::SaveSearchStored {
            key: key.clone(),
            id: Some(12)
        }]
    );
    let refused = storage(dir.path(), false).execute(StorageJob::SaveSearch(search));
    assert_eq!(refused, [Ev::SaveSearchFailed { key }]);
}

#[test]
fn startup_loads_local_and_each_servers_saved_searches() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let jobs = s.startup_jobs();
    assert_eq!(
        jobs,
        [
            StorageJob::LoadSavedSearches(SavedSearchStore::Local),
            StorageJob::LoadSavedSearches(SavedSearchStore::Account { server: URL.into() }),
        ]
    );
    let events = s.execute(jobs[1].clone());
    let [
        Ev::SavedSearchesLoaded {
            store,
            searches,
            skipped,
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}")
    };
    assert_eq!(*store, SavedSearchStore::Account { server: URL.into() });
    assert_eq!(searches[0].id, Some(3));
    assert_eq!(*skipped, 0);
}

#[test]
fn a_server_that_cannot_list_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let gone = StorageJob::LoadSavedSearches(SavedSearchStore::Account {
        server: "http://gone.test".into(),
    });
    assert_eq!(s.execute(gone), Vec::<Ev>::new());
}

#[test]
fn the_user_menu_sends_sign_out_to_settings_and_reloads_account_searches() {
    assert_eq!(
        user_menu_action(UserMenuItem::SignOut, Some(URL)),
        UserMenuResult::OpenSettings
    );
    assert_eq!(
        user_menu_action(UserMenuItem::Account, Some(URL)),
        UserMenuResult::Nothing
    );
    assert_eq!(
        user_menu_action(UserMenuItem::AccountSavedSearches, Some(URL)),
        UserMenuResult::Job(StorageJob::LoadSavedSearches(SavedSearchStore::Account {
            server: URL.into()
        }))
    );
    assert_eq!(
        user_menu_action(UserMenuItem::AccountSavedSearches, None),
        UserMenuResult::Nothing
    );
}

#[test]
fn history_stores_are_storage_jobs_written_next_to_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let job = job_for(&Cmd::StoreHistory {
        entries: vec!["ext:rs".into()],
    })
    .unwrap();
    assert_eq!(s.execute(job), Vec::<Ev>::new());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("history")).unwrap(),
        "ext:rs\n"
    );
    assert_eq!(
        job_for(&Cmd::ScheduleDebounce {
            generation: 1,
            delay_ms: 1
        }),
        None
    );
}

fn account_search() -> SavedSearch {
    SavedSearch {
        name: "a".into(),
        store: SavedSearchStore::Account { server: URL.into() },
        query: "x".into(),
        settings: ViewSettings::default(),
        id: None,
    }
}

#[test]
fn jobs_the_model_waits_on_have_a_failure_fallback() {
    let search = account_search();
    assert_eq!(
        StorageJob::SaveSearch(search.clone()).fallback_events(),
        [Ev::SaveSearchFailed { key: search.key() }]
    );
    assert_eq!(
        StorageJob::LoadViewSettings(SourceId::new("home")).fallback_events(),
        [Ev::ViewSettingsLoaded {
            database: SourceId::new("home"),
            settings: None
        }]
    );
    assert!(
        StorageJob::StoreHistory(vec!["x".into()])
            .fallback_events()
            .is_empty()
    );
    assert!(
        StorageJob::LoadSavedSearches(SavedSearchStore::Local)
            .fallback_events()
            .is_empty()
    );
}

#[test]
fn files_and_server_calls_use_different_lanes() {
    assert_eq!(
        StorageJob::LoadViewSettings(SourceId::new("h")).lane(),
        Lane::Local
    );
    assert_eq!(
        StorageJob::StoreHistory(vec!["x".into()]).lane(),
        Lane::Local
    );
    assert_eq!(
        StorageJob::SaveSearch(account_search()).lane(),
        Lane::Remote
    );
    assert_eq!(
        StorageJob::LoadSavedSearches(SavedSearchStore::Account { server: URL.into() }).lane(),
        Lane::Remote
    );
    let local = SavedSearch {
        store: SavedSearchStore::Local,
        ..account_search()
    };
    assert_eq!(StorageJob::SaveSearch(local).lane(), Lane::Local);
}

/// A Server whose transport panics.
struct Panicking;
impl Transport for Panicking {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        if request.url.ends_with("/databases") {
            return Ok(Response {
                status: 200,
                body: json!([{"name": "media"}]),
                cookie: None,
                retry_after: None,
            });
        }
        panic!("transport blew up");
    }
}

#[test]
fn a_panicking_job_still_answers_the_model_and_the_worker_lives_on() {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::parse(&format!(
        "[servers.'{URL}']\nusername = 'ann'\ntoken_id = 7\ntoken_storage = 'file'\n"
    ))
    .unwrap();
    let servers = ServerSearcher::discover(&config, &Tokens, Box::new(Panicking));
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let queue = StorageQueue::spawn(Storage::new(dir.path(), Arc::new(servers)), move |events| {
        tx.lock().unwrap().send(events).unwrap();
    });
    let search = account_search();
    queue
        .submit(StorageJob::SaveSearch(search.clone()))
        .unwrap();
    let got = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    assert_eq!(got, [Ev::SaveSearchFailed { key: search.key() }]);
    // The same lane still works afterwards.
    queue
        .submit(StorageJob::SaveSearch(account_search()))
        .unwrap();
    assert!(rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok());
}

#[test]
fn a_local_job_does_not_wait_behind_a_stuck_server_call() {
    struct StuckTransport(Mutex<Option<std::sync::mpsc::Receiver<()>>>);
    impl Transport for StuckTransport {
        fn send(&self, request: &Request) -> Result<Response, TransportError> {
            if request.url.ends_with("/databases") {
                return Ok(Response {
                    status: 200,
                    body: json!([]),
                    cookie: None,
                    retry_after: None,
                });
            }
            if let Some(rx) = self.0.lock().unwrap().take() {
                let _ = rx.recv_timeout(std::time::Duration::from_secs(20));
            }
            Err("late".into())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let (release, hold) = std::sync::mpsc::channel();
    let config = Config::parse(&format!(
        "[servers.'{URL}']\nusername = 'ann'\ntoken_id = 7\ntoken_storage = 'file'\n"
    ))
    .unwrap();
    let servers = ServerSearcher::discover(
        &config,
        &Tokens,
        Box::new(StuckTransport(Mutex::new(Some(hold)))),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let queue = StorageQueue::spawn(Storage::new(dir.path(), Arc::new(servers)), move |events| {
        tx.lock().unwrap().send(events).unwrap();
    });
    queue
        .submit(StorageJob::LoadSavedSearches(SavedSearchStore::Account {
            server: URL.into(),
        }))
        .unwrap();
    queue
        .submit(StorageJob::LoadViewSettings(SourceId::new("home")))
        .unwrap();
    let first = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    assert!(
        matches!(first.as_slice(), [Ev::ViewSettingsLoaded { .. }]),
        "{first:?}"
    );
    release.send(()).unwrap();
}

#[test]
fn a_job_for_a_gone_worker_comes_back_as_its_fallback() {
    let queue = StorageQueue::disconnected();
    let search = account_search();
    assert_eq!(
        queue.submit(StorageJob::SaveSearch(search.clone())),
        Err(vec![Ev::SaveSearchFailed { key: search.key() }])
    );
    assert_eq!(
        queue.submit(StorageJob::LoadViewSettings(SourceId::new("h"))),
        Err(vec![Ev::ViewSettingsLoaded {
            database: SourceId::new("h"),
            settings: None
        }])
    );
}

#[test]
fn a_panicking_deliver_does_not_end_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let count = Arc::new(Mutex::new(0));
    let seen = count.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let queue = StorageQueue::spawn(s, move |_| {
        let mut n = seen.lock().unwrap();
        *n += 1;
        let first = *n == 1;
        drop(n);
        tx.lock().unwrap().send(()).unwrap();
        assert!(!first, "deliver blew up");
    });
    for _ in 0..2 {
        queue
            .submit(StorageJob::LoadViewSettings(SourceId::new("home")))
            .unwrap();
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    }
    assert_eq!(*count.lock().unwrap(), 2);
}

fn history_window(limit: u32, stored: &[&str]) -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![Source::local("home")],
        Platform {
            history_limit: Some(limit),
            ..Platform::default()
        },
    );
    w.send(Ev::HistoryLoaded(
        stored.iter().map(|s| s.to_string()).collect(),
    ));
    w.drain_commands();
    w
}

fn use_query(w: &mut SearchWindow, query: &str) {
    w.send(Ev::QueryChanged(query.into()));
    w.send(Ev::CursorMoved(query.chars().count()));
    w.send(Ev::EnterPressed);
}

#[test]
fn a_lowered_history_limit_cuts_the_history_file_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let history = locate64_gui::history::HistoryFile::in_dir(dir.path());
    history
        .store(&["c".into(), "b".into(), "a".into()])
        .unwrap();
    let mut w = history_window(10, &["c", "b", "a"]);
    w.send(Ev::HistoryLimitChanged(1));
    settle(&mut w, &s);
    assert_eq!(history.load(), ["c"]);
}

#[test]
fn a_raised_history_limit_keeps_more_entries_in_the_file_than_the_startup_limit() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let history = locate64_gui::history::HistoryFile::in_dir(dir.path());
    let mut w = history_window(2, &[]);
    w.send(Ev::HistoryLimitChanged(4));
    for q in ["a", "b", "c", "d"] {
        use_query(&mut w, q);
        settle(&mut w, &s);
    }
    assert_eq!(history.load(), ["d", "c", "b", "a"]);
}

#[test]
fn a_query_with_a_line_break_is_not_written_as_several_entries() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let history = locate64_gui::history::HistoryFile::in_dir(dir.path());
    let mut w = history_window(10, &[]);
    use_query(&mut w, "one\ntwo");
    settle(&mut w, &s);
    use_query(&mut w, "three");
    settle(&mut w, &s);
    assert_eq!(history.load(), ["three"]);
}

#[test]
fn an_account_load_names_its_connection_and_a_local_one_or_a_failure_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage(dir.path(), true);
    let account = StorageJob::LoadSavedSearches(SavedSearchStore::Account { server: URL.into() });
    let (events, origin) = s.execute_with_origin(account);
    assert_eq!(events.len(), 1);
    assert!(origin.is_some());
    let (_, origin) = s.execute_with_origin(StorageJob::LoadSavedSearches(SavedSearchStore::Local));
    assert!(origin.is_none());
    let gone = StorageJob::LoadSavedSearches(SavedSearchStore::Account {
        server: "http://gone.test".into(),
    });
    let (events, origin) = s.execute_with_origin(gone);
    assert!(events.is_empty());
    assert!(origin.is_none());
}
