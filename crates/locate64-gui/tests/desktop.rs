use locate64_core::search_window::{ActionTarget, SearchWindowCommand as Cmd, SourceId};
use locate64_core::settings_window::{
    ColorScheme, Platform as SettingsPlatform, SettingsWindow, SettingsWindowCommand,
};
use locate64_gui::desktop::{
    ActionHost, ClientPoint, DesktopPlatform, Handler, HostEvent, OPEN_CONFIRM_THRESHOLD,
    PlatformError, ShellMenuRequest, forward_os_theme, open_folder, show_shell_menu,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

type ThemeCallback = Box<dyn Fn(ColorScheme) + Send>;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Open(Vec<PathBuf>),
    Reveal(Vec<PathBuf>),
    CopyPaths(String),
    OpenUrl(String),
    OpenWith(String, Vec<PathBuf>),
    Dialog(PathBuf),
    CopyFiles(Vec<PathBuf>),
    Drag(Vec<PathBuf>),
    ShellMenu(Vec<PathBuf>, isize, ClientPoint, bool),
}

#[derive(Clone, Default)]
struct Fake {
    calls: Rc<RefCell<Vec<Call>>>,
    fail_with: Rc<RefCell<Option<PlatformError>>>,
    locale: Rc<RefCell<Option<String>>>,
    watcher: Rc<RefCell<Option<ThemeCallback>>>,
    handlers: Rc<RefCell<HashMap<PathBuf, Vec<Handler>>>>,
    can_drag: Rc<RefCell<bool>>,
    shell_menu: Rc<RefCell<bool>>,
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
    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        self.record(Call::OpenUrl(url.to_string()))
    }
    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::Open(paths.to_vec()))
    }
    fn reveal(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::Reveal(paths.to_vec()))
    }
    fn copy_paths(&self, text: &str) -> Result<(), PlatformError> {
        self.record(Call::CopyPaths(text.to_string()))
    }
    fn copy_files(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::CopyFiles(paths.to_vec()))
    }
    fn can_drag_out(&self) -> bool {
        *self.can_drag.borrow()
    }
    fn start_drag(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::Drag(paths.to_vec()))
    }
    fn has_shell_context_menu(&self) -> bool {
        *self.shell_menu.borrow()
    }
    fn shell_context_menu(&self, request: &ShellMenuRequest<'_>) -> Result<(), PlatformError> {
        self.record(Call::ShellMenu(
            request.paths.to_vec(),
            request.window,
            request.at,
            request.extended,
        ))
    }
    fn handlers_of(&self, path: &Path) -> Result<Vec<Handler>, PlatformError> {
        Ok(self
            .handlers
            .borrow()
            .get(path)
            .cloned()
            .unwrap_or_default())
    }
    fn open_with(&self, handler: &Handler, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.record(Call::OpenWith(handler.id.clone(), paths.to_vec()))
    }
    fn has_system_open_with_dialog(&self) -> bool {
        true
    }
    fn system_open_with_dialog(&self, path: &Path) -> Result<(), PlatformError> {
        self.record(Call::Dialog(path.to_path_buf()))
    }
    fn watch_theme(&self, on_change: Box<dyn Fn(ColorScheme) + Send>) {
        *self.watcher.borrow_mut() = Some(on_change);
    }
    fn locale(&self) -> Option<String> {
        self.locale.borrow().clone()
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

#[test]
fn open_url_hands_the_web_link_to_the_browser() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::OpenUrl {
        url: "https://files.example/a b.txt".into(),
    });
    assert!(events.is_empty());
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::OpenUrl("https://files.example/a b.txt".into())]
    );
}

