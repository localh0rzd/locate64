//! The GUI host that runs and watches Updates, driven by fakes: no real scan,
//! no window, no desktop notification.

use locate64_core::search_window::{SearchWindowEvent as Ev, SourceId};
use locate64_core::settings_window::{ServerConfigPart, SettingsWindowEvent as SEv, UpdateFailure};
use locate64_core::{UpdateOutcome, UpdatePhase, lock_path, server_source_id};
use locate64_gui::server::TransportError;
use locate64_gui::server::{CancelSignal, Method, Request, Response, StreamReply, Transport};
use locate64_gui::update_host::{
    Announcement, BUSY_POLL, ChildExit, IDLE_POLL, NewsKind, Notices, Notifier, ProcessRunner,
    ServerLink, UpdateChild, UpdateHost, UpdateNews, search_event, server_news, server_update_call,
    settings_event, watch_server_events,
};
use std::collections::VecDeque;
use std::io;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn t(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// What the fake `locate64 update` processes did, shared with the test.
#[derive(Default)]
struct Spawns {
    started: Vec<String>,
    /// Exit codes of the started children, set by the test; `None` = still running.
    exits: Vec<Arc<Mutex<Option<i32>>>>,
}

struct FakeRunner(Arc<Mutex<Spawns>>);

struct FakeChild(Arc<Mutex<Option<i32>>>);

impl UpdateChild for FakeChild {
    fn try_wait(&mut self) -> io::Result<Option<ChildExit>> {
        Ok(self.0.lock().unwrap().map(|c| ChildExit { code: Some(c) }))
    }
}

impl ProcessRunner for FakeRunner {
    fn spawn(&self, database: &str) -> io::Result<Box<dyn UpdateChild>> {
        let mut s = self.0.lock().unwrap();
        s.started.push(database.to_string());
        let exit = Arc::new(Mutex::new(None));
        s.exits.push(exit.clone());
        Ok(Box::new(FakeChild(exit)))
    }
}

struct Fixture {
    spawns: Arc<Mutex<Spawns>>,
    runtime: tempfile::TempDir,
    data: tempfile::TempDir,
    host: UpdateHost,
}

fn fixture() -> Fixture {
    let spawns = Arc::new(Mutex::new(Spawns::default()));
    let runtime = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let host = UpdateHost::new(
        Box::new(FakeRunner(spawns.clone())),
        runtime.path().to_path_buf(),
        data.path().to_path_buf(),
        Box::new(|| t(1_000)),
    );
    Fixture {
        spawns,
        runtime,
        data,
        host,
    }
}

impl Fixture {
    fn started(&self) -> Vec<String> {
        self.spawns.lock().unwrap().started.clone()
    }

    fn exit(&self, child: usize, code: i32) {
        *self.spawns.lock().unwrap().exits[child].lock().unwrap() = Some(code);
    }
}

fn finished(news: &[UpdateNews]) -> Vec<(String, UpdateOutcome)> {
    news.iter()
        .filter_map(|n| match &n.kind {
            NewsKind::Finished { outcome, .. } => Some((n.database.clone(), *outcome)),
            _ => None,
        })
        .collect()
}

/// Plays an Update started outside the GUI: holds the Database's lock and
/// publishes a progress file, until dropped.
struct External {
    _lock: std::fs::File,
    progress: std::path::PathBuf,
}

fn external_update(runtime: &Path, data: &Path, database: &str) -> External {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path(data, database))
        .unwrap();
    fs4::FileExt::lock(&lock).unwrap();
    let progress = locate64_core::progress_path(runtime, database);
    std::fs::write(
        &progress,
        r#"{"phase":"scanning","files":7,"folders":3,"bytes":99,"errors":0,
            "recent_dir":"/srv/a","started_ms":900000,"pid":1,"trigger":"timer",
            "started_by_hand":false,"previous_entries":100}"#,
    )
    .unwrap();
    External {
        _lock: lock,
        progress,
    }
}

impl External {
    fn end(self) {
        std::fs::remove_file(&self.progress).unwrap();
        // the lock is released as the file closes
    }
}

#[test]
fn a_requested_update_runs_the_cli_and_its_exit_becomes_finished() {
    let mut f = fixture();
    assert!(f.host.start("home").is_empty());
    assert!(f.host.poll().is_empty());
    assert_eq!(f.started(), ["home"]);

    f.exit(0, 0);
    let news = f.host.poll();
    assert_eq!(
        finished(&news),
        [("home".to_string(), UpdateOutcome::Succeeded)]
    );
}

#[test]
fn two_requested_updates_run_one_after_another() {
    let mut f = fixture();
    f.host.start("home");
    let queued = f.host.start("media");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].kind, NewsKind::Queued);
    assert_eq!(queued[0].database, "media");

    f.host.poll();
    assert_eq!(f.started(), ["home"], "media waits");

    f.exit(0, 0);
    let news = f.host.poll();
    assert_eq!(
        finished(&news),
        [("home".to_string(), UpdateOutcome::Succeeded)]
    );
    assert_eq!(f.started(), ["home", "media"]);
}

#[test]
fn exit_codes_map_to_outcomes() {
    let mut f = fixture();
    f.host.start("a");
    f.host.start("b");
    f.host.start("c");
    f.host.poll();
    f.exit(0, 130);
    assert_eq!(
        finished(&f.host.poll()),
        [("a".into(), UpdateOutcome::Cancelled)]
    );
    f.exit(1, 1);
    let news = f.host.poll();
    assert_eq!(finished(&news), [("b".into(), UpdateOutcome::Failed)]);
    let NewsKind::Finished { problem, .. } = &news[0].kind else {
        panic!()
    };
    assert!(problem.as_deref().unwrap().contains("code 1"));
}

