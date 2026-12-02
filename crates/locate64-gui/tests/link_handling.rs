//! What the GUI does with a `locate64://` link, through a fake platform:
//! each core decision leads to the right platform call or dialog.

use locate64_core::search_window::PathState;
use locate64_core::{LinkError, RemapRule};
use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::link_handling::{LinkContext, LinkEvent, LinkHost};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Open(Vec<PathBuf>),
    Reveal(Vec<PathBuf>),
}

#[derive(Clone, Default)]
struct Fake {
    calls: Rc<RefCell<Vec<Call>>>,
    fail: bool,
}

impl DesktopPlatform for Fake {
    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.calls.borrow_mut().push(Call::Open(paths.to_vec()));
        if self.fail {
            Err(PlatformError::Failed)
        } else {
            Ok(())
        }
    }
    fn reveal(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.calls.borrow_mut().push(Call::Reveal(paths.to_vec()));
        if self.fail {
            Err(PlatformError::NotFound)
        } else {
            Ok(())
        }
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        unreachable!("links never copy")
    }
}

/// One configured Server with one rule; every local path exists unless told otherwise.
struct Ctx {
    state: PathState,
    executable: bool,
}

impl Ctx {
    fn ok() -> Ctx {
        Ctx {
            state: PathState::Exists,
            executable: false,
        }
    }
}

impl LinkContext for Ctx {
    fn remap_rules(&self, server: &str) -> Option<Vec<RemapRule>> {
        (server == "http://nas:8080").then(|| vec![RemapRule::new("/srv/share", "/mnt/share")])
    }
    fn path_state(&self, _: &str) -> PathState {
        self.state
    }
    fn is_executable(&self, _: &str) -> bool {
        self.executable
    }
}

fn link(action: &str, server: &str, path: &str) -> String {
    use locate64_core::percent_encode_component as e;
    format!(
        "locate64://{action}?server={}&db=docs&path={}",
        e(server),
        e(path)
    )
}

fn new_host() -> (LinkHost<Fake>, Rc<RefCell<Vec<Call>>>) {
    let fake = Fake::default();
    let calls = fake.calls.clone();
    (LinkHost::new(fake), calls)
}

#[test]
fn a_reveal_link_reveals_the_remapped_file_and_nothing_else() {
    let (mut host, calls) = new_host();
    let events = host.handle(
        &link("reveal", "http://nas:8080", "/srv/share/a/b.txt"),
        &Ctx::ok(),
    );
    assert_eq!(events, []);
    assert_eq!(
        *calls.borrow(),
        [Call::Reveal(vec!["/mnt/share/a/b.txt".into()])]
    );
}

#[test]
fn an_open_link_asks_with_the_full_local_path_and_opens_only_after_confirmation() {
    let (mut host, calls) = new_host();
    let events = host.handle(
        &link("open", "http://nas:8080", "/srv/share/a.txt"),
        &Ctx::ok(),
    );
    let [LinkEvent::ConfirmOpen { id, path }] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(path, "/mnt/share/a.txt");
    assert_eq!(*calls.borrow(), [], "nothing runs before the answer");

    assert_eq!(host.confirm_open(*id), []);
    assert_eq!(
        *calls.borrow(),
        [Call::Open(vec!["/mnt/share/a.txt".into()])]
    );
    // An answered question cannot be answered again.
    assert_eq!(host.confirm_open(*id), []);
    assert_eq!(calls.borrow().len(), 1);
}

#[test]
fn a_declined_open_link_does_nothing() {
    let (mut host, calls) = new_host();
    let events = host.handle(
        &link("open", "http://nas:8080", "/srv/share/a.txt"),
        &Ctx::ok(),
    );
    let [LinkEvent::ConfirmOpen { id, .. }] = &events[..] else {
        panic!("{events:?}");
    };
    host.cancel_open(*id);
    assert_eq!(host.confirm_open(*id), []);
    assert_eq!(*calls.borrow(), []);
}

#[test]
fn a_newer_open_link_replaces_the_question_and_the_old_answer_is_ignored() {
    let (mut host, calls) = new_host();
    let first = host.handle(
        &link("open", "http://nas:8080", "/srv/share/a.txt"),
        &Ctx::ok(),
    );
    let second = host.handle(
        &link("open", "http://nas:8080", "/srv/share/b.txt"),
        &Ctx::ok(),
    );
    let (LinkEvent::ConfirmOpen { id: old, .. }, LinkEvent::ConfirmOpen { id: new, .. }) =
        (&first[0], second.last().unwrap())
    else {
        panic!("{first:?} {second:?}");
    };
    assert_ne!(old, new);
    host.confirm_open(*old);
    assert_eq!(*calls.borrow(), []);
    host.confirm_open(*new);
    assert_eq!(
        *calls.borrow(),
        [Call::Open(vec!["/mnt/share/b.txt".into()])]
    );
}