#[test]
fn open_url_refuses_an_address_that_is_not_http_or_https() {
    let (mut host, fake) = host();
    for url in [
        "file:///c:/windows/system32/calc.exe",
        "calc.exe",
        "javascript:1",
    ] {
        let events = host.execute(Cmd::OpenUrl { url: url.into() });
        match events.as_slice() {
            [HostEvent::Error(m)] => assert_eq!(m.id, "action-error-failed"),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn a_failing_browser_launch_reports_an_error() {
    let (mut host, fake) = host();
    *fake.fail_with.borrow_mut() = Some(PlatformError::Failed);
    let events = host.execute(Cmd::OpenUrl {
        url: "http://x.example/".into(),
    });
    assert!(matches!(events.as_slice(), [HostEvent::Error(_)]));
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
        batch: 0,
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
    // The platform owns the clipboard selection: it stays alive until the
    // text is read back, since an owner that is gone takes its text with it.
    let platform = LinuxPlatform::new();
    if let Err(e) = platform.copy_paths(text) {
        return skip(format!("clipboard unavailable for writing ({e:?})"));
    }
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(e) => {
            return skip(format!("no clipboard to read back ({e})"));
        }
    };
    // The clipboard may take a moment to propagate (Xwayland, managers), and
    // there is no event for it: a deadline-bounded poll.
    crate::support::until("the clipboard shows the copied text", || {
        clipboard.get_text().ok().as_deref() == Some(text)
    });
    drop(platform);
}

/// Serialises the tests that write the real clipboard and compare its content.
#[cfg(windows)]
static CLIPBOARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The clipboard's `CF_UNICODETEXT` read with the raw API: `Ok(None)` when
/// there is no text on it, `Err` when the clipboard cannot be opened at all.
#[cfg(windows)]
fn read_clipboard_text() -> Result<Option<String>, String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    // SAFETY: the handle comes from the clipboard while it is open, and the
    // text is copied out before it is unlocked and the clipboard closed.
    unsafe {
        // Another program may hold the clipboard for a moment; mirrors `set_clipboard_text`.
        let mut opened = false;
        for _ in 0..50 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            return Err("the clipboard cannot be opened".into());
        }
        let handle = GetClipboardData(CF_UNICODETEXT as u32);
        let text = if handle.is_null() {
            None
        } else {
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                None
            } else {
                let mut len = 0;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                GlobalUnlock(handle);
                Some(text)
            }
        };
        CloseClipboard();
        Ok(text)
    }
}

/// Smoke test: a real clipboard round trip. It runs on the user's desktop
/// when run by hand, so it puts back the text that was on the clipboard
/// (other formats, such as images or files, are not restored). Where the
/// clipboard cannot be opened at all (no interactive session) it skips.
#[cfg(windows)]
#[test]
fn windows_clipboard_round_trip_of_two_paths() {
    let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    use locate64_gui::desktop::WindowsPlatform;
    let saved = match read_clipboard_text() {
        Ok(saved) => saved,
        Err(why) => return eprintln!("skipped: {why}"),
    };
    let platform = WindowsPlatform;
    let copied = platform.copy_paths("C:\\locate64-smoke\\one.txt\nC:\\locate64-smoke\\two.txt");
    // One line per path, Windows line breaks.
    let read = read_clipboard_text();
    if let Some(text) = saved {
        platform.copy_paths(&text).unwrap();
    }
    copied.unwrap();
    assert_eq!(
        read.unwrap().as_deref(),
        Some("C:\\locate64-smoke\\one.txt\r\nC:\\locate64-smoke\\two.txt")
    );
}

/// By hand: opens the default browser.
#[cfg(windows)]
#[test]
#[ignore = "opens the browser: run by hand with --ignored"]
fn windows_open_url_launches_the_browser() {
    use locate64_gui::desktop::WindowsPlatform;
    assert_eq!(WindowsPlatform.open_url("https://example.com/"), Ok(()));
}