#[test]
fn stopping_a_queued_update_removes_it_without_a_stop_file() {
    let mut f = fixture();
    f.host.start("home");
    f.host.start("media");
    f.host.poll();
    let news = f.host.stop("media");
    assert_eq!(
        finished(&news),
        [("media".to_string(), UpdateOutcome::Cancelled)]
    );
    f.exit(0, 0);
    f.host.poll();
    assert_eq!(f.started(), ["home"]);
    assert!(!locate64_core::stop_path(f.runtime.path(), "media").exists());
}

#[test]
fn an_update_started_outside_the_gui_shows_up_and_can_be_stopped() {
    let mut f = fixture();
    let ext = external_update(f.runtime.path(), f.data.path(), "home");

    let news = f.host.poll();
    let [
        UpdateNews {
            server: None,
            database,
            kind: NewsKind::Progress(report),
        },
    ] = news.as_slice()
    else {
        panic!("{news:?}")
    };
    assert_eq!(database, "home");
    assert_eq!(report.progress.files, 7);
    assert_eq!(report.previous_entries, Some(100));
    assert_eq!(report.now, t(1_000));
    assert_eq!(f.host.poll_interval(), BUSY_POLL);

    assert!(f.host.stop("home").is_empty());
    assert!(locate64_core::stop_path(f.runtime.path(), "home").exists());

    ext.end();
    let news = f.host.poll();
    assert_eq!(finished(&news), [("home".into(), UpdateOutcome::Cancelled)]);
    assert_eq!(f.host.poll_interval(), IDLE_POLL);
}

#[test]
fn an_external_update_that_ends_unasked_is_done_if_it_left_a_newer_index() {
    let mut f = fixture();
    let ext = external_update(f.runtime.path(), f.data.path(), "home");
    f.host.poll();
    // the Update started at 900 s after the epoch; any file written now is newer
    std::fs::write(locate64_core::index_path(f.data.path(), "home"), b"x").unwrap();
    ext.end();
    assert_eq!(
        finished(&f.host.poll()),
        [("home".into(), UpdateOutcome::Succeeded)]
    );
}

#[test]
fn an_external_update_that_ends_unasked_without_a_newer_index_is_unknown() {
    let mut f = fixture();
    let ext = external_update(f.runtime.path(), f.data.path(), "home");
    f.host.poll();
    ext.end();
    let news = f.host.poll();
    assert_eq!(finished(&news), [("home".into(), UpdateOutcome::Failed)]);
    let NewsKind::Finished { problem, .. } = &news[0].kind else {
        panic!()
    };
    assert!(problem.as_deref().unwrap().contains("unknown"));
}

#[test]
fn a_stop_before_the_child_holds_its_lock_is_retried() {
    let mut f = fixture();
    f.host.start("home");
    f.host.poll();
    // spawned, but no lock yet: nothing to write the request for
    assert!(f.host.stop("home").is_empty());
    assert!(!locate64_core::stop_path(f.runtime.path(), "home").exists());

    let _ext = external_update(f.runtime.path(), f.data.path(), "home");
    f.host.poll();
    assert!(locate64_core::stop_path(f.runtime.path(), "home").exists());
}

#[test]
fn starting_an_update_that_runs_outside_the_gui_is_ignored() {
    let mut f = fixture();
    let _ext = external_update(f.runtime.path(), f.data.path(), "home");
    f.host.poll();
    assert!(f.host.start("home").is_empty());
    f.host.poll();
    assert!(
        f.started().is_empty(),
        "no second child, so no Locked failure"
    );
}

#[test]
fn polling_is_slow_while_nothing_runs_and_fast_while_something_does() {
    let mut f = fixture();
    assert_eq!(f.host.poll_interval(), IDLE_POLL);
    f.host.start("home");
    assert_eq!(f.host.poll_interval(), BUSY_POLL);
}

#[cfg(unix)]
#[test]
fn the_real_runner_starts_the_cli_with_config_data_dir_and_gui_trigger() {
    use locate64_gui::update_host::ExeRunner;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("locate64");
    let out = dir.path().join("args");
    std::fs::write(
        &exe,
        format!("#!/bin/sh\necho \"$@\" > {}\nexit 130\n", out.display()),
    )
    .unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        ExeRunner::cli_next_to(&dir.path().join("locate64-gui")),
        exe
    );
    let runner = ExeRunner::new(exe, "/c/config.toml".into(), "/d".into());
    let mut child = runner.spawn("home").unwrap();
    let mut exit = None;
    crate::support::until("the stub exits", || {
        exit = child.try_wait().unwrap();
        exit.is_some()
    });
    let exit = exit.unwrap();
    assert_eq!(exit.code, Some(130));
    assert_eq!(
        std::fs::read_to_string(out).unwrap().trim(),
        "--config /c/config.toml --data-dir /d update --trigger gui home"
    );
}