#[test]
fn an_open_link_to_a_program_is_revealed_never_opened() {
    let (mut host, calls) = new_host();
    let events = host.handle(
        &link("open", "http://nas:8080", "/srv/share/setup.exe"),
        &Ctx::ok(),
    );
    assert_eq!(
        events,
        [LinkEvent::RevealedInstead {
            path: "/mnt/share/setup.exe".into()
        }]
    );
    assert_eq!(
        *calls.borrow(),
        [Call::Reveal(vec!["/mnt/share/setup.exe".into()])]
    );

    // The executable bit counts too.
    let (mut host, calls) = new_host();
    let ctx = Ctx {
        executable: true,
        ..Ctx::ok()
    };
    host.handle(&link("open", "http://nas:8080", "/srv/share/tool"), &ctx);
    assert!(matches!(calls.borrow()[..], [Call::Reveal(_)]));
}

#[test]
fn an_unmapped_path_opens_remap_rules_with_the_prefix_prefilled() {
    let (mut host, calls) = new_host();
    let events = host.handle(
        &link("reveal", "http://nas:8080", "/other/dir/f.txt"),
        &Ctx::ok(),
    );
    assert_eq!(
        events,
        [LinkEvent::AddRemapRule {
            server: "http://nas:8080".into(),
            prefix: "/other/dir".into()
        }]
    );
    assert_eq!(*calls.borrow(), []);
}

#[test]
fn a_server_that_is_not_configured_is_named_and_nothing_is_done() {
    let (mut host, calls) = new_host();
    let events = host.handle(
        &link("reveal", "http://stranger", "/srv/share/f"),
        &Ctx::ok(),
    );
    assert_eq!(
        events,
        [LinkEvent::UnknownServer {
            server: "http://stranger".into()
        }]
    );
    assert_eq!(*calls.borrow(), []);
}

#[test]
fn a_missing_or_unreachable_file_is_reported_without_a_platform_call() {
    let (mut host, calls) = new_host();
    let ctx = Ctx {
        state: PathState::Missing,
        ..Ctx::ok()
    };
    assert_eq!(
        host.handle(&link("reveal", "http://nas:8080", "/srv/share/f"), &ctx),
        [LinkEvent::NotFound {
            path: "/mnt/share/f".into()
        }]
    );
    let ctx = Ctx {
        state: PathState::Unreachable,
        ..Ctx::ok()
    };
    assert_eq!(
        host.handle(&link("open", "http://nas:8080", "/srv/share/f"), &ctx),
        [LinkEvent::Unreachable {
            path: "/mnt/share/f".into()
        }]
    );
    assert_eq!(*calls.borrow(), []);
}

#[test]
fn malformed_and_foreign_links_are_rejected_with_the_reason() {
    let (mut host, calls) = new_host();
    for (text, why) in [
        ("https://example.com/", LinkError::WrongScheme),
        (
            "locate64://run?server=http%3A%2F%2Fa&db=d&path=%2Fx",
            LinkError::UnknownAction,
        ),
        (
            "locate64://reveal?db=d&path=%2Fx",
            LinkError::MissingParameter,
        ),
    ] {
        assert_eq!(
            host.handle(text, &Ctx::ok()),
            [LinkEvent::Rejected(why)],
            "{text}"
        );
    }
    assert_eq!(*calls.borrow(), []);
}

#[test]
fn a_failed_platform_call_is_reported() {
    let fake = Fake {
        fail: true,
        ..Fake::default()
    };
    let mut host = LinkHost::new(fake);
    let events = host.handle(
        &link("reveal", "http://nas:8080", "/srv/share/f"),
        &Ctx::ok(),
    );
    assert_eq!(events, [LinkEvent::PlatformFailed(PlatformError::NotFound)]);
}

#[cfg(unix)]
#[test]
fn the_native_context_reads_the_configs_servers_and_the_real_file() {
    use locate64_core::{RemapRuleText, ServerDef, TokenStorage};
    use locate64_gui::link_handling::NativeContext;
    use std::os::unix::fs::PermissionsExt;

    let def = ServerDef {
        url: "http://NAS:8080/".into(),
        username: "u".into(),
        token_id: None,
        token_storage: TokenStorage::File,
        tls_fingerprint: None,
        remap: vec![RemapRuleText::new("/srv", "/mnt")],
        synced: Vec::new(),
        guest: false,
    };
    let ctx = NativeContext::new(&[def]);
    // The link carries the normalised URL; the config's spelling still matches.
    assert_eq!(ctx.remap_rules("http://nas:8080").unwrap().len(), 1);
    assert!(ctx.remap_rules("http://other").is_none());

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, "x").unwrap();
    let path = file.to_str().unwrap();
    assert_eq!(ctx.path_state(path), PathState::Exists);
    assert_eq!(
        ctx.path_state(dir.path().join("nope").to_str().unwrap()),
        PathState::Missing
    );
    assert!(!ctx.is_executable(path));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(ctx.is_executable(path));
    // A folder always has the bit and is still not a program.
    assert!(!ctx.is_executable(dir.path().to_str().unwrap()));
}