/// By hand: opens a Notepad (or other editor) window and Explorer windows.
#[cfg(windows)]
#[test]
#[ignore = "opens real windows: run by hand with --ignored"]
fn windows_open_and_reveal_launch_without_error() {
    use locate64_gui::desktop::WindowsPlatform;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("locate64-note.txt");
    let other = dir.path().join("locate64-other.txt");
    std::fs::write(&file, "hello").unwrap();
    std::fs::write(&other, "hello").unwrap();
    let platform = WindowsPlatform;
    assert_eq!(platform.open(std::slice::from_ref(&file)), Ok(()));
    assert_eq!(platform.open(&[dir.path().to_path_buf()]), Ok(()));
    assert_eq!(platform.reveal(&[file, other]), Ok(()));
    assert_eq!(
        platform.open(&[dir.path().join("gone.txt")]),
        Err(PlatformError::NotFound)
    );
    std::thread::sleep(std::time::Duration::from_secs(5));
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

fn settings_model(fake: &Fake) -> SettingsWindow {
    SettingsWindow::new(
        "",
        SettingsPlatform {
            os_language: fake.locale(),
            ..SettingsPlatform::default()
        },
    )
    .unwrap()
}

#[test]
fn the_os_theme_and_its_live_changes_reach_the_settings_model() {
    let fake = Fake::default();
    let (tx, rx) = std::sync::mpsc::channel();
    forward_os_theme(&fake, move |event| tx.send(event).unwrap());
    let mut model = settings_model(&fake);
    // nothing is read on the caller's thread
    assert_eq!(rx.try_iter().count(), 0);
    let report = |scheme| (fake.watcher.borrow().as_ref().expect("watching"))(scheme);

    // the platform's first read, from its own thread
    report(ColorScheme::Dark);
    for event in rx.try_iter() {
        model.send(event);
    }
    assert_eq!(model.view().appearance.color_scheme, ColorScheme::Dark);
    model.drain_commands();

    // the OS flips to light while the window is open
    report(ColorScheme::Light);
    for event in rx.try_iter() {
        model.send(event);
    }
    assert!(
        model
            .drain_commands()
            .contains(&SettingsWindowCommand::ColorSchemeChanged {
                scheme: ColorScheme::Light
            })
    );
}

#[test]
fn a_german_os_locale_selects_german_and_others_fall_back_to_english() {
    use locate64_core::search_window::Language;
    let fake = Fake::default();
    *fake.locale.borrow_mut() = Some("de_DE.UTF-8".into());
    assert_eq!(
        settings_model(&fake).view().appearance.language,
        Language::De
    );
    *fake.locale.borrow_mut() = Some("fr_FR.UTF-8".into());
    assert_eq!(
        settings_model(&fake).view().appearance.language,
        Language::En
    );
    *fake.locale.borrow_mut() = None;
    assert_eq!(
        settings_model(&fake).view().appearance.language,
        Language::En
    );
}

fn handler(id: &str, is_default: bool) -> Handler {
    Handler {
        id: id.into(),
        name: id.to_uppercase(),
        icon: None,
        is_default,
    }
}

#[test]
fn a_mixed_selection_offers_only_common_handlers_with_the_default_marked() {
    let (mut host, fake) = host();
    {
        let mut h = fake.handlers.borrow_mut();
        h.insert(
            "/mnt/a.txt".into(),
            vec![
                handler("edit", true),
                handler("view", false),
                handler("txt-only", false),
            ],
        );
        h.insert(
            "/mnt/b.png".into(),
            vec![
                handler("img", true),
                handler("view", false),
                handler("edit", false),
            ],
        );
    }
    let events = host.execute(Cmd::OpenWith {
        targets: vec![
            target("/srv/a.txt", "/mnt/a.txt"),
            target("/srv/b.png", "/mnt/b.png"),
        ],
    });
    let [HostEvent::ChooseHandler { handlers, .. }] = &events[..] else {
        panic!("{events:?}")
    };
    let ids: Vec<_> = handlers.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["edit", "view"]);
    // "edit" is the default for a.txt only, so it is not marked for the pair.
    assert!(handlers.iter().all(|h| !h.is_default));
}

#[test]
fn the_default_is_marked_when_it_is_the_default_of_every_file() {
    let (mut host, fake) = host();
    for p in ["/mnt/a.txt", "/mnt/b.txt"] {
        fake.handlers.borrow_mut().insert(
            p.into(),
            vec![handler("view", false), handler("edit", true)],
        );
    }
    let events = host.execute(Cmd::OpenWith {
        targets: vec![
            target("/srv/a.txt", "/mnt/a.txt"),
            target("/srv/b.txt", "/mnt/b.txt"),
        ],
    });
    let [
        HostEvent::ChooseHandler {
            handlers,
            can_choose_other,
            ..
        },
    ] = &events[..]
    else {
        panic!("{events:?}")
    };
    assert_eq!(handlers.iter().filter(|h| h.is_default).count(), 1);
    assert!(handlers.iter().any(|h| h.id == "edit" && h.is_default));
    // Two files: the OS picker takes one path.
    assert!(!*can_choose_other);
}

#[test]
fn choosing_a_handler_launches_it_with_every_remapped_path() {
    let (mut host, fake) = host();
    for p in ["/mnt/a.txt", "/mnt/b.txt"] {
        fake.handlers
            .borrow_mut()
            .insert(p.into(), vec![handler("view", false)]);
    }
    let events = host.execute(Cmd::OpenWith {
        targets: vec![
            target("/srv/a.txt", "/mnt/a.txt"),
            target("/srv/b.txt", "/mnt/b.txt"),
        ],
    });
    let [HostEvent::ChooseHandler { id, .. }] = &events[..] else {
        panic!()
    };
    assert!(host.open_with(*id, "view").is_empty());
    assert_eq!(
        *fake.calls.borrow(),
        [Call::OpenWith(
            "view".into(),
            vec!["/mnt/a.txt".into(), "/mnt/b.txt".into()]
        )]
    );
    // The question is answered once.
    assert!(host.open_with(*id, "view").is_empty());
    assert_eq!(fake.calls.borrow().len(), 1);
}