#[cfg(unix)]
#[test]
fn closing_the_gui_leaves_a_running_child_running() {
    use locate64_gui::update_host::ExeRunner;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("locate64");
    let marker = dir.path().join("finished");
    // The stub works only once the test lets it, so it is running when the
    // host is dropped; the guard lets it go however the test ends.
    let go = dir.path().join("go");
    struct Go(PathBuf);
    impl Drop for Go {
        fn drop(&mut self) {
            let _ = std::fs::write(&self.0, "");
        }
    }
    let go = Go(go);
    std::fs::write(
        &exe,
        format!(
            "#!/bin/sh\nwhile [ ! -e {} ]; do sleep 0.01; done\necho done > {}\n",
            go.0.display(),
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut host = UpdateHost::new(
        Box::new(ExeRunner::new(exe, "/c".into(), "/d".into())),
        dir.path().join("run"),
        dir.path().join("data"),
        Box::new(SystemTime::now),
    );
    host.start("home");
    host.poll();
    drop(host);
    drop(go);
    crate::support::until("the child finishes its work", || marker.exists());
}

// ------------------------------------------------------------ notifications

type Shown = Vec<(Option<String>, String, UpdateOutcome)>;

#[derive(Clone, Default)]
struct FakeNotifier(Arc<Mutex<Shown>>);

impl Notifier for FakeNotifier {
    fn notify(&self, server: Option<&str>, database: &str, outcome: UpdateOutcome) {
        self.0
            .lock()
            .unwrap()
            .push((server.map(str::to_string), database.to_string(), outcome));
    }
}

fn end_of(server: Option<&str>, database: &str, outcome: UpdateOutcome) -> UpdateNews {
    UpdateNews {
        server: server.map(str::to_string),
        database: database.to_string(),
        kind: NewsKind::Finished {
            outcome,
            problem: None,
            result: None,
            now: t(5),
        },
    }
}

#[test]
fn both_models_asking_for_one_end_show_one_notification() {
    let fake = FakeNotifier::default();
    let mut notices = Notices::new(Box::new(fake.clone()));
    notices.observe(&end_of(None, "home", UpdateOutcome::Failed));
    notices.show(None, "home", UpdateOutcome::Failed);
    notices.show(None, "home", UpdateOutcome::Failed);
    assert_eq!(fake.0.lock().unwrap().len(), 1);

    // the next end notifies again
    notices.observe(&end_of(None, "home", UpdateOutcome::Failed));
    notices.show(None, "home", UpdateOutcome::Failed);
    assert_eq!(fake.0.lock().unwrap().len(), 2);
}

#[test]
fn a_silenced_end_shows_no_notification_but_the_next_one_does() {
    let fake = FakeNotifier::default();
    let mut notices = Notices::new(Box::new(fake.clone()));
    notices.observe(&end_of(Some("http://s"), "docs", UpdateOutcome::Failed));
    // a Resync said the end of that Update is unknown
    notices.silence(Some("http://s"), "docs");
    notices.show(Some("http://s"), "docs", UpdateOutcome::Failed);
    assert!(fake.0.lock().unwrap().is_empty());

    notices.observe(&end_of(Some("http://s"), "docs", UpdateOutcome::Failed));
    notices.show(Some("http://s"), "docs", UpdateOutcome::Failed);
    assert_eq!(fake.0.lock().unwrap().len(), 1);
}

#[test]
fn notifications_are_per_server_and_database() {
    let fake = FakeNotifier::default();
    let mut notices = Notices::new(Box::new(fake.clone()));
    notices.observe(&end_of(Some("http://s/"), "docs", UpdateOutcome::Failed));
    notices.observe(&end_of(None, "docs", UpdateOutcome::Failed));
    // the search window names the Server in its normal form, Settings as given
    notices.show(Some("http://s"), "docs", UpdateOutcome::Failed);
    notices.show(Some("http://s/"), "docs", UpdateOutcome::Failed);
    notices.show(None, "docs", UpdateOutcome::Failed);
    assert_eq!(fake.0.lock().unwrap().len(), 2);
}

#[test]
fn a_notify_for_an_end_the_host_never_announced_is_dropped() {
    let fake = FakeNotifier::default();
    let mut notices = Notices::new(Box::new(fake.clone()));
    notices.show(None, "home", UpdateOutcome::Failed);
    assert!(fake.0.lock().unwrap().is_empty());
}

// ------------------------------------------------------------ model events

#[test]
fn news_maps_to_search_and_settings_events() {
    let local = end_of(None, "home", UpdateOutcome::Cancelled);
    assert_eq!(
        search_event(&local),
        Some(Ev::UpdateFinished {
            source: SourceId::new("home"),
            outcome: UpdateOutcome::Cancelled,
            now: t(5),
        })
    );
    assert_eq!(
        settings_event(&local),
        Some(SEv::UpdateFinished {
            database: "home".into(),
            result: Err(UpdateFailure::Cancelled),
            now: t(5),
        })
    );

    let remote = end_of(Some("http://s"), "docs", UpdateOutcome::Succeeded);
    assert_eq!(
        search_event(&remote),
        Some(Ev::UpdateFinished {
            source: server_source_id("http://s", "docs"),
            outcome: UpdateOutcome::Succeeded,
            now: t(5),
        })
    );
    assert_eq!(
        settings_event(&remote),
        Some(SEv::ServerUpdateFinished {
            server: "http://s".into(),
            database: "docs".into(),
            outcome: UpdateOutcome::Succeeded,
            now: t(5),
        })
    );
}

// ------------------------------------------------------------------ Server

#[derive(Default)]
struct FakeServer {
    requests: Mutex<Vec<(Method, String)>>,
    status: Mutex<u16>,
    /// How many `/user` requests still fail with no answer.
    user_fails: Mutex<usize>,
    /// Streams to play, one per connection; the signal is cancelled after the last.
    streams: Mutex<VecDeque<Vec<&'static str>>>,
    /// The headers of each stream request.
    stream_headers: Mutex<Vec<Vec<(String, String)>>>,
    cancel: CancelSignal,
    /// The signal each stream request was given.
    signals: Mutex<Vec<CancelSignal>>,
}

impl Transport for FakeServer {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        self.requests
            .lock()
            .unwrap()
            .push((request.method, request.url.clone()));
        let mut fails = self.user_fails.lock().unwrap();
        if request.url.ends_with("/api/v1/user") && *fails > 0 {
            *fails -= 1;
            return Err("connection refused".into());
        }
        let status = *self.status.lock().unwrap();
        Ok(Response {
            status: if status == 0 { 200 } else { status },
            body: serde_json::json!({"username": "a", "is_admin": true}),
            cookie: None,
            retry_after: None,
        })
    }

    fn send_streaming(
        &self,
        request: &Request,
        cancel: &CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<StreamReply, TransportError> {
        self.signals.lock().unwrap().push(cancel.clone());
        self.requests
            .lock()
            .unwrap()
            .push((request.method, request.url.clone()));
        self.stream_headers
            .lock()
            .unwrap()
            .push(request.headers.clone());
        let lines = self.streams.lock().unwrap().pop_front().unwrap_or_default();
        for l in lines {
            on_line(l);
        }
        if self.streams.lock().unwrap().is_empty() {
            self.cancel.cancel();
        }
        Ok(StreamReply::Lines)
    }
}

fn link() -> ServerLink {
    ServerLink {
        url: "http://s".into(),
        token: "tok".into(),
    }
}

#[test]
fn sse_events_reach_the_models_as_news() {
    let server = FakeServer::default();
    server.streams.lock().unwrap().push_back(vec![
        "id: 1-1",
        "event: update_started",
        r#"data: {"database":"docs","trigger":"manual"}"#,
        "event: update_progress",
        r#"data: {"database":"docs","phase":"building"}"#,
        "event: update_detail",
        r#"data: {"database":"docs","phase":"scanning","files":5,"folders":2,"bytes":10,"errors":1,"recent_dir":"/x","started":900,"previous_entries":50}"#,
        "event: update_cancelled",
        r#"data: {"database":"docs"}"#,
        "event: index_updated",
        r#"data: {"database":"docs","index_version":"v"}"#,
    ]);
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(1_000),
        Duration::ZERO,
        &mut |n| all.push(n),
    );

    assert_eq!(
        all[0],
        Announcement::Admin {
            server: "http://s".into(),
            admin: true
        }
    );
    assert_eq!(
        all[1],
        Announcement::Answered {
            server: "http://s".into()
        }
    );
    // "Index updated" is the last thing the stream said, and no Update news
    assert_eq!(
        all.last(),
        Some(&Announcement::IndexUpdated {
            server: "http://s".into(),
            database: "docs".into()
        })
    );
    assert_eq!(
        all.last().unwrap().search_events(),
        [Ev::IndexUpdated {
            source: locate64_core::server_source_id("http://s", "docs")
        }]
    );
    let got: Vec<UpdateNews> = all[2..all.len() - 1]
        .iter()
        .map(|a| match a {
            Announcement::Update(n) => n.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(got[0].kind, NewsKind::Phase(UpdatePhase::Scanning));
    assert_eq!(got[1].kind, NewsKind::Phase(UpdatePhase::Building));
    let NewsKind::Progress(report) = &got[2].kind else {
        panic!("{:?}", got[2])
    };
    assert_eq!(
        (
            report.progress.files,
            report.progress.folders,
            report.progress.errors
        ),
        (5, 2, 1)
    );
    assert_eq!(report.progress.recent_dir, "/x");
    assert_eq!(report.progress.started, t(900));
    assert_eq!(report.previous_entries, Some(50));
    assert_eq!(report.now, t(1_000));
    assert_eq!(
        finished(&got),
        [("docs".to_string(), UpdateOutcome::Cancelled)]
    );
    assert_eq!(got.len(), 4, "index_updated is not Update progress");
    assert!(got.iter().all(|n| n.server.as_deref() == Some("http://s")));

    // detail reaches the sidebar and Settings for the Admin
    assert!(matches!(
        search_event(&got[2]),
        Some(Ev::UpdateProgressReported { .. })
    ));
    assert!(matches!(
        settings_event(&got[2]),
        Some(SEv::ServerUpdateDetailReceived { .. })
    ));
    assert!(matches!(
        all[0].search_events().as_slice(),
        [Ev::ServerAdminChanged { admin: true, .. }]
    ));
}

#[test]
fn config_changed_reaches_the_settings_model_as_the_part_to_refetch() {
    use locate64_core::settings_window::ServerConfigPart;
    let server = FakeServer::default();
    server.streams.lock().unwrap().push_back(vec![
        "event: config_changed",
        r#"data: {"part":"databases","database":"docs"}"#,
        "event: config_changed",
        r#"data: {"part":"web_links"}"#,
        "event: config_changed",
        r#"data: {"part":"nonsense"}"#,
    ]);
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(1_000),
        Duration::ZERO,
        &mut |n| all.push(n),
    );
    let changed: Vec<&Announcement> = all
        .iter()
        .filter(|a| matches!(a, Announcement::ConfigChanged { .. }))
        .collect();
    assert_eq!(changed.len(), 2, "an unknown part is ignored");
    assert_eq!(
        changed[0].settings_events(),
        vec![SEv::ServerConfigChanged {
            server: "http://s".into(),
            part: ServerConfigPart::Databases,
            database: Some("docs".into()),
        }]
    );
    assert!(matches!(
        changed[1].settings_events().as_slice(),
        [SEv::ServerConfigChanged {
            part: ServerConfigPart::WebLinks,
            database: None,
            ..
        }]
    ));
    assert!(changed[0].search_events().is_empty());
}

#[test]
fn a_change_of_the_account_saved_searches_reaches_the_search_window_only() {
    use locate64_core::settings_window::ServerConfigPart;
    let server = FakeServer::default();
    server.streams.lock().unwrap().push_back(vec![
        "event: config_changed",
        r#"data: {"part":"saved_searches"}"#,
    ]);
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(1_000),
        Duration::ZERO,
        &mut |n| all.push(n),
    );
    let changed = all
        .iter()
        .find(|a| matches!(a, Announcement::ConfigChanged { .. }))
        .expect("the part is known");
    assert_eq!(
        changed.search_events(),
        vec![Ev::ServerSavedSearchesChanged {
            server: "http://s".into()
        }]
    );
    // Settings is told the part too, and ignores it
    assert!(matches!(
        changed.settings_events().as_slice(),
        [SEv::ServerConfigChanged {
            part: ServerConfigPart::SavedSearches,
            ..
        }]
    ));
}

#[test]
fn a_lost_stream_is_reopened_with_the_last_event_id() {
    let server = FakeServer::default();
    {
        let mut streams = server.streams.lock().unwrap();
        streams.push_back(vec![
            "id: 7-1",
            "event: update_started",
            r#"data: {"database":"a"}"#,
            "id: 7-2",
            "event: update_finished",
            r#"data: {"database":"a","duration_ms":1}"#,
        ]);
        streams.push_back(vec![
            "id: 7-3",
            "event: update_started",
            r#"data: {"database":"b"}"#,
        ]);
    }
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(1),
        Duration::ZERO,
        &mut |n| all.push(n),
    );
    let answered = Announcement::Answered {
        server: "http://s".into(),
    };
    let names: Vec<String> = all
        .iter()
        .map(|a| match a {
            Announcement::Update(n) => n.database.clone(),
            Announcement::Answered { .. } => "answered".into(),
            Announcement::Admin { .. } => "admin".into(),
            other => panic!("{other:?}"),
        })
        .collect();
    // each stream opens with its own Answered
    assert_eq!(
        names,
        ["admin", "answered", "a", "a", "admin", "answered", "b"]
    );
    assert_eq!(all[1], answered);
    assert_eq!(all[5], answered);
    let headers = server.stream_headers.lock().unwrap().clone();
    assert_eq!(headers.len(), 2);
    assert!(!headers[0].iter().any(|(n, _)| n == "Last-Event-ID"));
    assert!(headers[1].contains(&("Last-Event-ID".to_string(), "7-2".to_string())));
}

