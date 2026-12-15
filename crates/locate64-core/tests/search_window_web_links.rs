//! Web links in the search window (web-links/04): the row's `has_web_link`,
//! "Open in browser", "Copy link" and "Add a web link for me…"; and Web folder
//! links (web-folder-links/02): `has_web_folder_link`, "Open web folder in
//! browser", "Copy web folder link" and their keys.
use crate::common;
use common::*;
use locate64_core::search_window::{
    Action, ClickModifier, HitKey, Platform, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Index, Query};

fn tree() -> Index {
    index_of([
        dir("/data", 1),
        file("/data/a.txt", 100, 3),
        file("/data/b.txt", 20, 2),
        dir("/data/docs.txt", 1),
    ])
}

/// A window whose Server Source returns the tree; `/data/a.txt` and
/// `/data/docs.txt` carry Web links, `/data/b.txt` does not; a.txt and b.txt
/// carry the same Web folder link, docs.txt none. The local Source
/// returns the same Hits without links.
fn window_with(source: Source, platform: Platform) -> SearchWindow {
    let id = SourceId::new("m@a");
    let mut w = SearchWindow::new(vec![source, Source::local("home")], platform);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let hits: Vec<_> = tree()
        .search(&Query::parse("txt").unwrap())
        .into_iter()
        .map(|h| {
            let link = match h.published_path() {
                "/data/a.txt" => Some("https://files.test/data/a.txt".to_string()),
                "/data/docs.txt" => Some("https://files.test/data/docs.txt".to_string()),
                _ => None,
            };
            // a.txt and b.txt share a folder; docs.txt has none
            let folder = match h.published_path() {
                "/data/a.txt" | "/data/b.txt" => Some("https://files.test/data/".to_string()),
                _ => None,
            };
            h.with_web_link(link).with_web_folder_link(folder)
        })
        .collect();
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: id,
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: tree().search(&Query::parse("txt").unwrap()),
        capped: false,
    });
    w.drain_commands();
    w
}

fn window() -> SearchWindow {
    window_with(
        Source::server("m@a", "a.test", "media"),
        Platform::default(),
    )
}

fn click(w: &mut SearchWindow, source: &str, path: &str) {
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new(source), path),
        modifier: ClickModifier::Plain,
    });
}

fn actions(w: &SearchWindow) -> Vec<Action> {
    w.view().actions.iter().map(|i| i.action).collect()
}

#[test]
fn a_row_says_whether_its_hit_has_a_web_link() {
    let w = window();
    let flags: Vec<(String, String, bool)> = w
        .view()
        .rows
        .iter()
        .map(|r| {
            (
                r.source.as_str().to_string(),
                r.hit.published_path().to_string(),
                r.has_web_link,
            )
        })
        .collect();
    assert!(flags.contains(&("m@a".into(), "/data/a.txt".into(), true)));
    assert!(flags.contains(&("m@a".into(), "/data/b.txt".into(), false)));
    assert!(flags.contains(&("home".into(), "/data/a.txt".into(), false)));
}

#[test]
fn the_web_link_actions_appear_only_on_a_hit_with_a_link() {
    let mut w = window();
    click(&mut w, "m@a", "/data/b.txt");
    assert!(!actions(&w).contains(&Action::OpenWebLink));
    assert!(!actions(&w).contains(&Action::CopyWebLink));
    click(&mut w, "m@a", "/data/a.txt");
    let v = w.view();
    for list in [&v.actions, &v.context_menu] {
        let a: Vec<_> = list.iter().map(|i| i.action).collect();
        assert!(a.contains(&Action::OpenWebLink));
        assert!(a.contains(&Action::CopyWebLink));
        assert!(
            list.iter()
                .filter(|i| matches!(i.action, Action::OpenWebLink | Action::CopyWebLink))
                .all(|i| i.enabled)
        );
    }
}

#[test]
fn a_local_hit_has_no_web_link_actions() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt");
    assert!(!actions(&w).contains(&Action::OpenWebLink));
    assert!(!actions(&w).contains(&Action::CopyWebLink));
}

#[test]
fn open_in_browser_emits_open_url_with_the_hits_link() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt");
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::OpenWebLink));
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenUrl {
            url: "https://files.test/data/a.txt".into()
        }]
    );
}

#[test]
fn copy_link_puts_the_link_on_the_clipboard() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt");
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyWebLink));
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: "https://files.test/data/a.txt".into()
        }]
    );
}