#[test]
fn choose_another_app_hands_the_files_to_the_os_picker() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::OpenWith {
        targets: vec![target("/srv/a.txt", "/mnt/a.txt")],
    });
    let [HostEvent::ChooseHandler { id, .. }] = &events[..] else {
        panic!()
    };
    assert!(host.choose_other(*id).is_empty());
    assert_eq!(*fake.calls.borrow(), [Call::Dialog("/mnt/a.txt".into())]);
}

#[test]
fn a_failed_launch_reports_the_error() {
    let (mut host, fake) = host();
    fake.handlers
        .borrow_mut()
        .insert("/mnt/a.txt".into(), vec![handler("view", false)]);
    let events = host.execute(Cmd::OpenWith {
        targets: vec![target("/srv/a.txt", "/mnt/a.txt")],
    });
    let [HostEvent::ChooseHandler { id, .. }] = &events[..] else {
        panic!()
    };
    *fake.fail_with.borrow_mut() = Some(PlatformError::NoHandler);
    assert_eq!(
        host.open_with(*id, "view"),
        vec![HostEvent::Error(PlatformError::NoHandler.message())]
    );
}

#[test]
fn the_real_platform_lists_handlers_for_a_file_without_error() {
    use locate64_gui::desktop::{NativePlatform, handlers_for};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");
    std::fs::write(&file, "hello").unwrap();
    // Possibly empty on a bare machine; it must be a list, and it launches nothing.
    let handlers = handlers_for(
        &NativePlatform::default(),
        &[file, dir.path().to_path_buf()],
    );
    assert!(handlers.is_ok(), "{handlers:?}");
    let missing = handlers_for(&NativePlatform::default(), &[dir.path().join("gone.txt")]);
    assert!(missing.is_err() || missing.unwrap().is_empty());
}

#[test]
fn opening_many_files_with_a_handler_asks_first_and_computes_the_list_once() {
    let (mut host, fake) = host();
    let n = OPEN_CONFIRM_THRESHOLD + 1;
    let targets: Vec<_> = (0..n)
        .map(|i| target(&format!("/srv/{i}"), &format!("/mnt/{i}")))
        .collect();
    for i in 0..n {
        fake.handlers
            .borrow_mut()
            .insert(format!("/mnt/{i}").into(), vec![handler("view", false)]);
    }
    let events = host.execute(Cmd::OpenWith { targets });
    let [HostEvent::ChooseHandler { id, .. }] = &events[..] else {
        panic!()
    };
    // The offered list is kept: removing the registrations changes nothing.
    fake.handlers.borrow_mut().clear();
    let events = host.open_with(*id, "view");
    let [
        HostEvent::ConfirmOpen {
            id: question,
            count,
        },
    ] = &events[..]
    else {
        panic!("{events:?}")
    };
    assert_eq!(*count, n);
    assert!(fake.calls.borrow().is_empty());
    assert!(host.confirm_open(*question).is_empty());
    assert!(
        matches!(&fake.calls.borrow()[..], [Call::OpenWith(h, p)] if h == "view" && p.len() == n)
    );
}

#[test]
fn declining_the_many_files_question_launches_nothing() {
    let (mut host, fake) = host();
    let n = OPEN_CONFIRM_THRESHOLD + 1;
    let targets: Vec<_> = (0..n)
        .map(|i| target(&format!("/srv/{i}"), &format!("/mnt/{i}")))
        .collect();
    for i in 0..n {
        fake.handlers
            .borrow_mut()
            .insert(format!("/mnt/{i}").into(), vec![handler("view", false)]);
    }
    let events = host.execute(Cmd::OpenWith { targets });
    let [HostEvent::ChooseHandler { id, .. }] = &events[..] else {
        panic!()
    };
    let events = host.open_with(*id, "view");
    let [HostEvent::ConfirmOpen { id, .. }] = &events[..] else {
        panic!()
    };
    host.cancel_open(*id);
    assert!(host.confirm_open(*id).is_empty());
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn the_real_platform_reports_whether_the_os_picker_exists_without_error() {
    use locate64_gui::desktop::NativePlatform;
    // True only where the desktop portal answers; either way it is a bool.
    let _: bool = NativePlatform::default().has_system_open_with_dialog();
}

#[test]
fn choose_another_app_is_offered_only_for_a_single_file() {
    let (mut host, _fake) = host();
    let ask =
        |host: &mut ActionHost<Fake>, targets| match &host.execute(Cmd::OpenWith { targets })[..] {
            [
                HostEvent::ChooseHandler {
                    can_choose_other, ..
                },
            ] => *can_choose_other,
            other => panic!("{other:?}"),
        };
    assert!(ask(&mut host, vec![target("/srv/a", "/mnt/a")]));
    assert!(!ask(
        &mut host,
        vec![target("/srv/a", "/mnt/a"), target("/srv/b", "/mnt/b")]
    ));
}

#[test]
fn copy_as_file_hands_the_remapped_paths_to_the_platform_in_one_call() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::CopyAsFile {
        targets: vec![
            target("/srv/a.txt", "/mnt/a.txt"),
            target("/srv/b.txt", "/mnt/b.txt"),
        ],
    });
    assert!(events.is_empty());
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::CopyFiles(vec![
            "/mnt/a.txt".into(),
            "/mnt/b.txt".into()
        ])]
    );
}