#[test]
fn a_stream_that_opens_without_the_user_answering_still_proves_the_server_answered() {
    let server = FakeServer::default();
    *server.user_fails.lock().unwrap() = 1;
    // a keepalive comment is the first line
    server
        .streams
        .lock()
        .unwrap()
        .push_back(vec![": keepalive", ": keepalive"]);
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(1),
        Duration::ZERO,
        &mut |n| all.push(n),
    );
    let answered = Announcement::Answered {
        server: "http://s".into(),
    };
    assert_eq!(all, [answered.clone(), answered], "no Admin");
    let targets = std::collections::HashMap::from([(
        server_source_id("http://s", "docs"),
        ("http://s".to_string(), "docs".to_string()),
    )]);
    assert_eq!(
        all[0].health_events(&targets),
        [Ev::SourceHealthChanged {
            source: server_source_id("http://s", "docs"),
            health: locate64_core::search_window::SourceHealth::Reachable
        }]
    );
}

#[test]
fn a_live_stream_says_answered_on_its_first_line_and_on_every_keepalive() {
    let server = FakeServer::default();
    server.streams.lock().unwrap().push_back(vec![
        "id: 1-1",
        "event: update_started",
        r#"data: {"database":"a"}"#,
        ": keepalive",
        "id: 1-2",
        ": keepalive",
    ]);
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(1),
        Duration::ZERO,
        &mut |n| all.push(n),
    );
    let answered = all
        .iter()
        .filter(|a| matches!(a, Announcement::Answered { .. }))
        .count();
    assert_eq!(answered, 3, "the first line, then each keepalive: {all:?}");
}

