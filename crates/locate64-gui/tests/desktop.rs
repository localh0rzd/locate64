use locate64_core::search_window::{ActionTarget, SearchWindowCommand as Cmd, SourceId};
use locate64_gui::desktop::{
    ActionHost, DesktopPlatform, HostEvent, OPEN_CONFIRM_THRESHOLD, PlatformError,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Open(Vec<PathBuf>),
    Reveal(Vec<PathBuf>),
    CopyPaths(String),
}

#[derive(Clone, Default)]
struct Fake {
    calls: Rc<RefCell<Vec<Call>>>,
    fail_with: Rc<RefCell<Option<PlatformError>>>,
}

impl Fake {
    fn record(&self, call: Call) -> Result<(), PlatformError> {
        self.calls.borrow_mut().push(call);
        match *self.fail_with.borrow() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl DesktopPlatform for Fake {
    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::Open(paths.to_vec()))
    }
    fn reveal(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::Reveal(paths.to_vec()))
    }
    fn copy_paths(&self, text: &str) -> Result<(), PlatformError> {
        self.record(Call::CopyPaths(text.to_string()))
    }
}

fn target(published: &str, path: &str) -> ActionTarget {
    ActionTarget {
        source: SourceId::new("nas"),
        published_path: published.into(),
        server: Some("http://nas:8080".into()),
        path: path.into(),
    }
}

fn host() -> (ActionHost<Fake>, Fake) {
    let fake = Fake::default();
    (ActionHost::new(fake.clone()), fake)
}

#[test]
fn open_calls_the_platform_once_with_the_remapped_paths() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::Open {
        targets: vec![
            target("/srv/a.txt", "/mnt/a.txt"),
            target("/srv/b.txt", "/mnt/b.txt"),
        ],
    });
    assert!(events.is_empty());
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::Open(vec!["/mnt/a.txt".into(), "/mnt/b.txt".into()])]
    );
}

#[test]
fn open_folder_reveals_the_remapped_paths_in_one_call() {
    let (mut host, fake) = host();
    host.execute(Cmd::OpenFolder {
        targets: vec![target("/srv/a.txt", "/mnt/a.txt")],
    });
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::Reveal(vec!["/mnt/a.txt".into()])]
    );
}

#[test]
fn copy_hands_the_model_text_to_the_clipboard_unchanged() {
    let (mut host, fake) = host();
    host.execute(Cmd::CopyToClipboard {
        text: "/mnt/a.txt\n/srv/b.txt".into(),
    });
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::CopyPaths("/mnt/a.txt\n/srv/b.txt".into())]
    );
}

fn many(n: usize) -> Vec<ActionTarget> {
    (0..n)
        .map(|i| target(&format!("/s/{i}"), &format!("/m/{i}")))
        .collect()
}

#[test]
fn opening_exactly_the_threshold_needs_no_confirmation() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::Open {
        targets: many(OPEN_CONFIRM_THRESHOLD),
    });
    assert!(events.is_empty());
    assert_eq!(fake.calls.borrow().len(), 1);
}