#[test]
fn a_failed_copy_as_file_reports_a_copy_error() {
    let (mut host, fake) = host();
    *fake.fail_with.borrow_mut() = Some(PlatformError::Failed);
    let events = host.execute(Cmd::CopyAsFile {
        targets: vec![target("/srv/a.txt", "/mnt/a.txt")],
    });
    assert_eq!(
        events,
        [HostEvent::Error(
            locate64_core::search_window::Message::plain("action-error-copy-failed")
        )]
    );
}

#[test]
fn drag_out_starts_the_platform_drag_with_the_remapped_paths() {
    let (mut host, fake) = host();
    *fake.can_drag.borrow_mut() = true;
    let events = host.execute(Cmd::DragOut {
        targets: vec![target("/srv/a.txt", "/mnt/a.txt")],
    });
    assert!(events.is_empty());
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::Drag(vec!["/mnt/a.txt".into()])]
    );
}

#[test]
fn drag_out_on_a_platform_that_cannot_drag_does_nothing_and_says_nothing() {
    let (mut host, fake) = host();
    let events = host.execute(Cmd::DragOut {
        targets: vec![target("/srv/a.txt", "/mnt/a.txt")],
    });
    assert!(events.is_empty());
    assert!(fake.calls.borrow().is_empty());
}

fn menu_request(paths: &[PathBuf], extended: bool) -> ShellMenuRequest<'_> {
    ShellMenuRequest {
        paths,
        window: 42,
        at: ClientPoint { x: 10, y: 20 },
        extended,
    }
}

#[test]
fn the_shell_menu_opens_on_the_platform_with_the_paths_and_where_it_was_asked() {
    let fake = Fake::default();
    *fake.shell_menu.borrow_mut() = true;
    let paths = vec![PathBuf::from("/mnt/a.txt"), PathBuf::from("/mnt/b.txt")];
    assert!(show_shell_menu(&fake, &menu_request(&paths, true)).is_empty());
    assert_eq!(
        *fake.calls.borrow(),
        vec![Call::ShellMenu(
            paths,
            42,
            ClientPoint { x: 10, y: 20 },
            true
        )]
    );
}

#[test]
fn a_platform_without_a_shell_menu_does_nothing_and_says_nothing() {
    let fake = Fake::default();
    let paths = vec![PathBuf::from("/mnt/a.txt")];
    assert!(show_shell_menu(&fake, &menu_request(&paths, false)).is_empty());
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn a_failing_shell_menu_comes_back_as_an_error_event() {
    let fake = Fake::default();
    *fake.shell_menu.borrow_mut() = true;
    *fake.fail_with.borrow_mut() = Some(PlatformError::NotFound);
    let paths = vec![PathBuf::from("/mnt/a.txt")];
    assert_eq!(
        show_shell_menu(&fake, &menu_request(&paths, false)),
        vec![HostEvent::Error(PlatformError::NotFound.message())]
    );
}

/// A window with the one Hit "report.txt" from a real local Database (`home`)
/// and the same Hit from a Server no Remap rule maps (`n@b`).
struct ReportWindow {
    w: locate64_core::search_window::SearchWindow,
    published: String,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn report_window() -> ReportWindow {
    use locate64_core::search_window::{Platform, SearchWindow, SearchWindowEvent as Ev, Source};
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
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("n@b", "b.test", "other"),
        ],
        Platform {
            can_copy_files: true,
            can_drag_out: true,
            ..Platform::default()
        },
    );
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: hits.clone(),
        capped: false,
    });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("n@b"),
        offset: 0,
        hits,
        total: 1,
        capped: false,
    });
    w.drain_commands();
    ReportWindow {
        w,
        published,
        _dirs: (tree, data),
    }
}