#[test]
fn a_resync_settles_the_rows_the_host_thought_were_updating() {
    let server = FakeServer::default();
    server.streams.lock().unwrap().push_back(vec![
        "event: update_started",
        r#"data: {"database":"a"}"#,
        "event: update_started",
        r#"data: {"database":"b"}"#,
        "event: update_finished",
        r#"data: {"database":"b"}"#,
        "event: resync",
        r#"data: {}"#,
    ]);
    let mut all = Vec::new();
    watch_server_events(
        &server,
        &link(),
        &server.cancel,
        &|| t(2),
        Duration::ZERO,
        &mut |n| all.push(n),
    );
    let resync = all
        .iter()
        .find(|a| matches!(a, Announcement::Resync { .. }))
        .unwrap();
    assert_eq!(
        resync.search_events(),
        [Ev::UpdateFinished {
            source: server_source_id("http://s", "a"),
            outcome: UpdateOutcome::Cancelled,
            now: t(2),
        }]
    );
    assert_eq!(
        resync.settings_events(),
        [
            SEv::ServerUpdateProgressRequested {
                server: "http://s".into(),
                now: t(2),
            },
            SEv::ServerConfigChanged {
                server: "http://s".into(),
                part: ServerConfigPart::Databases,
                database: None,
            },
            SEv::ServerConfigChanged {
                server: "http://s".into(),
                part: ServerConfigPart::Users,
                database: None,
            },
            SEv::ServerConfigChanged {
                server: "http://s".into(),
                part: ServerConfigPart::Access,
                database: None,
            },
            SEv::ServerConfigChanged {
                server: "http://s".into(),
                part: ServerConfigPart::WebLinks,
                database: None,
            },
            SEv::ServerConfigChanged {
                server: "http://s".into(),
                part: ServerConfigPart::Settings,
                database: None,
            },
        ],
        "after a resync every part of the Settings is read again"
    );
}

#[test]
fn a_database_added_later_is_updated_on_its_server_not_locally() {
    use locate64_gui::update_host::UpdateService;
    let f = fixture();
    let host = UpdateHost::new(
        Box::new(FakeRunner(f.spawns.clone())),
        f.runtime.path().to_path_buf(),
        f.data.path().to_path_buf(),
        Box::new(|| t(1_000)),
    );
    let server = Arc::new(FakeServer::default());
    let s = UpdateService::new(
        host,
        Box::new(FakeNotifier::default()),
        server.clone(),
        vec![link()],
        Default::default(),
        Box::new(|_| {}),
    );
    let photos = server_source_id("http://s", "photos");
    // the Server's list changed: its Database is a Server Source now
    s.set_server_sources(
        [(
            photos.clone(),
            ("http://s".to_string(), "photos".to_string()),
        )]
        .into(),
    );
    s.start_source(&photos);
    assert!(
        server.requests.lock().unwrap().iter().any(
            |(m, u)| *m == Method::Post && u == "http://s/api/v1/admin/databases/photos/update"
        )
    );
    assert!(
        f.spawns.lock().unwrap().started.is_empty(),
        "no local Update"
    );
}