#[test]
fn invoking_a_web_link_action_on_a_hit_without_one_does_nothing() {
    let mut w = window();
    click(&mut w, "m@a", "/data/b.txt");
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::OpenWebLink));
    w.send(Ev::ActionInvoked(Action::CopyWebLink));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn several_selected_hits_copy_all_links_but_open_none() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt");
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new("m@a"), "/data/docs.txt"),
        modifier: ClickModifier::Toggle,
    });
    assert!(!actions(&w).contains(&Action::OpenWebLink));
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyWebLink));
    let cmds = w.drain_commands();
    let [Cmd::CopyToClipboard { text }] = &cmds[..] else {
        panic!("{cmds:?}")
    };
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort();
    assert_eq!(
        lines,
        [
            "https://files.test/data/a.txt",
            "https://files.test/data/docs.txt"
        ]
    );
    // one without a link in the selection: no Copy link either
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new("m@a"), "/data/b.txt"),
        modifier: ClickModifier::Toggle,
    });
    assert!(!actions(&w).contains(&Action::CopyWebLink));
}

#[test]
fn a_folder_row_on_a_server_offers_add_a_web_link_for_me_in_the_menu_only() {
    let mut w = window();
    click(&mut w, "m@a", "/data/docs.txt");
    let v = w.view();
    assert!(
        v.context_menu
            .iter()
            .any(|i| i.action == Action::AddWebLink && i.enabled)
    );
    assert!(!actions(&w).contains(&Action::AddWebLink));
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::AddWebLink));
    assert_eq!(
        w.drain_commands(),
        [Cmd::AddWebLink {
            server: "a.test".into(),
            published_path: "/data/docs.txt".into()
        }]
    );
}

#[test]
fn add_a_web_link_for_me_is_absent_for_files_local_folders_and_the_guest() {
    let mut w = window();
    for (source, path) in [("m@a", "/data/a.txt"), ("home", "/data/docs.txt")] {
        click(&mut w, source, path);
        assert!(
            !w.view()
                .context_menu
                .iter()
                .any(|i| i.action == Action::AddWebLink),
            "{source} {path}"
        );
    }
    let mut g = window_with(
        Source::server("m@a", "a.test", "media").as_guest(),
        Platform::default(),
    );
    click(&mut g, "m@a", "/data/docs.txt");
    assert!(
        !g.view()
            .context_menu
            .iter()
            .any(|i| i.action == Action::AddWebLink)
    );
    g.drain_commands();
    g.send(Ev::ActionInvoked(Action::AddWebLink));
    assert!(g.drain_commands().is_empty());
}

const CTRL: locate64_core::search_window::Modifiers = locate64_core::search_window::Modifiers {
    ctrl: true,
    alt: false,
    shift: false,
    meta: false,
};

fn press(w: &mut SearchWindow, c: char) {
    press_with(w, c, CTRL);
}

#[test]
fn ctrl_o_opens_and_ctrl_k_copies_the_web_link() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt");
    w.drain_commands();
    press(&mut w, 'o');
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenUrl {
            url: "https://files.test/data/a.txt".into()
        }]
    );
    press(&mut w, 'k');
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: "https://files.test/data/a.txt".into()
        }]
    );
}

#[test]
fn the_web_link_keys_are_not_claimed_without_a_link() {
    use locate64_core::search_window::Key;
    let mut w = window();
    click(&mut w, "m@a", "/data/b.txt");
    w.send(Ev::FocusChanged(
        locate64_core::search_window::Focus::Results,
    ));
    assert!(!w.claims_key(Key::Char('o'), CTRL));
    assert!(!w.claims_key(Key::Char('k'), CTRL));
    w.drain_commands();
    press(&mut w, 'o');
    press(&mut w, 'k');
    assert!(w.drain_commands().is_empty());
    click(&mut w, "m@a", "/data/a.txt");
    assert!(w.claims_key(Key::Char('o'), CTRL));
    assert!(w.claims_key(Key::Char('k'), CTRL));
}

const CTRL_SHIFT: locate64_core::search_window::Modifiers =
    locate64_core::search_window::Modifiers {
        shift: true,
        ..CTRL
    };

fn press_with(w: &mut SearchWindow, c: char, modifiers: locate64_core::search_window::Modifiers) {
    w.send(Ev::FocusChanged(
        locate64_core::search_window::Focus::Results,
    ));
    w.send(Ev::KeyPressed {
        key: locate64_core::search_window::Key::Char(c),
        modifiers,
    });
}

fn toggle(w: &mut SearchWindow, path: &str) {
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new("m@a"), path),
        modifier: ClickModifier::Toggle,
    });
}

#[test]
fn a_row_says_whether_its_hit_has_a_web_folder_link() {
    let w = window();
    let flag = |source: &str, path: &str| {
        w.view()
            .rows
            .iter()
            .find(|r| r.source.as_str() == source && r.hit.published_path() == path)
            .unwrap()
            .has_web_folder_link
    };
    assert!(flag("m@a", "/data/a.txt"));
    assert!(!flag("m@a", "/data/docs.txt"));
    assert!(!flag("home", "/data/a.txt"));
}