/// Selects the Hit of `source`, invokes Copy as file and starts a drag, and
/// runs the resulting commands on a fake platform that can drag.
fn copy_and_drag(
    r: &mut ReportWindow,
    source: &str,
    state: Option<locate64_core::search_window::PathState>,
) -> Vec<Call> {
    use locate64_core::search_window::{Action, ClickModifier, HitKey, SearchWindowEvent as Ev};
    r.w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new(source), r.published.clone()),
        modifier: ClickModifier::Plain,
    });
    if let Some(state) = state {
        let batch =
            r.w.drain_commands()
                .into_iter()
                .find_map(|c| match c {
                    Cmd::CheckPathsExist { batch, .. } => Some(batch),
                    _ => None,
                })
                // An unmapped Hit asks for no check; its answer is then stray.
                .unwrap_or(0);
        r.w.send(Ev::PathsChecked {
            batch,
            results: vec![(r.published.clone(), state)],
        });
    }
    r.w.drain_commands();
    r.w.send(Ev::ActionInvoked(Action::CopyAsFile));
    r.w.send(Ev::DragOutStarted);
    let (mut host, fake) = host();
    *fake.can_drag.borrow_mut() = true;
    for command in r.w.drain_commands() {
        host.execute(command);
    }
    fake.calls.take()
}

#[test]
fn copy_as_file_and_drag_do_nothing_for_an_unmapped_hit() {
    use locate64_core::search_window::PathState;
    let mut r = report_window();
    assert!(copy_and_drag(&mut r, "n@b", None).is_empty());
    // An answer for another path does not enable it either.
    assert!(copy_and_drag(&mut r, "n@b", Some(PathState::Exists)).is_empty());
}

#[test]
fn copy_as_file_and_drag_do_nothing_for_a_missing_file() {
    use locate64_core::search_window::PathState;
    let mut r = report_window();
    let calls = copy_and_drag(&mut r, "home", Some(PathState::Missing));
    assert!(calls.is_empty(), "{calls:?}");
}

#[test]
fn copy_as_file_and_drag_reach_the_platform_for_an_existing_file() {
    use locate64_core::search_window::PathState;
    let mut r = report_window();
    let path = PathBuf::from(&r.published);
    let calls = copy_and_drag(&mut r, "home", Some(PathState::Exists));
    assert_eq!(
        calls,
        [Call::CopyFiles(vec![path.clone()]), Call::Drag(vec![path])]
    );
}

/// Reading the shell's registered handlers launches nothing, so these run for real.
#[cfg(windows)]
mod windows_open_with {
    use locate64_gui::desktop::{DesktopPlatform, PlatformError, WindowsPlatform};
    use std::path::{Path, PathBuf};