#[test]
fn admin_start_and_stop_call_the_update_endpoint() {
    let server = FakeServer::default();
    server_update_call(&server, &link(), "docs", true).unwrap();
    server_update_call(&server, &link(), "docs", false).unwrap();
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(
        requests,
        [
            (
                Method::Post,
                "http://s/api/v1/admin/databases/docs/update".to_string()
            ),
            (
                Method::Delete,
                "http://s/api/v1/admin/databases/docs/update".to_string()
            ),
        ]
    );
}

#[test]
fn a_refused_start_is_an_error_and_not_running_on_stop_is_not() {
    let server = FakeServer::default();
    *server.status.lock().unwrap() = 403;
    assert!(server_update_call(&server, &link(), "docs", true).is_err());
    *server.status.lock().unwrap() = 409;
    assert!(server_update_call(&server, &link(), "docs", false).is_ok());
}

#[test]
fn server_news_ignores_unknown_events_and_bad_data() {
    assert!(server_news("http://s", "resync", "{}", t(1)).is_none());
    assert!(server_news("http://s", "update_failed", "not json", t(1)).is_none());
}

mod notifications_and_errors {
    use super::*;
    use locate64_core::settings_window::PathError;
    use locate64_gui::update_host::{
        PathErrors, macos_notify_args, notification_text, parse_path_errors, windows_notify_script,
    };

    #[test]
    fn notification_text_names_the_database_server_and_outcome() {
        assert_eq!(
            notification_text(None, "home", UpdateOutcome::Succeeded),
            "Update of home finished"
        );
        assert_eq!(
            notification_text(None, "home", UpdateOutcome::Failed),
            "Update of home failed"
        );
        assert_eq!(
            notification_text(Some("http://s"), "docs", UpdateOutcome::Cancelled),
            "Update of docs on http://s was cancelled"
        );
    }

    #[test]
    fn macos_text_is_an_argument_not_script_source() {
        let args = macos_notify_args("Update of \"x\" failed");
        assert_eq!(args.last().unwrap(), "Update of \"x\" failed");
        assert!(args[..args.len() - 1].iter().all(|a| !a.contains("x\"")));
    }

    #[test]
    fn windows_script_reads_the_text_from_the_environment() {
        let (script, env) = windows_notify_script("it's \"odd\"");
        assert_eq!(env, ("LOCATE64_NOTIFY_TEXT", "it's \"odd\"".to_string()));
        assert!(script.contains("$env:LOCATE64_NOTIFY_TEXT"));
        assert!(!script.contains("odd"));
    }

    #[test]
    fn the_clis_error_lines_become_per_path_errors() {
        let stderr =
            "error: x: boom\n  /srv/a b: Permission denied (os error 13)\n  /srv/c: gone\nnoise\n";
        let errors = parse_path_errors(stderr).listed;
        assert_eq!(
            errors
                .iter()
                .map(|e| (e.path.as_str(), e.message.as_str()))
                .collect::<Vec<_>>(),
            [
                ("/srv/a b", "Permission denied (os error 13)"),
                ("/srv/c", "gone")
            ]
        );
    }

    #[test]
    fn thousands_of_error_lines_are_all_counted_but_only_the_first_are_kept() {
        let stderr: String = (0..5_000).map(|i| format!("  /p/{i}: denied\n")).collect();
        let errors = parse_path_errors(&stderr);
        assert_eq!(errors.listed.len(), 200);
        assert_eq!(errors.listed[0].path, "/p/0");
        assert_eq!(errors.omitted, 4_800);
    }

    struct ErrChild {
        exit: Arc<Mutex<Option<i32>>>,
        errors: Vec<PathError>,
    }

    impl UpdateChild for ErrChild {
        fn try_wait(&mut self) -> io::Result<Option<ChildExit>> {
            Ok(self
                .exit
                .lock()
                .unwrap()
                .map(|c| ChildExit { code: Some(c) }))
        }
        fn path_errors(&mut self) -> PathErrors {
            PathErrors {
                listed: self.errors.clone(),
                omitted: 4_800,
            }
        }
    }

    struct ErrRunner(Arc<Mutex<Option<i32>>>);

    impl ProcessRunner for ErrRunner {
        fn spawn(&self, _: &str) -> io::Result<Box<dyn UpdateChild>> {
            Ok(Box::new(ErrChild {
                exit: self.0.clone(),
                errors: vec![PathError {
                    path: "/srv/a".into(),
                    message: "denied".into(),
                }],
            }))
        }
    }

    #[test]
    fn a_successful_updates_result_carries_the_per_path_errors_of_the_child() {
        let exit = Arc::new(Mutex::new(None));
        let runtime = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let mut host = UpdateHost::new(
            Box::new(ErrRunner(exit.clone())),
            runtime.path().to_path_buf(),
            data.path().to_path_buf(),
            Box::new(|| t(1_000)),
        );
        host.start("home");
        host.poll();
        *exit.lock().unwrap() = Some(0);
        let news = host.poll();
        let result = news
            .iter()
            .find_map(|n| match &n.kind {
                NewsKind::Finished { result, .. } => result.clone(),
                _ => None,
            })
            .expect("a result");
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.error_count(), 4_801);
        assert_eq!(result.errors[0].path, "/srv/a");
        assert_eq!(result.errors[0].message, "denied");
    }
}