#[test]
fn the_web_folder_actions_follow_the_web_link_ones_and_need_a_folder_link() {
    let mut w = window();
    click(&mut w, "m@a", "/data/docs.txt");
    assert!(!actions(&w).contains(&Action::OpenWebFolderLink));
    assert!(!actions(&w).contains(&Action::CopyWebFolderLink));
    click(&mut w, "m@a", "/data/a.txt");
    let v = w.view();
    for list in [&v.actions, &v.context_menu] {
        let a: Vec<_> = list.iter().map(|i| i.action).collect();
        let at = a.iter().position(|x| *x == Action::CopyWebLink).unwrap();
        assert_eq!(a[at + 1], Action::OpenWebFolderLink);
        assert_eq!(a[at + 2], Action::CopyWebFolderLink);
    }
    click(&mut w, "home", "/data/a.txt");
    assert!(!actions(&w).contains(&Action::OpenWebFolderLink));
}

#[test]
fn several_hits_copy_the_distinct_folder_links_but_open_none() {
    let mut w = window();
    click(&mut w, "m@a", "/data/b.txt");
    toggle(&mut w, "/data/a.txt");
    assert!(!actions(&w).contains(&Action::OpenWebFolderLink));
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::OpenWebFolderLink));
    assert!(w.drain_commands().is_empty());
    w.send(Ev::ActionInvoked(Action::CopyWebFolderLink));
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: "https://files.test/data/".into()
        }]
    );
    // one without a folder link in the selection: no Copy either
    toggle(&mut w, "/data/docs.txt");
    assert!(!actions(&w).contains(&Action::CopyWebFolderLink));
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyWebFolderLink));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn open_web_folder_emits_open_url_with_the_folder_link() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt");
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::OpenWebFolderLink));
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenUrl {
            url: "https://files.test/data/".into()
        }]
    );
}

#[test]
fn copied_folder_links_follow_the_order_of_the_selected_rows() {
    // distinct folder links, in the order the selected rows are shown (as Copy web link)
    let mut w = window();
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 0,
        hits: tree()
            .search(&Query::parse("txt").unwrap())
            .into_iter()
            .map(|h| {
                let f = format!("https://files.test{}/", h.published_path());
                h.with_web_folder_link(Some(f))
            })
            .collect(),
        total: 3,
        capped: false,
    });
    click(&mut w, "m@a", "/data/docs.txt");
    toggle(&mut w, "/data/a.txt");
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyWebFolderLink));
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: "https://files.test/data/a.txt/\nhttps://files.test/data/docs.txt/".into()
        }]
    );
}

#[test]
fn ctrl_shift_o_and_k_open_and_copy_the_web_folder_link() {
    use locate64_core::search_window::Key;
    let mut w = window();
    click(&mut w, "m@a", "/data/docs.txt");
    w.send(Ev::FocusChanged(
        locate64_core::search_window::Focus::Results,
    ));
    assert!(!w.claims_key(Key::Char('O'), CTRL_SHIFT));
    assert!(!w.claims_key(Key::Char('k'), CTRL_SHIFT));
    w.drain_commands();
    press_with(&mut w, 'o', CTRL_SHIFT);
    press_with(&mut w, 'k', CTRL_SHIFT);
    assert!(w.drain_commands().is_empty());
    click(&mut w, "m@a", "/data/a.txt");
    assert!(w.claims_key(Key::Char('o'), CTRL_SHIFT));
    assert!(w.claims_key(Key::Char('K'), CTRL_SHIFT));
    w.drain_commands();
    press_with(&mut w, 'O', CTRL_SHIFT);
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenUrl {
            url: "https://files.test/data/".into()
        }]
    );
    press_with(&mut w, 'k', CTRL_SHIFT);
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: "https://files.test/data/".into()
        }]
    );
}

#[test]
fn with_shift_held_ctrl_o_and_k_no_longer_do_the_web_link() {
    use locate64_core::search_window::Key;
    // docs.txt has a Web link but no folder link: Ctrl+Shift+O/K do nothing
    let mut w = window();
    click(&mut w, "m@a", "/data/docs.txt");
    w.send(Ev::FocusChanged(
        locate64_core::search_window::Focus::Results,
    ));
    assert!(w.claims_key(Key::Char('o'), CTRL));
    assert!(!w.claims_key(Key::Char('o'), CTRL_SHIFT));
    w.drain_commands();
    press_with(&mut w, 'k', CTRL_SHIFT);
    assert!(w.drain_commands().is_empty());
    // a.txt has both: Ctrl+Shift+K copies the folder link, not the file's
    click(&mut w, "m@a", "/data/a.txt");
    w.drain_commands();
    press_with(&mut w, 'k', CTRL_SHIFT);
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: "https://files.test/data/".into()
        }]
    );
}