    /// An existing file called `name` in a directory that lives as long as the result.
    fn file(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, "hello").unwrap();
        (dir, path)
    }

    #[test]
    fn a_text_file_has_named_handlers_with_unique_ids() {
        let (_dir, txt) = file("note.txt");
        // Possibly empty on a bare runner.
        let handlers = WindowsPlatform.handlers_of(&txt).unwrap();
        assert!(
            handlers
                .iter()
                .all(|h| !h.name.is_empty() && !h.id.is_empty())
        );
        // Ids are unique, so a choice names one handler.
        let mut ids: Vec<_> = handlers.iter().map(|h| h.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), handlers.len());
    }

    /// What the shell says about the default app for `.ext`: `what` is an `ASSOCSTR_*`.
    fn shell_answer(ext: &str, what: i32) -> Option<String> {
        use windows_sys::Win32::UI::Shell::{ASSOCF_NOTRUNCATE, AssocQueryStringW};
        let key: Vec<u16> = format!(".{ext}").encode_utf16().chain([0]).collect();
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: `key` is NUL-terminated; `buf` holds `len` units.
        let hr = unsafe {
            AssocQueryStringW(
                ASSOCF_NOTRUNCATE,
                what,
                key.as_ptr(),
                std::ptr::null(),
                buf.as_mut_ptr(),
                &mut len,
            )
        };
        let end = buf.iter().position(|&c| c == 0)?;
        (hr >= 0 && end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
    }

    #[test]
    fn the_default_handler_is_the_app_the_shell_names() {
        use windows_sys::Win32::UI::Shell::{
            ASSOCSTR_APPID, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME,
        };
        for ext in ["txt", "png"] {
            let exe = shell_answer(ext, ASSOCSTR_EXECUTABLE);
            let app_id = shell_answer(ext, ASSOCSTR_APPID);
            let friendly = shell_answer(ext, ASSOCSTR_FRIENDLYAPPNAME);
            if exe.is_none() && app_id.is_none() && friendly.is_none() {
                continue; // a bare runner has no default for this type
            }
            let (_dir, path) = file(&format!("f.{ext}"));
            let handlers = WindowsPlatform.handlers_of(&path).unwrap();
            let defaults: Vec<_> = handlers.iter().filter(|h| h.is_default).collect();
            // The shell's default may be no recommended handler (none marked), never several.
            assert!(defaults.len() <= 1, "{ext}: {handlers:?}");
            let Some(default) = defaults.first() else {
                continue;
            };
            assert!(handlers[0].is_default, "{ext}: default first");
            let file_name = |p: &str| p.rsplit('\\').next().unwrap_or(p).to_lowercase();
            let named = friendly
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(&default.name))
                || exe
                    .as_deref()
                    .is_some_and(|e| file_name(e) == file_name(&default.id))
                || app_id
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&default.id));
            assert!(
                named,
                "{ext}: {default:?} vs {exe:?} {app_id:?} {friendly:?}"
            );
        }
    }

    #[test]
    fn a_type_with_a_shell_default_among_its_handlers_has_exactly_one_default() {
        use windows_sys::Win32::UI::Shell::ASSOCSTR_FRIENDLYAPPNAME;
        for ext in ["txt", "png"] {
            // A bare runner (Server) may have no default for a type: skip it.
            let Some(friendly) = shell_answer(ext, ASSOCSTR_FRIENDLYAPPNAME) else {
                continue;
            };
            let (_dir, path) = file(&format!("f.{ext}"));
            let handlers = WindowsPlatform.handlers_of(&path).unwrap();
            if !handlers
                .iter()
                .any(|h| h.name.eq_ignore_ascii_case(&friendly))
            {
                continue; // the default is not a recommended handler
            }
            let defaults = handlers.iter().filter(|h| h.is_default).count();
            assert_eq!(defaults, 1, "{ext}: {handlers:?}");
        }
    }

    #[test]
    fn a_selection_has_only_the_handlers_common_to_every_type() {
        let (_dir, txt) = file("a.txt");
        let (_dir2, log) = file("b.log");
        let ids = |paths: &[PathBuf]| -> Vec<String> {
            WindowsPlatform
                .handlers_for(paths)
                .unwrap()
                .into_iter()
                .map(|h| h.id)
                .collect()
        };
        let of_txt = ids(std::slice::from_ref(&txt));
        let of_log = ids(std::slice::from_ref(&log));
        let expected: Vec<String> = of_txt
            .iter()
            .filter(|id| of_log.contains(id))
            .cloned()
            .collect();
        assert_eq!(ids(&[txt, log]), expected);
    }

    #[test]
    fn a_file_without_an_extension_has_no_handlers() {
        let (_dir, bare) = file("README");
        assert!(WindowsPlatform.handlers_of(&bare).unwrap().is_empty());
    }

    #[test]
    fn a_missing_file_is_refused_before_anything_is_launched() {
        let (_dir, txt) = file("note.txt");
        let handler = WindowsPlatform
            .handlers_of(&txt)
            .unwrap()
            .into_iter()
            .next()
            .expect("a text handler");
        let gone = txt.with_file_name("gone.txt");
        assert_eq!(
            WindowsPlatform.handlers_of(&gone),
            Err(PlatformError::NotFound)
        );
        assert_eq!(
            WindowsPlatform.open_with(&handler, std::slice::from_ref(&gone)),
            Err(PlatformError::NotFound)
        );
        assert_eq!(
            WindowsPlatform.system_open_with_dialog(Path::new(&gone)),
            Err(PlatformError::NotFound)
        );
    }

    #[test]
    fn the_system_dialog_is_available() {
        assert!(WindowsPlatform.has_system_open_with_dialog());
    }

    /// By hand: launches the default handler of `.txt` with two files, then
    /// with a `.txt` and a `.log` together (one launch per type).
    #[test]
    #[ignore = "launches an application: run by hand with --ignored"]
    fn open_with_launches_the_handler_with_the_files() {
        let (dir, first) = file("locate64-note.txt");
        let second = dir.path().join("locate64-second.txt");
        let log = dir.path().join("locate64-note.log");
        std::fs::write(&second, "hello").unwrap();
        std::fs::write(&log, "hello").unwrap();
        let handlers = WindowsPlatform.handlers_of(&first).unwrap();
        let handler = &handlers[0];
        assert_eq!(
            WindowsPlatform.open_with(handler, &[first.clone(), second]),
            Ok(())
        );
        assert_eq!(WindowsPlatform.open_with(handler, &[first, log]), Ok(()));
    }

    /// By hand: shows the system Open with dialog.
    #[test]
    #[ignore = "shows a dialog: run by hand with --ignored"]
    fn the_system_dialog_opens() {
        let (_dir, file) = file("locate64-note.txt");
        // Returns at once; the dialog stays up until closed by hand.
        assert_eq!(WindowsPlatform.system_open_with_dialog(&file), Ok(()));
    }
}