mod sidebar_row_over_runs {
    use super::*;
    use locate64_core::search_window::{Platform, SearchWindow, Source};
    use locate64_gui::format::sidebar_lines;

    fn feed(w: &mut SearchWindow, news: &[UpdateNews]) {
        for n in news {
            if let Some(e) = search_event(n) {
                w.send(e);
            }
        }
    }

    fn row_detail(w: &mut SearchWindow) -> String {
        sidebar_lines(&w.view().sidebar)
            .into_iter()
            .find(|l| l.text == "home")
            .unwrap()
            .detail
    }

    #[test]
    fn start_finish_start_again_then_progress_moves_the_row_out_of_queued() {
        let mut f = fixture();
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged(String::new()));
        for run in 0..2 {
            // the row asks, the host is told (as `StartUpdate` does)
            w.send(Ev::UpdateRequested {
                source: SourceId::new("home"),
            });
            assert_eq!(row_detail(&mut w), "Queued", "run {run}");
            let news = f.host.start("home");
            feed(&mut w, &news);
            feed(&mut w, &f.host.poll());
            // the child holds its lock and publishes progress
            let external = external_update(f.runtime.path(), f.data.path(), "home");
            let news = f.host.poll();
            feed(&mut w, &news);
            assert!(
                row_detail(&mut w).contains('%') || row_detail(&mut w) == "Scanning",
                "run {run}: {}",
                row_detail(&mut w)
            );
            // it ends
            external.end();
            f.exit(run, 0);
            let news = f.host.poll();
            feed(&mut w, &news);
            assert_eq!(row_detail(&mut w), "", "run {run}");
        }
    }
}

mod watcher_wake {
    use super::*;
    use locate64_gui::update_host::UpdateService;

    fn service() -> (UpdateService, Fixture) {
        let f = fixture();
        // a second host over the same fake: the service owns its own
        let spawns = f.spawns.clone();
        let host = UpdateHost::new(
            Box::new(FakeRunner(spawns)),
            f.runtime.path().to_path_buf(),
            f.data.path().to_path_buf(),
            Box::new(|| t(1_000)),
        );
        let s = UpdateService::new(
            host,
            Box::new(FakeNotifier::default()),
            Arc::new(FakeServer::default()),
            Vec::new(),
            Default::default(),
            Box::new(|_| {}),
        );
        (s, f)
    }

    #[test]
    fn starting_an_update_ends_the_watchers_idle_sleep_once() {
        use locate64_gui::clock::{Clock, ManualClock};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (s, _f) = service();
        // Every wait on the clock is counted and jumps to its end at once.
        let clock = Arc::new(ManualClock::new());
        let waits = Arc::new(AtomicUsize::new(0));
        let counted = waits.clone();
        clock.on_wait(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        clock.advance_waits_while(|| true);
        let s = s.with_clock(clock.clone());
        let idle = s.tick();
        assert_eq!(idle, IDLE_POLL);
        s.start_local("home");
        assert!(!s.pause(idle), "not cancelled");
        assert_eq!(waits.load(Ordering::SeqCst), 0, "woken without waiting");
        // the wake was used up: the next pause waits out its time
        let t1 = clock.now();
        s.pause(Duration::from_millis(150));
        assert!(waits.load(Ordering::SeqCst) > 0);
        assert!(clock.now() - t1 >= Duration::from_millis(150));
    }

    /// A clock that stands still and lets a waiter really wait out its time,
    /// saying when one is waiting.
    #[derive(Debug)]
    struct FrozenClock {
        at: std::time::Instant,
        waiting: std::sync::atomic::AtomicBool,
    }

    impl locate64_gui::clock::Clock for FrozenClock {
        fn now(&self) -> std::time::Instant {
            self.at
        }
        fn real_wait(&self, wait: Duration) -> Duration {
            self.waiting
                .store(true, std::sync::atomic::Ordering::SeqCst);
            wait
        }
    }

    #[test]
    fn shutdown_ends_a_long_sleep_at_once() {
        use std::sync::atomic::Ordering;
        let (s, _f) = service();
        // The clock never moves and the sleep is a real 60 s wait: only the
        // shutdown can end it.
        let clock = Arc::new(FrozenClock {
            at: std::time::Instant::now(),
            waiting: Default::default(),
        });
        let s = Arc::new(s.with_clock(clock.clone()));
        let sleeper = {
            let s = s.clone();
            std::thread::spawn(move || s.pause(Duration::from_secs(60)))
        };
        crate::support::until("the watcher is sleeping", || {
            clock.waiting.load(Ordering::SeqCst)
        });
        let t0 = std::time::Instant::now();
        s.shutdown();
        assert!(sleeper.join().unwrap(), "cancelled");
        assert!(t0.elapsed() < Duration::from_secs(1));
    }
}

#[test]
fn only_a_succeeded_local_update_replaces_a_local_index() {
    let of = |server, outcome| Announcement::Update(end_of(server, "home", outcome));
    assert_eq!(
        of(None, UpdateOutcome::Succeeded).replaced_local_index(),
        Some("home")
    );
    assert_eq!(of(None, UpdateOutcome::Failed).replaced_local_index(), None);
    assert_eq!(
        of(None, UpdateOutcome::Cancelled).replaced_local_index(),
        None
    );
    assert_eq!(
        of(Some("https://s"), UpdateOutcome::Succeeded).replaced_local_index(),
        None
    );
}

#[test]
fn an_external_update_stopped_too_late_is_done_if_it_left_a_newer_index() {
    let mut f = fixture();
    let ext = external_update(f.runtime.path(), f.data.path(), "home");
    f.host.poll();
    f.host.stop("home");
    std::fs::write(locate64_core::index_path(f.data.path(), "home"), b"x").unwrap();
    ext.end();
    assert_eq!(
        finished(&f.host.poll()),
        [("home".into(), UpdateOutcome::Succeeded)]
    );
}

fn service_with(
    links: Vec<ServerLink>,
    server: Arc<FakeServer>,
) -> (locate64_gui::update_host::UpdateService, Fixture) {
    let f = fixture();
    let host = UpdateHost::new(
        Box::new(FakeRunner(f.spawns.clone())),
        f.runtime.path().to_path_buf(),
        f.data.path().to_path_buf(),
        Box::new(|| t(1_000)),
    );
    let service = locate64_gui::update_host::UpdateService::new(
        host,
        Box::new(FakeNotifier::default()),
        server,
        links,
        Default::default(),
        Box::new(|_| {}),
    );
    (service, f)
}

fn photos_of(url: &str) -> (locate64_core::search_window::SourceId, (String, String)) {
    (
        server_source_id(url, "photos"),
        (url.to_string(), "photos".to_string()),
    )
}

#[test]
fn a_server_signed_in_later_is_called_for_its_updates_and_one_removed_is_not() {
    let server = Arc::new(FakeServer::default());
    let (s, _fixture) = service_with(Vec::new(), server.clone());
    let s = Arc::new(s);
    let (photos, target) = photos_of("http://s");
    s.set_servers(vec![link()], [(photos.clone(), target)].into());
    s.start_source(&photos);
    let calls = |server: &FakeServer| server.requests.lock().unwrap().len();
    assert_eq!(calls(&server), 1);
    // signed out: its Source is gone, and no call goes to the Server
    s.set_servers(Vec::new(), Default::default());
    s.stop_source(&photos);
    assert_eq!(calls(&server), 1);
}

#[test]
fn a_server_signed_in_after_the_watchers_started_is_followed_and_a_removed_one_is_let_go() {
    let server = Arc::new(FakeServer::default());
    let (s, _fixture) = service_with(Vec::new(), server.clone());
    let s = Arc::new(s);
    s.spawn_watchers();
    let streams = |server: &FakeServer| {
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, u)| u == "http://s/api/v1/events")
            .count()
    };
    assert_eq!(streams(&server), 0);
    s.set_servers(vec![link()], Default::default());
    crate::support::until("the new Server's stream is opened", || streams(&server) > 0);
    let signal = server.signals.lock().unwrap()[0].clone();
    assert!(!signal.is_cancelled());
    s.set_servers(Vec::new(), Default::default());
    assert!(signal.is_cancelled(), "its stream is closed");
    s.shutdown();
}