/// The id of the question a `ConfirmOpen` asks.
fn question(events: &[HostEvent]) -> u64 {
    match events {
        [HostEvent::ConfirmOpen { id, .. }] => *id,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn opening_more_than_the_threshold_asks_first_and_opens_on_confirm() {
    let (mut host, fake) = host();
    let n = OPEN_CONFIRM_THRESHOLD + 1;
    let events = host.execute(Cmd::Open { targets: many(n) });
    let id = question(&events);
    assert_eq!(events, vec![HostEvent::ConfirmOpen { id, count: n }]);
    assert!(fake.calls.borrow().is_empty());

    assert!(host.confirm_open(id).is_empty());
    let calls = fake.calls.borrow();
    assert_eq!(calls.len(), 1);
    match &calls[0] {
        Call::Open(paths) => assert_eq!(paths.len(), n),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_declined_confirmation_opens_nothing() {
    let (mut host, fake) = host();
    let id = question(&host.execute(Cmd::Open {
        targets: many(OPEN_CONFIRM_THRESHOLD + 1),
    }));
    host.cancel_open(id);
    assert!(host.confirm_open(id).is_empty());
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn an_answer_to_an_older_question_does_not_touch_the_newer_batch() {
    let (mut host, fake) = host();
    let first = question(&host.execute(Cmd::Open {
        targets: many(OPEN_CONFIRM_THRESHOLD + 1),
    }));
    let second = question(&host.execute(Cmd::Open {
        targets: many(OPEN_CONFIRM_THRESHOLD + 2),
    }));
    assert_ne!(first, second);
    // A late "yes" or "no" to the first question is ignored.
    assert!(host.confirm_open(first).is_empty());
    host.cancel_open(first);
    assert!(fake.calls.borrow().is_empty());
    assert!(host.confirm_open(second).is_empty());
    match &fake.calls.borrow()[0] {
        Call::Open(paths) => assert_eq!(paths.len(), OPEN_CONFIRM_THRESHOLD + 2),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_small_open_while_a_question_is_up_dismisses_it() {
    let (mut host, fake) = host();
    let id = question(&host.execute(Cmd::Open {
        targets: many(OPEN_CONFIRM_THRESHOLD + 1),
    }));
    let events = host.execute(Cmd::Open { targets: many(1) });
    assert_eq!(events, vec![HostEvent::ConfirmDismissed]);
    assert_eq!(fake.calls.borrow().len(), 1);
    // The dismissed question can no longer open anything.
    assert!(host.confirm_open(id).is_empty());
    assert_eq!(fake.calls.borrow().len(), 1);
}

#[test]
fn a_failing_call_yields_an_error_event_with_a_fluent_id() {
    let cases = [
        (PlatformError::NotFound, "action-error-not-found"),
        (
            PlatformError::PermissionDenied,
            "action-error-permission-denied",
        ),
        (PlatformError::NoHandler, "action-error-no-handler"),
        (PlatformError::Failed, "action-error-failed"),
    ];
    for (error, id) in cases {
        let (mut host, fake) = host();
        *fake.fail_with.borrow_mut() = Some(error);
        let events = host.execute(Cmd::OpenFolder {
            targets: vec![target("/srv/a", "/mnt/a")],
        });
        match events.as_slice() {
            [HostEvent::Error(m)] => assert_eq!(m.id, id),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_failing_copy_reports_a_copy_error() {
    let (mut host, fake) = host();
    *fake.fail_with.borrow_mut() = Some(PlatformError::Failed);
    let events = host.execute(Cmd::CopyToClipboard { text: "x".into() });
    match events.as_slice() {
        [HostEvent::Error(m)] => assert_eq!(m.id, "action-error-copy-failed"),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn commands_it_does_not_own_make_no_platform_call() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::CheckPathsExist {
        paths: vec!["/a".into()],
    });
    assert!(events.is_empty());
    assert!(fake.calls.borrow().is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_clipboard_round_trip_where_a_display_is_available() {
    use locate64_gui::desktop::LinuxPlatform;
    // CI sets LOCATE64_REQUIRE_CLIPBOARD=1 so a missing clipboard fails the test.
    let required = std::env::var_os("LOCATE64_REQUIRE_CLIPBOARD").is_some_and(|v| v == "1");
    let skip = |why: String| {
        assert!(!required, "clipboard required but unavailable: {why}");
        eprintln!("skipped: {why}");
    };
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return skip("no display for the clipboard".into());
    }
    let text = "/tmp/locate64-smoke-1\n/tmp/locate64-smoke-2";
    if let Err(e) = LinuxPlatform::new().copy_paths(text) {
        return skip(format!("clipboard unavailable for writing ({e:?})"));
    }
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(e) => {
            return skip(format!("no clipboard to read back ({e})"));
        }
    };
    // The clipboard may take a moment to propagate (Xwayland, managers).
    let mut got = clipboard.get_text();
    for _ in 0..20 {
        if got.as_ref().ok().map(String::as_str) == Some(text) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        got = clipboard.get_text();
    }
    assert_eq!(got.unwrap(), text);
}

#[test]
fn copy_path_of_a_remapped_and_an_unmapped_hit_gives_one_path_per_line() {
    use locate64_core::search_window::{
        Action, ClickModifier, HitKey, Platform, RemapRule, SearchWindow, SearchWindowEvent as Ev,
        Source,
    };
    use locate64_core::{Config, update};
    use locate64_gui::LocalSearcher;

    let tree = tempfile::tempdir().unwrap();
    std::fs::write(tree.path().join("report.txt"), "x").unwrap();
    let data = tempfile::tempdir().unwrap();
    let config = Config::parse(&format!(
        "[databases.home]\n[[databases.home.roots]]\nscan_path = '{}'\n",
        tree.path().display()
    ))
    .unwrap();
    update(config.database("home").unwrap(), data.path()).unwrap();
    let searcher = LocalSearcher::open(data.path(), &config);
    let query = locate64_core::Query::parse("report").unwrap();
    let hits = match searcher
        .run(1, &SourceId::new("home"), &query, Default::default())
        .pop()
    {
        Some(Ev::LocalHitsReceived { hits, .. }) => hits,
        other => panic!("unexpected {other:?}"),
    };
    let published = hits[0].published_path().to_string();
    let folder = published.rsplit_once('/').unwrap().0.to_string();

    let mut w = SearchWindow::new(
        vec![
            Source::server("m@a", "a.test", "media"),
            Source::server("n@b", "b.test", "other"),
        ],
        Platform::default(),
    );
    w.send(Ev::RemapRulesChanged {
        server: "a.test".into(),
        rules: vec![RemapRule::new(folder, "/mnt/nas")],
    });
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    for source in ["m@a", "n@b"] {
        w.send(Ev::ServerPageReceived {
            generation: 1,
            source: SourceId::new(source),
            offset: 0,
            hits: hits.clone(),
            total: 1,
            capped: false,
        });
    }
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new("m@a"), published.clone()),
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new("n@b"), published.clone()),
        modifier: ClickModifier::Toggle,
    });
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyPath));
    let command = w
        .drain_commands()
        .into_iter()
        .find(|c| matches!(c, Cmd::CopyToClipboard { .. }))
        .expect("copy command");

    let (mut host, fake) = host();
    host.execute(command);
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::CopyPaths(format!("/mnt/nas/report.txt\n{published}"))]
    );
}