/// "Copy as file" on Windows, read back from the real clipboard.
#[cfg(windows)]
mod windows_copy_as_file {
    use super::{CLIPBOARD, read_clipboard_text};
    use locate64_gui::desktop::{DesktopPlatform, WindowsPlatform};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_HDROP;
    use windows_sys::Win32::UI::Shell::DragQueryFileW;

    /// The `CF_HDROP` file list and the Preferred DropEffect; `None` when the clipboard cannot be opened.
    fn read_files_and_effect() -> Option<(Vec<String>, Option<u32>)> {
        // SAFETY: handles come from the open clipboard and are copied out before it closes.
        unsafe {
            let mut opened = false;
            for _ in 0..50 {
                if OpenClipboard(std::ptr::null_mut()) != 0 {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if !opened {
                return None;
            }
            let mut files = Vec::new();
            let drop = GetClipboardData(CF_HDROP as u32);
            if !drop.is_null() {
                let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
                for i in 0..count {
                    let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
                    let mut buf = vec![0u16; len as usize + 1];
                    DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
                    files.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
            }
            let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
            let handle = GetClipboardData(RegisterClipboardFormatW(name.as_ptr()));
            let mut effect = None;
            if !handle.is_null() {
                let ptr = GlobalLock(handle) as *const u32;
                if !ptr.is_null() {
                    effect = Some(*ptr);
                    GlobalUnlock(handle);
                }
            }
            CloseClipboard();
            Some((files, effect))
        }
    }

    #[test]
    fn copied_files_are_a_file_list_with_the_paths_as_text_and_a_copy_effect() {
        let _guard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("one.txt");
        let b = dir.path().join("two é.txt");
        std::fs::write(&a, "1").unwrap();
        std::fs::write(&b, "2").unwrap();
        let platform = WindowsPlatform;
        assert!(platform.can_copy_files());
        // Skip where the clipboard is unavailable; keep the user's text to put back.
        let saved = match read_clipboard_text() {
            Ok(saved) => saved,
            Err(why) => return eprintln!("skipped: {why}"),
        };
        let copied = platform.copy_files(&[a.clone(), b.clone()]);
        let files = read_files_and_effect();
        let text = read_clipboard_text();
        if let Some(saved) = saved {
            platform.copy_paths(&saved).unwrap();
        }
        copied.unwrap();
        let (files, effect) = files.unwrap();
        let shown = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert_eq!(files, vec![shown(&a), shown(&b)]);
        assert_eq!(
            text.unwrap().as_deref(),
            Some(format!("{}\r\n{}", shown(&a), shown(&b)).as_str())
        );
        // DROPEFFECT_COPY
        assert_eq!(effect, Some(1));
    }

    #[test]
    fn dragging_out_is_available() {
        assert!(WindowsPlatform.can_drag_out());
    }
}

#[test]
fn open_folder_opens_the_folder_in_the_file_manager() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    open_folder(&fake, dir.path()).unwrap();
    assert_eq!(
        *fake.calls.borrow(),
        [Call::Open(vec![dir.path().to_path_buf()])]
    );
}

#[test]
fn open_folder_makes_a_folder_that_does_not_exist_yet() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("locate64");
    let fake = Fake::default();
    open_folder(&fake, &missing).unwrap();
    assert!(missing.is_dir());
    assert_eq!(*fake.calls.borrow(), [Call::Open(vec![missing])]);
}

#[test]
fn open_folder_says_why_the_file_manager_did_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    *fake.fail_with.borrow_mut() = Some(PlatformError::NoHandler);
    assert_eq!(
        open_folder(&fake, dir.path()),
        Err(PlatformError::NoHandler)
    );
}

#[test]
fn open_folder_fails_when_the_folder_cannot_be_made() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    let fake = Fake::default();
    assert!(open_folder(&fake, &file.join("locate64")).is_err());
    assert!(fake.calls.borrow().is_empty());
}