#[test]
fn a_server_added_after_shutdown_gets_no_watcher() {
    let server = Arc::new(FakeServer::default());
    let (s, _fixture) = service_with(Vec::new(), server.clone());
    let s = Arc::new(s);
    s.spawn_watchers();
    s.shutdown();
    s.set_servers(vec![link()], Default::default());
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(server.signals.lock().unwrap().is_empty());
}

#[test]
fn an_index_replaced_by_another_process_reaches_the_window_on_the_next_look() {
    use locate64_gui::update_host::{Announcement, UpdateService};
    let f = fixture();
    let host = UpdateHost::new(
        Box::new(FakeRunner(f.spawns.clone())),
        f.runtime.path().to_path_buf(),
        f.data.path().to_path_buf(),
        Box::new(|| t(1_000)),
    );
    let got: Arc<Mutex<Vec<Vec<Announcement>>>> = Arc::default();
    let sink = got.clone();
    let changed: Arc<Mutex<Vec<String>>> = Arc::default();
    let asked = changed.clone();
    let s = UpdateService::new(
        host,
        Box::new(FakeNotifier::default()),
        Arc::new(FakeServer::default()),
        Vec::new(),
        Default::default(),
        Box::new(move |news| sink.lock().unwrap().push(news)),
    )
    .with_local_index_watch(Arc::new(move || {
        std::mem::take(&mut *asked.lock().unwrap())
    }));
    s.tick();
    assert!(got.lock().unwrap().is_empty(), "nothing changed, no news");
    changed.lock().unwrap().push("home".into());
    s.tick();
    let got = got.lock().unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0][0].search_events(),
        [Ev::IndexUpdated {
            source: SourceId::new("home")
        }]
    );
}

#[test]
fn an_update_that_ends_in_the_same_look_as_its_index_replacement_announces_the_replacement_first() {
    use locate64_gui::update_host::{Announcement, UpdateService};
    let mut f = fixture();
    assert!(f.host.start("home").is_empty());
    f.host.poll();
    let host = f.host;
    let got: Arc<Mutex<Vec<Vec<Announcement>>>> = Arc::default();
    let sink = got.clone();
    let s = UpdateService::new(
        host,
        Box::new(FakeNotifier::default()),
        Arc::new(FakeServer::default()),
        Vec::new(),
        Default::default(),
        Box::new(move |news| sink.lock().unwrap().push(news)),
    )
    .with_local_index_watch(Arc::new(|| vec!["home".to_string()]));
    *f.spawns.lock().unwrap().exits[0].lock().unwrap() = Some(0);
    s.tick();
    let got = got.lock().unwrap();
    assert_eq!(got.len(), 1);
    let searches: usize = got[0]
        .iter()
        .flat_map(|n| n.search_events())
        .filter(|e| matches!(e, Ev::IndexUpdated { .. }))
        .count();
    assert_eq!(searches, 1, "the replacement is searched on once");
    let at = |f: &dyn Fn(&Announcement) -> bool| got[0].iter().position(f).unwrap();
    assert!(
        at(&|n| matches!(n, Announcement::LocalIndexChanged { .. }))
            < at(&|n| n.replaced_local_index().is_some()),
        "the replacement comes before the end, so the end can skip its own search"
    );
    assert_eq!(
        got[0]
            .iter()
            .filter(|n| n.replaced_local_index().is_some())
            .count(),
        1
    );
}