#[test]
fn every_event_has_a_message_naming_what_matters() {
    use locate64_gui::link_handling::{link_event_text, open_link_prompt};
    let text = |e| link_event_text(&e).unwrap();
    assert!(open_link_prompt("/mnt/share/a b.txt").contains("/mnt/share/a b.txt"));
    assert!(
        text(LinkEvent::NotFound {
            path: "/m/f".into()
        })
        .contains("/m/f")
    );
    assert!(
        text(LinkEvent::Unreachable {
            path: "/m/f".into()
        })
        .contains("/m/f")
    );
    assert!(
        text(LinkEvent::UnknownServer {
            server: "http://x".into()
        })
        .contains("http://x")
    );
    assert!(
        text(LinkEvent::RevealedInstead {
            path: "/m/a.exe".into()
        })
        .contains("/m/a.exe")
    );
    let rule = text(LinkEvent::AddRemapRule {
        server: "http://x".into(),
        prefix: "/p/q".into(),
    });
    assert!(rule.contains("/p/q") && rule.contains("http://x"), "{rule}");
    assert!(!text(LinkEvent::Rejected(LinkError::UnknownAction)).is_empty());
    assert!(!text(LinkEvent::PlatformFailed(PlatformError::Failed)).is_empty());
    // Questions are asked in a dialog, not as a notice.
    assert_eq!(link_event_text(&LinkEvent::ConfirmDismissed), None);
    assert_eq!(
        link_event_text(&LinkEvent::ConfirmOpen {
            id: 1,
            path: "/a".into()
        }),
        None
    );
}

#[test]
fn control_and_direction_characters_in_a_path_are_shown_escaped() {
    use locate64_gui::link_handling::{link_event_text, open_link_prompt};
    let path = "/m/ok\n\nOpen it?\u{1b}[2J\u{202e}txt.exe";
    let prompt = open_link_prompt(path);
    // The path stays on one line of the dialog and shows what it holds.
    assert_eq!(
        prompt.lines().filter(|l| l.contains("Open it?")).count(),
        2,
        "{prompt}"
    );
    assert!(
        prompt.contains(r"/m/ok\n\nOpen it?\u{1b}[2J\u{202e}txt.exe"),
        "{prompt}"
    );
    assert!(!prompt.contains('\u{1b}') && !prompt.contains('\u{202e}'));
    let notice = link_event_text(&LinkEvent::NotFound { path: path.into() }).unwrap();
    assert!(
        !notice.contains('\n') && !notice.contains('\u{202e}'),
        "{notice}"
    );
    // Ordinary non-ASCII text is left alone.
    assert!(open_link_prompt("/m/Übung.txt").contains("/m/Übung.txt"));
}

#[test]
fn the_context_is_read_from_the_config_file_each_time() {
    use locate64_gui::link_handling::NativeContext;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    let server = "[servers.\"http://nas:8080\"]\nusername = \"u\"\n";
    std::fs::write(&config, server).unwrap();
    let before = NativeContext::from_config_file(&config);
    assert_eq!(before.remap_rules("http://nas:8080"), Some(vec![]));

    // A rule added in Settings counts for the next link.
    std::fs::write(
        &config,
        format!(
            "{server}\n[[servers.\"http://nas:8080\".remap]]\nfrom = \"/srv\"\nto = \"/mnt\"\n"
        ),
    )
    .unwrap();
    let after = NativeContext::from_config_file(&config);
    assert_eq!(after.remap_rules("http://nas:8080").unwrap().len(), 1);

    // No readable config: no Servers.
    let none = NativeContext::from_config_file(&dir.path().join("missing.toml"));
    assert!(none.remap_rules("http://nas:8080").is_none());
}

#[test]
fn invisible_and_line_separating_characters_are_escaped_too() {
    use locate64_gui::link_handling::visible;
    for (c, shown) in [
        ('\u{2028}', r"\u{2028}"),
        ('\u{2029}', r"\u{2029}"),
        ('\u{061c}', r"\u{61c}"),
        ('\u{200b}', r"\u{200b}"),
        ('\u{200d}', r"\u{200d}"),
        ('\u{2060}', r"\u{2060}"),
        ('\u{feff}', r"\u{feff}"),
    ] {
        assert_eq!(visible(&format!("a{c}b")), format!("a{shown}b"));
    }
}
