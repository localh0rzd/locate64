//! `locate64://` links: text in, link or decision out.

use locate64_core::search_window::PathState;
use locate64_core::{
    FileClass, Link, LinkAction, LinkDecision, LinkError, RemapRule, classify_link_target,
    decide_link,
};

const SERVER: &str = "https://files.example.com";

fn link(action: LinkAction, path: &str) -> Link {
    Link::new(action, SERVER, "main", path).unwrap()
}

#[test]
fn builds_the_documented_format() {
    let text = link(LinkAction::Reveal, "/srv/a b.txt").to_string();
    assert_eq!(
        text,
        "locate64://reveal?server=https%3A%2F%2Ffiles.example.com&db=main&path=%2Fsrv%2Fa%20b.txt"
    );
    assert!(
        link(LinkAction::Open, "/x")
            .to_string()
            .starts_with("locate64://open?")
    );
}

#[test]
fn round_trips_non_ascii_and_windows_published_paths() {
    for path in [
        "/srv/Übung/日本語 ファイル.txt",
        "C:\\Users\\Zoë\\a&b=c#d%e+f.txt",
        "//host/share/名前",
        "/srv/emoji-😀.txt",
    ] {
        for action in [LinkAction::Reveal, LinkAction::Open] {
            let l = Link::new(action, "https://ex.com:8443/base", "dé", path).unwrap();
            assert_eq!(l.to_string().parse::<Link>(), Ok(l));
        }
    }
}

#[test]
fn parses_a_literal_link_with_utf8_escapes() {
    let l: Link =
        "locate64://open?server=https%3A%2F%2Fa.example&db=main&path=%2Fsrv%2F%C3%9Cbung.txt"
            .parse()
            .unwrap();
    assert_eq!(l.action(), LinkAction::Open);
    assert_eq!(l.server(), "https://a.example");
    assert_eq!(l.database(), "main");
    assert_eq!(l.published_path(), "/srv/Übung.txt");
}

#[test]
fn rejects_malformed_links() {
    let ok = "server=https%3A%2F%2Fa&db=m&path=%2Fx";
    let cases = [
        format!("http://reveal?{ok}"),
        format!("locate65://reveal?{ok}"),
        format!("locate64://delete?{ok}"),
        format!("locate64://Reveal?{ok}"),
        "locate64://reveal?db=m&path=%2Fx".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&path=%2Fx".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m".to_string(),
        format!("locate64://reveal?{ok}&extra=1"),
        format!("locate64://reveal?{ok}&path=%2Fy"),
        "locate64://reveal".to_string(),
        "locate64://reveal?".to_string(),
        format!("locate64://reveal/x?{ok}"),
        format!("locate64://reveal?{ok}#frag"),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=%ZZ".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=%FF".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=%2".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=&path=%2Fx".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=".to_string(),
        "locate64://reveal?server=ftp%3A%2F%2Fa&db=m&path=%2Fx".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=%2Fa b".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=%2Fü".to_string(),
        "locate64://reveal?server=https%3A%2F%2Fa&db=m&path=%2Fa+b".to_string(),
        "locate64://reveal//?server=https%3A%2F%2Fa&db=m&path=%2Fx".to_string(),
    ];
    for c in cases {
        assert!(c.parse::<Link>().is_err(), "accepted {c}");
    }
    assert_eq!("mailto:x".parse::<Link>(), Err(LinkError::WrongScheme));
}

fn rules() -> Vec<RemapRule> {
    vec![RemapRule::new("/srv/share", "/mnt/share")]
}

#[test]
fn reveals_by_default() {
    let l = link(LinkAction::Reveal, "/srv/share/a.txt");
    let d = decide_link(&l, Some(&rules()), PathState::Exists, FileClass::Ordinary);
    assert_eq!(
        d,
        LinkDecision::Reveal {
            path: "/mnt/share/a.txt".into()
        }
    );
}

#[test]
fn open_asks_for_confirmation_with_the_full_local_path() {
    let l = link(LinkAction::Open, "/srv/share/a.txt");
    let d = decide_link(&l, Some(&rules()), PathState::Exists, FileClass::Ordinary);
    assert_eq!(
        d,
        LinkDecision::ConfirmOpen {
            path: "/mnt/share/a.txt".into()
        }
    );
}

#[test]
fn executables_and_shortcuts_are_reveal_only_even_when_open_is_asked() {
    let l = link(LinkAction::Open, "/srv/share/run");
    let d = decide_link(&l, Some(&rules()), PathState::Exists, FileClass::RevealOnly);
    assert_eq!(
        d,
        LinkDecision::RevealOnly {
            path: "/mnt/share/run".into()
        }
    );
    // A plain reveal of such a file is just a reveal.
    let l = link(LinkAction::Reveal, "/srv/share/run");
    let d = decide_link(&l, Some(&rules()), PathState::Exists, FileClass::RevealOnly);
    assert_eq!(
        d,
        LinkDecision::Reveal {
            path: "/mnt/share/run".into()
        }
    );
}

#[test]
fn classifies_by_extension_and_unix_executable_bit() {
    for name in [
        "a.exe",
        "A.EXE",
        "a.bat",
        "a.cmd",
        "a.com",
        "a.msi",
        "a.ps1",
        "a.vbs",
        "a.js",
        "a.jse",
        "a.wsf",
        "a.scr",
        "a.lnk",
        "a.url",
        "a.desktop",
        "a.app",
        "a.command",
        "a.sh",
        "a.bash",
        "a.py",
        "a.pl",
        "a.rb",
        "a.jar",
        "a.appimage",
        "a.reg",
        "a.hta",
        "a.pif",
        "a.dll",
    ] {
        assert_eq!(
            classify_link_target(&format!("/x/{name}"), false),
            FileClass::RevealOnly,
            "{name}"
        );
    }
    assert_eq!(
        classify_link_target("/x/notes.txt", false),
        FileClass::Ordinary
    );
    assert_eq!(classify_link_target("/x/noext", false), FileClass::Ordinary);
    assert_eq!(
        classify_link_target("/x/noext", true),
        FileClass::RevealOnly
    );
    assert_eq!(
        classify_link_target("C:\\x\\A.LNK", false),
        FileClass::RevealOnly
    );
}

#[test]
fn unmapped_path_suggests_a_remap_prefix() {
    let l = link(LinkAction::Reveal, "/other/dir/a.txt");
    let d = decide_link(&l, Some(&rules()), PathState::Exists, FileClass::Ordinary);
    assert_eq!(
        d,
        LinkDecision::Unmapped {
            server: SERVER.into(),
            prefix: "/other/dir".into()
        }
    );
    let l = link(LinkAction::Open, "C:\\Data\\a.txt");
    let d = decide_link(&l, Some(&[]), PathState::Exists, FileClass::Ordinary);
    assert_eq!(
        d,
        LinkDecision::Unmapped {
            server: SERVER.into(),
            prefix: "C:\\Data".into()
        }
    );
}

#[test]
fn unknown_server_is_reported() {
    let l = link(LinkAction::Reveal, "/srv/share/a.txt");
    let d = decide_link(&l, None, PathState::Exists, FileClass::Ordinary);
    assert_eq!(
        d,
        LinkDecision::UnknownServer {
            server: SERVER.into()
        }
    );
}

#[test]
fn missing_or_unreachable_files_are_reported_with_the_local_path() {
    let l = link(LinkAction::Reveal, "/srv/share/a.txt");
    let d = decide_link(&l, Some(&rules()), PathState::Missing, FileClass::Ordinary);
    assert_eq!(
        d,
        LinkDecision::NotFound {
            path: "/mnt/share/a.txt".into()
        }
    );
    let d = decide_link(
        &l,
        Some(&rules()),
        PathState::Unreachable,
        FileClass::Ordinary,
    );
    assert_eq!(
        d,
        LinkDecision::Unreachable {
            path: "/mnt/share/a.txt".into()
        }
    );
}

#[test]
fn accepts_a_trailing_slash_after_the_action_and_any_scheme_case() {
    let want = link(LinkAction::Reveal, "/x");
    let text = want.to_string();
    assert_eq!(
        text.replacen("reveal?", "reveal/?", 1).parse::<Link>(),
        Ok(want.clone())
    );
    assert_eq!(
        text.replacen("locate64", "LoCaTe64", 1).parse::<Link>(),
        Ok(want)
    );
}

#[test]
fn the_server_is_normalised_so_it_matches_the_configured_one() {
    let l = Link::new(
        LinkAction::Reveal,
        "https://Files.Example.com/",
        "main",
        "/x",
    )
    .unwrap();
    assert_eq!(l.server(), SERVER);
    let parsed: Link =
        "locate64://reveal?server=https%3A%2F%2FFiles.example.com%2F&db=main&path=%2Fx"
            .parse()
            .unwrap();
    assert_eq!(parsed.server(), SERVER);
}

#[test]
fn new_rejects_what_the_parser_rejects() {
    assert_eq!(
        Link::new(LinkAction::Open, SERVER, "", "/x"),
        Err(LinkError::MissingParameter)
    );
    assert_eq!(
        Link::new(LinkAction::Open, SERVER, "m", ""),
        Err(LinkError::MissingParameter)
    );
    assert_eq!(
        Link::new(LinkAction::Open, "ftp://a", "m", "/x"),
        Err(LinkError::BadServer)
    );
}

#[test]
fn unmapped_prefix_of_a_root_level_or_separatorless_path() {
    let d = decide_link(
        &link(LinkAction::Reveal, "/a.txt"),
        Some(&[]),
        PathState::Exists,
        FileClass::Ordinary,
    );
    assert_eq!(
        d,
        LinkDecision::Unmapped {
            server: SERVER.into(),
            prefix: "/".into()
        }
    );
    let d = decide_link(
        &link(LinkAction::Reveal, "a.txt"),
        Some(&[]),
        PathState::Exists,
        FileClass::Ordinary,
    );
    assert_eq!(
        d,
        LinkDecision::Unmapped {
            server: SERVER.into(),
            prefix: "a.txt".into()
        }
    );
}
