//! Keyboard model of the search window (search-window/12): platform-neutral
//! key events map to state changes and host commands.
use crate::common;
use common::*;
use locate64_core::search_window::{
    Focus, Key, Modifiers, Platform, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceId, ViewMode,
};
use locate64_core::{Index, Query};

fn tree() -> Index {
    index_of([
        dir("/data", 1),
        file("/data/a.txt", 100, 3),
        file("/data/b.txt", 20, 2),
        file("/data/c.txt", 3, 1),
    ])
}

fn window_on(platform: Platform) -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], platform);
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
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
    window_on(Platform::default())
}

fn mac() -> SearchWindow {
    window_on(Platform {
        macos: true,
        ..Platform::default()
    })
}

const NONE: Modifiers = Modifiers {
    ctrl: false,
    shift: false,
    alt: false,
    meta: false,
};
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const META: Modifiers = Modifiers { meta: true, ..NONE };

fn press(w: &mut SearchWindow, key: Key, modifiers: Modifiers) {
    w.send(Ev::KeyPressed { key, modifiers });
}

fn ch(c: char) -> Key {
    Key::Char(c)
}

fn selected(w: &SearchWindow) -> Vec<String> {
    w.view()
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(|r| r.hit.name().to_string())
        .collect()
}

fn names(w: &SearchWindow) -> Vec<String> {
    w.view()
        .rows
        .iter()
        .map(|r| r.hit.name().to_string())
        .collect()
}

/// The commands the keys caused, without path checks and History bookkeeping.
fn effects(w: &mut SearchWindow) -> Vec<Cmd> {
    w.drain_commands()
        .into_iter()
        .filter(|c| {
            !matches!(
                c,
                Cmd::CheckPathsExist { .. } | Cmd::AppendHistory { .. } | Cmd::StoreHistory { .. }
            )
        })
        .collect()
}

/// Moves into the results and answers the existence checks, so Open etc. are enabled.
fn into_results_with_files_present(w: &mut SearchWindow) {
    press(w, Key::Down, NONE);
    for c in w.drain_commands() {
        if let Cmd::CheckPathsExist { batch, paths } = c {
            w.send(Ev::PathsChecked {
                batch,
                results: paths
                    .into_iter()
                    .map(|p| (p, locate64_core::search_window::PathState::Exists))
                    .collect(),
            });
        }
    }
    w.drain_commands();
}

#[test]
fn down_in_the_query_moves_into_the_results_and_selects_the_first_row() {
    let mut w = window();
    assert_eq!(w.view().focus, Focus::Query);
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().focus, Focus::Results);
    assert_eq!(selected(&w), vec![names(&w)[0].clone()]);
}

#[test]
fn down_in_an_empty_query_opens_history_instead() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::HistoryLoaded(vec!["foo".into()]));
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().history, Some(vec!["foo".to_string()]));
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn ctrl_h_opens_history_in_an_empty_query() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::HistoryLoaded(vec!["foo".into()]));
    press(&mut w, ch('h'), CTRL);
    assert!(w.view().history.is_some());
}

#[test]
fn arrows_move_the_selection_and_shift_arrows_extend_it() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    let order = names(&w);
    press(&mut w, Key::Down, NONE);
    assert_eq!(selected(&w), vec![order[1].clone()]);
    press(&mut w, Key::Down, SHIFT);
    assert_eq!(selected(&w), vec![order[1].clone(), order[2].clone()]);
    press(&mut w, Key::Up, NONE);
    assert_eq!(selected(&w), vec![order[1].clone()]);
    press(&mut w, Key::Up, NONE);
    press(&mut w, Key::Up, NONE);
    assert_eq!(selected(&w), vec![order[0].clone()]);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    assert_eq!(selected(&w), vec![order[2].clone()]);
}

#[test]
fn page_keys_move_by_the_rows_in_view_and_home_and_end_go_to_the_ends() {
    let mut w = window();
    w.send(Ev::ScrollPositionChanged {
        top_row: 0,
        visible_rows: 2,
    });
    press(&mut w, Key::Down, NONE);
    let order = names(&w);
    press(&mut w, Key::PageDown, NONE);
    assert_eq!(selected(&w), vec![order[2].clone()]);
    press(&mut w, Key::PageDown, NONE);
    assert_eq!(
        selected(&w),
        vec![order[2].clone()],
        "stops at the last Hit"
    );
    press(&mut w, Key::PageUp, SHIFT);
    assert_eq!(selected(&w), order[0..=2].to_vec());
    press(&mut w, Key::End, NONE);
    assert_eq!(selected(&w), vec![order[2].clone()]);
    press(&mut w, Key::Home, NONE);
    assert_eq!(selected(&w), vec![order[0].clone()]);
    press(&mut w, Key::End, SHIFT);
    assert_eq!(selected(&w), order);
}

#[test]
fn page_keys_with_alt_are_left_to_the_system() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    let alt = Modifiers { alt: true, ..NONE };
    for key in [Key::Home, Key::End, Key::PageUp, Key::PageDown] {
        assert!(!w.claims_key(key, alt), "{key:?}");
    }
    let before = selected(&w);
    press(&mut w, Key::End, alt);
    assert_eq!(selected(&w), before);
}

#[test]
fn home_and_end_stay_with_the_query_field_while_it_has_the_focus() {
    let mut w = window();
    for key in [Key::Home, Key::End, Key::PageUp, Key::PageDown] {
        assert!(!w.claims_key(key, NONE), "{key:?}");
        press(&mut w, key, NONE);
    }
    assert!(selected(&w).is_empty());
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn the_focused_hit_follows_the_arrows() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    let focused = w.view().focused_hit.expect("a focused Hit");
    assert_eq!(focused, w.view().rows[1].key());
}

#[test]
fn escape_in_the_query_clears_a_typed_query_and_leaves_the_focus_there() {
    let mut w = window();
    w.send(Ev::QueryChanged("beach".into()));
    w.send(Ev::CursorMoved(5));
    assert_eq!(w.view().focus, Focus::Query);
    press(&mut w, Key::Escape, NONE);
    let v = w.view();
    assert_eq!(v.query, "");
    assert_eq!(v.cursor, 0);
    assert_eq!(v.focus, Focus::Query);
    // with nothing typed, Escape has nothing to clear
    press(&mut w, Key::Escape, NONE);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn escape_in_the_results_returns_to_the_query_and_keeps_the_query() {
    let mut w = window();
    w.send(Ev::QueryChanged("a".into()));
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().focus, Focus::Results);
    press(&mut w, Key::Escape, NONE);
    assert_eq!(w.view().focus, Focus::Query);
    assert_eq!(w.view().query, "a");
}

#[test]
fn escape_in_the_results_returns_to_the_query() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Escape, NONE);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn escape_cancels_a_stream_first_and_then_returns_to_the_query() {
    let mut w = SearchWindow::new(
        vec![Source::server("m@a", "a.test", "media")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.send(Ev::StreamStarted {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    w.send(Ev::StreamBatchReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        hits: tree().search(&Query::parse("txt").unwrap()),
    });
    effects(&mut w);
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().focus, Focus::Results);
    press(&mut w, Key::Escape, NONE);
    assert!(w.view().streaming.is_none());
    assert!(!w.view().complete);
    assert_eq!(w.view().focus, Focus::Results);
    press(&mut w, Key::Escape, NONE);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn escape_closes_history_then_the_context_menu_before_anything_else() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::HistoryLoaded(vec!["foo".into()]));
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Escape, NONE);
    assert!(w.view().history.is_none());

    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Menu, NONE);
    assert!(w.view().context_menu_open);
    press(&mut w, Key::Escape, NONE);
    assert!(!w.view().context_menu_open);
    assert_eq!(w.view().focus, Focus::Results);
}

#[test]
fn printable_keys_in_the_results_go_to_the_query() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('x'), NONE);
    let v = w.view();
    assert_eq!(v.focus, Focus::Query);
    assert_eq!(v.query, "txtx");
    assert_eq!(v.cursor, 4);
    // Shifted letters are printable too.
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('Y'), SHIFT);
    assert_eq!(w.view().query, "txtxY");
}

#[test]
fn printable_keys_in_the_query_are_left_to_the_text_field() {
    let mut w = window();
    press(&mut w, ch('x'), NONE);
    assert_eq!(w.view().query, "txt");
}

#[test]
fn enter_opens_and_ctrl_enter_opens_the_folder() {
    let mut w = window();
    into_results_with_files_present(&mut w);
    press(&mut w, Key::Enter, NONE);
    let cmds = effects(&mut w);
    assert!(matches!(cmds.as_slice(), [Cmd::Open { targets }] if targets.len() == 1));
    press(&mut w, Key::Enter, CTRL);
    let cmds = effects(&mut w);
    assert!(matches!(cmds.as_slice(), [Cmd::OpenFolder { targets }] if targets.len() == 1));
}

#[test]
fn enter_in_the_query_still_starts_the_search_and_opens_nothing() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("txt".into()));
    effects(&mut w);
    press(&mut w, Key::Enter, NONE);
    assert!(
        effects(&mut w)
            .iter()
            .any(|c| matches!(c, Cmd::RunLocalSearch { .. }))
    );
}

#[test]
fn ctrl_c_in_the_results_copies_the_paths_of_the_selected_hits() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, SHIFT);
    effects(&mut w);
    press(&mut w, ch('c'), CTRL);
    let order = names(&w);
    let cmds = effects(&mut w);
    let [Cmd::CopyToClipboard { text }] = cmds.as_slice() else {
        panic!("expected one copy, got {cmds:?}");
    };
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        vec![format!("/data/{}", order[0]), format!("/data/{}", order[1])]
    );
}

#[test]
fn ctrl_c_in_the_query_is_left_to_the_text_field() {
    let mut w = window();
    press(&mut w, ch('c'), CTRL);
    assert!(effects(&mut w).is_empty());
}

#[test]
fn ctrl_a_in_the_results_selects_all_hits() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('a'), CTRL);
    assert_eq!(selected(&w).len(), 3);
}

#[test]
fn ctrl_l_focuses_the_query_from_anywhere() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('l'), CTRL);
    assert_eq!(w.view().focus, Focus::Query);
    w.send(Ev::FocusChanged(Focus::Panel));
    press(&mut w, ch('l'), CTRL);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn ctrl_b_toggles_the_sidebar_and_collapsing_it_moves_panel_focus_to_the_query() {
    let mut w = window();
    assert!(!w.view().sidebar.collapsed);
    press(&mut w, ch('b'), CTRL);
    assert!(w.view().sidebar.collapsed);
    press(&mut w, ch('b'), CTRL);
    assert!(!w.view().sidebar.collapsed);
    w.send(Ev::FocusChanged(Focus::Panel));
    assert_eq!(w.view().focus, Focus::Panel);
    press(&mut w, ch('b'), CTRL);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn ctrl_s_requests_saving_the_current_query() {
    let mut w = window();
    // Saving waits for the Database's stored view settings.
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: None,
    });
    w.drain_commands();
    press(&mut w, ch('s'), CTRL);
    let saved: Vec<_> = effects(&mut w)
        .into_iter()
        .filter_map(|c| match c {
            Cmd::SaveSearch { search } => Some(search.query),
            _ => None,
        })
        .collect();
    assert_eq!(saved, ["txt"]);
    // Nothing to save in the Start panel.
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    press(&mut w, ch('s'), CTRL);
    assert!(effects(&mut w).is_empty());
}

#[test]
fn ctrl_1_2_3_switch_views() {
    let mut w = window();
    assert_eq!(w.view().view_mode, ViewMode::Details);
    press(&mut w, ch('2'), CTRL);
    assert_eq!(w.view().view_mode, ViewMode::List);
    press(&mut w, ch('3'), CTRL);
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    press(&mut w, ch('1'), CTRL);
    assert_eq!(w.view().view_mode, ViewMode::Details);
}

#[test]
fn space_in_the_results_toggles_the_preview_but_not_in_the_query() {
    let mut w = window();
    press(&mut w, Key::Space, NONE);
    assert!(!w.view().preview_open);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Space, NONE);
    assert!(w.view().preview_open);
    press(&mut w, Key::Space, NONE);
    assert!(!w.view().preview_open);
}

#[test]
fn menu_key_and_shift_f10_open_the_context_menu_for_the_focused_hit() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Menu, NONE);
    let v = w.view();
    assert!(v.context_menu_open);
    assert!(!v.context_menu.is_empty());
    press(&mut w, Key::Escape, NONE);
    assert!(!w.view().context_menu_open);
    press(&mut w, Key::F10, SHIFT);
    assert!(w.view().context_menu_open);
    // Plain F10 does nothing.
    press(&mut w, Key::Escape, NONE);
    press(&mut w, Key::F10, NONE);
    assert!(!w.view().context_menu_open);
}

#[test]
fn the_context_menu_needs_a_focused_hit() {
    let mut w = window();
    press(&mut w, Key::Menu, NONE);
    assert!(!w.view().context_menu_open);
}

#[test]
fn on_macos_cmd_replaces_ctrl() {
    let mut w = mac();
    press(&mut w, Key::Down, NONE);
    effects(&mut w);
    press(&mut w, ch('c'), CTRL);
    assert!(effects(&mut w).is_empty());
    press(&mut w, ch('c'), META);
    assert!(matches!(
        effects(&mut w).as_slice(),
        [Cmd::CopyToClipboard { .. }]
    ));
    press(&mut w, ch('2'), CTRL);
    assert_eq!(w.view().view_mode, ViewMode::Details);
    press(&mut w, ch('2'), META);
    assert_eq!(w.view().view_mode, ViewMode::List);
    press(&mut w, ch('b'), CTRL);
    assert!(!w.view().sidebar.collapsed);
    press(&mut w, ch('b'), META);
    assert!(w.view().sidebar.collapsed);
    press(&mut w, ch('l'), META);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn off_macos_cmd_does_nothing() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    effects(&mut w);
    press(&mut w, ch('c'), META);
    assert!(effects(&mut w).is_empty());
    press(&mut w, ch('b'), META);
    assert!(!w.view().sidebar.collapsed);
}

#[test]
fn a_ctrl_chord_is_not_typing_in_the_results() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('q'), CTRL);
    assert_eq!(w.view().query, "txt");
    assert_eq!(w.view().focus, Focus::Results);
}

#[test]
fn on_macos_ctrl_chords_are_not_typing_either() {
    let mut w = mac();
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('q'), META);
    assert_eq!(w.view().query, "txt");
}

fn with_context_menu() -> SearchWindow {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Menu, NONE);
    assert!(w.view().context_menu_open);
    w
}

#[test]
fn the_host_can_report_the_context_menu_closed() {
    let mut w = with_context_menu();
    w.send(Ev::ContextMenuDismissed);
    assert!(!w.view().context_menu_open);
}

#[test]
fn clicks_focus_changes_and_select_all_close_the_context_menu() {
    let mut w = with_context_menu();
    let key = w.view().rows[1].key();
    w.send(Ev::HitClicked {
        hit: key,
        modifier: locate64_core::search_window::ClickModifier::Plain,
    });
    assert!(!w.view().context_menu_open);
    let mut w = with_context_menu();
    w.send(Ev::FocusChanged(Focus::Query));
    assert!(!w.view().context_menu_open);
    let mut w = with_context_menu();
    w.send(Ev::SelectAll);
    assert!(!w.view().context_menu_open);
}

#[test]
fn altgr_characters_type_instead_of_triggering_shortcuts() {
    let altgr = Modifiers {
        ctrl: true,
        alt: true,
        ..NONE
    };
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('@'), altgr);
    assert_eq!(w.view().query, "txt@");
    // AltGr+B is a character, not the sidebar shortcut.
    press(&mut w, Key::Down, NONE);
    press(&mut w, ch('b'), altgr);
    assert!(!w.view().sidebar.collapsed);
}

#[test]
fn a_context_menu_request_for_a_hit_no_longer_shown_does_nothing() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    // The query changes and results shrink; the old focused Hit is gone.
    w.send(Ev::QueryChanged("b.txt".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    w.send(Ev::LocalHitsReceived {
        generation: 2,
        source: SourceId::new("home"),
        hits: tree().search(&Query::parse("b.txt").unwrap()),
        capped: false,
    });
    w.send(Ev::FocusChanged(Focus::Results));
    let gone = locate64_core::search_window::HitKey::new(SourceId::new("home"), "/data/a.txt");
    w.send(Ev::ContextMenuRequested { hit: gone });
    assert!(!w.view().context_menu_open);
    press(&mut w, Key::Menu, NONE);
    assert!(!w.view().context_menu_open);
}

#[test]
fn printable_keys_with_the_panel_focused_go_to_the_query() {
    let mut w = window();
    w.send(Ev::FocusChanged(Focus::Panel));
    press(&mut w, ch('x'), NONE);
    assert_eq!(w.view().query, "txtx");
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn keys_that_do_not_change_the_selection_do_not_recheck_paths() {
    let mut w = window();
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: None,
    });
    press(&mut w, Key::Down, NONE);
    // Left unanswered: a selection event would ask again.
    w.drain_commands();
    press(&mut w, Key::Space, NONE);
    press(&mut w, ch('l'), CTRL);
    // Toggling the Preview is persisted (search-window/13), but asks for no path checks.
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    assert!(matches!(cmds[0], Cmd::PersistViewSettings { .. }));
}

#[test]
fn a_folder_becomes_the_preview_target_by_keyboard_like_a_file() {
    let index = index_of([
        dir("/data", 1),
        dir("/data/pics.d", 1),
        file("/data/pics.d/x", 40, 1),
        file("/data/pics.txt", 5, 1),
    ]);
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("pics".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: index.search(&Query::parse("pics").unwrap()),
        capped: false,
    });
    w.drain_commands();
    let mut kinds = vec![];
    for _ in 0..2 {
        press(&mut w, Key::Down, NONE);
        press(&mut w, Key::Space, NONE);
        let v = w.view();
        let target = v.preview_target.expect("a focused Hit is previewed");
        assert_eq!(v.focused_hit.as_ref(), Some(&target.key()));
        kinds.push(target.hit.kind());
        // Close the Preview and move on to the next Hit.
        press(&mut w, Key::Space, NONE);
    }
    assert!(kinds.contains(&locate64_core::EntryKind::Dir));
    assert!(kinds.contains(&locate64_core::EntryKind::File));
}

// A host that lets the browser (or toolkit) handle keys needs to know which
// ones the model took, so that it stops only those: Ctrl+V in the Query field
// is a paste, Ctrl+L is the window's.
#[test]
fn the_model_claims_the_keys_it_acts_on_and_leaves_text_editing_to_the_field() {
    let mut w = window();
    assert_eq!(w.view().focus, Focus::Query);
    // text editing belongs to the field
    for c in ['v', 'x', 'c', 'a', 'z'] {
        assert!(
            !w.claims_key(Key::Char(c), CTRL),
            "Ctrl+{c} in the Query field"
        );
    }
    assert!(!w.claims_key(Key::Up, NONE));
    assert!(!w.claims_key(Key::Char('a'), NONE), "typing in the field");
    assert!(!w.claims_key(Key::Space, NONE));
    // the window's shortcuts and keys
    for c in ['l', 'b', 'h', 's', '1', '2', '3'] {
        assert!(w.claims_key(Key::Char(c), CTRL), "Ctrl+{c}");
    }
    assert!(w.claims_key(Key::Down, NONE));
    assert!(w.claims_key(Key::Enter, NONE));
    assert!(!w.claims_key(Key::Enter, CTRL));
    assert!(w.claims_key(Key::Escape, NONE));

    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().focus, Focus::Results);
    // in the results Ctrl+C and Ctrl+A are the window's; typing goes to the Query
    assert!(w.claims_key(Key::Char('c'), CTRL));
    assert!(w.claims_key(Key::Char('a'), CTRL));
    assert!(!w.claims_key(Key::Char('v'), CTRL));
    assert!(w.claims_key(Key::Char('x'), NONE));
    assert!(w.claims_key(Key::Space, NONE));
    assert!(w.claims_key(Key::Up, NONE) && w.claims_key(Key::Down, SHIFT));
    assert!(w.claims_key(Key::Enter, CTRL));
    assert!(!w.claims_key(Key::Char('x'), META));
}

#[test]
fn cmd_replaces_ctrl_for_claims_on_macos() {
    let w = mac();
    assert!(w.claims_key(Key::Char('l'), META));
    assert!(!w.claims_key(Key::Char('l'), CTRL));
}

// One source of truth: a key the model does not claim changes nothing, in any focus.
#[test]
fn an_unclaimed_key_changes_nothing() {
    let keys = [
        Key::Char('a'),
        Key::Char('v'),
        Key::Char('h'),
        Key::Char('c'),
        Key::Space,
        Key::Up,
        Key::Down,
        Key::Enter,
        Key::Menu,
        Key::F10,
        Key::Escape,
    ];
    for focus in [Focus::Query, Focus::Results, Focus::Panel] {
        for key in keys {
            for modifiers in [NONE, CTRL, SHIFT, META] {
                let mut w = window();
                w.send(Ev::FocusChanged(focus));
                w.drain_commands();
                if w.claims_key(key, modifiers) {
                    continue;
                }
                let before = w.view();
                press(&mut w, key, modifiers);
                assert_eq!(w.view(), before, "{key:?} {modifiers:?} in {focus:?}");
                assert!(
                    w.drain_commands().is_empty(),
                    "{key:?} {modifiers:?} in {focus:?}"
                );
            }
        }
    }
}

// History dropdown keys (search-window/21): the highlight is part of the view.
fn with_history(entries: &[&str]) -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::HistoryLoaded(
        entries.iter().map(|e| e.to_string()).collect(),
    ));
    w
}

#[test]
fn history_opens_with_nothing_highlighted_and_the_arrows_walk_the_entries() {
    let mut w = with_history(&["a", "b", "c"]);
    press(&mut w, Key::Down, NONE);
    assert!(w.view().history.is_some());
    assert_eq!(w.view().history_highlight, None);
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().history_highlight, Some(0));
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    assert_eq!(
        w.view().history_highlight,
        Some(2),
        "stops at the last entry"
    );
    press(&mut w, Key::Up, NONE);
    assert_eq!(w.view().history_highlight, Some(1));
    press(&mut w, Key::Up, NONE);
    press(&mut w, Key::Up, NONE);
    assert_eq!(
        w.view().history_highlight,
        Some(0),
        "stops at the first entry"
    );
    assert_eq!(
        w.view().focus,
        Focus::Query,
        "the arrows do not leave the Query"
    );
}

#[test]
fn up_with_nothing_highlighted_keeps_it_that_way() {
    let mut w = with_history(&["a", "b"]);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Up, NONE);
    assert_eq!(w.view().history_highlight, None);
}

#[test]
fn enter_chooses_the_highlighted_entry_and_runs_it() {
    let mut w = with_history(&["a", "b", "c"]);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Enter, NONE);
    let v = w.view();
    assert_eq!(v.query, "b");
    assert!(v.history.is_none());
    assert_eq!(v.history_highlight, None);
}

#[test]
fn enter_with_nothing_highlighted_is_not_a_choice() {
    let mut w = with_history(&["a"]);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Enter, NONE);
    assert_eq!(w.view().query, "");
}

#[test]
fn escape_closes_history_and_drops_the_highlight_and_reopening_starts_clean() {
    let mut w = with_history(&["a", "b"]);
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().history_highlight, Some(0));
    press(&mut w, Key::Escape, NONE);
    assert!(w.view().history.is_none());
    assert_eq!(w.view().history_highlight, None);
    press(&mut w, Key::Down, NONE);
    assert!(w.view().history.is_some());
    assert_eq!(w.view().history_highlight, None);
}

#[test]
fn the_model_claims_the_history_arrows_and_enter_on_a_highlight() {
    let mut w = with_history(&["a", "b"]);
    press(&mut w, Key::Down, NONE);
    assert!(w.claims_key(Key::Down, NONE));
    assert!(w.claims_key(Key::Up, NONE));
    press(&mut w, Key::Down, NONE);
    assert!(w.claims_key(Key::Enter, NONE));
    assert!(!w.claims_key(Key::Enter, CTRL));
}

#[test]
fn a_highlight_that_history_no_longer_has_is_dropped() {
    let mut w = with_history(&["a", "b", "c"]);
    press(&mut w, Key::Down, NONE);
    for _ in 0..3 {
        press(&mut w, Key::Down, NONE);
    }
    assert_eq!(w.view().history_highlight, Some(2));
    w.send(Ev::HistoryLimitChanged(1));
    assert_eq!(w.view().history_highlight, Some(0));
    w.send(Ev::HistoryLimitChanged(0));
    assert_eq!(w.view().history_highlight, None);
}

// Tab accepts the first autocomplete suggestion (search-window/21).
fn typing(text: &str) -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged(text.into()));
    w.send(Ev::CursorMoved(text.chars().count()));
    w
}

#[test]
fn tab_accepts_the_first_suggestion_in_the_query() {
    let mut w = typing("siz");
    assert_eq!(w.view().suggestions, ["size:"]);
    assert!(w.claims_key(Key::Tab, NONE));
    press(&mut w, Key::Tab, NONE);
    assert_eq!(w.view().query, "size:");
}

// The focus rule (native-ui-overhaul/11): Autocomplete closed because the Query lost the
// focus stays closed, for what is painted and for Tab alike, until an edit or a caret move.
#[test]
fn a_blurred_query_has_no_suggestions_and_tab_does_not_complete_from_a_hidden_list() {
    let mut w = typing("siz");
    w.send(Ev::QueryBlurred);
    assert!(w.view().suggestions.is_empty());
    assert!(!w.claims_key(Key::Tab, NONE));
    press(&mut w, Key::Tab, NONE);
    assert_eq!(w.view().query, "siz");
}

#[test]
fn an_edit_or_a_caret_move_brings_the_suggestions_back_the_focus_does_not() {
    let mut w = typing("si");
    w.send(Ev::QueryBlurred);
    w.send(Ev::FocusChanged(Focus::Query));
    assert!(w.view().suggestions.is_empty(), "the focus coming back");
    // the caret moved by arriving (Tab selects all), not by the User
    w.send(Ev::CursorSynced(0));
    w.send(Ev::CursorSynced(2));
    assert!(w.view().suggestions.is_empty());
    w.send(Ev::CursorMoved(0));
    assert!(
        w.view().suggestions.is_empty(),
        "nothing to complete at the start"
    );
    w.send(Ev::CursorMoved(2));
    assert_eq!(w.view().suggestions, ["size:"]);

    w.send(Ev::QueryBlurred);
    assert!(w.view().suggestions.is_empty());
    w.send(Ev::QueryChanged("si".into()));
    w.send(Ev::CursorMoved(2));
    assert_eq!(w.view().suggestions, ["size:"]);
}

#[test]
fn tab_without_a_suggestion_is_not_claimed_and_changes_nothing() {
    let mut w = typing("plain");
    assert!(w.view().suggestions.is_empty());
    assert!(!w.claims_key(Key::Tab, NONE));
    press(&mut w, Key::Tab, NONE);
    assert_eq!(w.view().query, "plain");
}

#[test]
fn tab_with_a_modifier_or_outside_the_query_is_not_claimed() {
    let mut w = typing("siz");
    for m in [SHIFT, CTRL, META] {
        assert!(!w.claims_key(Key::Tab, m));
    }
    w.send(Ev::FocusChanged(Focus::Results));
    assert!(!w.claims_key(Key::Tab, NONE));
    press(&mut w, Key::Tab, NONE);
    assert_eq!(w.view().query, "siz");
}

// A character the model leaves alone while the Query has focus goes to the
// Query when the host says its text field did not have the key.
#[test]
fn a_printable_key_outside_the_query_field_is_typed_into_the_query() {
    let mut w = window();
    assert_eq!(w.view().focus, Focus::Query);
    w.send(Ev::KeyPressedOutsideQueryField {
        key: ch('x'),
        modifiers: NONE,
    });
    assert_eq!(w.view().query, "txtx");
    w.send(Ev::KeyPressedOutsideQueryField {
        key: ch('Y'),
        modifiers: SHIFT,
    });
    assert_eq!(w.view().query, "txtxY");
    assert_eq!(w.view().cursor, 5);
}

#[test]
fn keys_outside_the_query_field_that_are_not_printable_work_as_usual() {
    let mut w = window();
    w.send(Ev::KeyPressedOutsideQueryField {
        key: Key::Space,
        modifiers: NONE,
    });
    assert_eq!(w.view().query, "txt");
    w.send(Ev::KeyPressedOutsideQueryField {
        key: ch('x'),
        modifiers: CTRL,
    });
    assert_eq!(w.view().query, "txt");
    w.send(Ev::KeyPressedOutsideQueryField {
        key: Key::Down,
        modifiers: NONE,
    });
    assert_eq!(w.view().focus, Focus::Results);
}

#[test]
fn the_model_claims_a_printable_key_outside_the_query_field_only_while_the_query_has_focus() {
    let mut w = window();
    assert!(w.claims_key_outside_query_field(ch('x'), NONE));
    assert!(w.claims_key_outside_query_field(ch('Y'), SHIFT));
    assert!(!w.claims_key_outside_query_field(ch('x'), CTRL));
    assert!(!w.claims_key_outside_query_field(Key::Space, NONE));
    assert!(
        w.claims_key_outside_query_field(Key::Down, NONE),
        "the keys it claims anyway"
    );
    w.send(Ev::FocusChanged(Focus::Results));
    // in the Results the usual rule (typing moves to the Query) already claims it
    assert!(w.claims_key_outside_query_field(ch('x'), NONE));
}

#[test]
fn an_altgr_character_outside_the_query_field_is_typed() {
    let mut w = window();
    let altgr = Modifiers {
        ctrl: true,
        alt: true,
        ..NONE
    };
    assert!(w.claims_key_outside_query_field(ch('@'), altgr));
    w.send(Ev::KeyPressedOutsideQueryField {
        key: ch('@'),
        modifiers: altgr,
    });
    assert_eq!(w.view().query, "txt@");
}

#[test]
fn a_plain_alt_letter_outside_the_query_field_is_left_to_the_host() {
    let mut w = window();
    let alt = Modifiers { alt: true, ..NONE };
    assert!(!w.claims_key_outside_query_field(ch('v'), alt));
    w.send(Ev::KeyPressedOutsideQueryField {
        key: ch('v'),
        modifiers: alt,
    });
    assert_eq!(w.view().query, "txt");
    // in the Results too
    press(&mut w, Key::Down, NONE);
    assert_eq!(w.view().focus, Focus::Results);
    assert!(!w.claims_key(ch('v'), alt));
    press(&mut w, ch('v'), alt);
    assert_eq!(w.view().query, "txt");
    assert_eq!(w.view().focus, Focus::Results);
}

#[test]
fn shift_down_in_the_query_is_left_to_the_text_field() {
    let mut w = window();
    assert!(!w.claims_key(Key::Down, SHIFT));
    press(&mut w, Key::Down, SHIFT);
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn shift_down_twice_before_any_answer_ends_with_every_selected_path_checked_and_open_enabled() {
    let mut w = window();
    press(&mut w, Key::Down, NONE);
    let mut batches: Vec<(u64, Vec<String>)> = Vec::new();
    let mut collect = |w: &mut SearchWindow| {
        for c in w.drain_commands() {
            if let Cmd::CheckPathsExist { batch, paths } = c {
                batches.push((batch, paths));
            }
        }
    };
    collect(&mut w);
    press(&mut w, Key::Down, SHIFT);
    collect(&mut w);
    press(&mut w, Key::Down, SHIFT);
    collect(&mut w);
    assert_eq!(batches.len(), 3);
    assert_eq!(selected(&w).len(), 3);
    // The host answers the newest batch first, then the older ones.
    for (batch, paths) in batches.into_iter().rev() {
        w.send(Ev::PathsChecked {
            batch,
            results: paths
                .into_iter()
                .map(|p| (p, locate64_core::search_window::PathState::Exists))
                .collect(),
        });
    }
    // The view exposes existence only through the actions: enabled, no reason.
    let open = w
        .view()
        .actions
        .into_iter()
        .find(|i| i.action == locate64_core::search_window::Action::Open)
        .unwrap();
    assert!(open.enabled, "{:?}", open.disabled_reason);
    assert!(open.disabled_reason.is_none());
}

/// Ten Hits in the Thumbnails grid, four tiles a row: rows 0–3, 4–7 and 8–9.
fn grid() -> SearchWindow {
    let mut entries = vec![dir("/data", 1)];
    for i in 0..10 {
        entries.push(file(&format!("/data/f{i}.txt"), 10, 1));
    }
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: index_of(entries).search(&Query::parse("txt").unwrap()),
        capped: false,
    });
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    w.send(Ev::GridColumnsChanged { per_row: 4 });
    w.drain_commands();
    w
}

fn focused_at(w: &SearchWindow) -> usize {
    let order = names(w);
    let sel = selected(w);
    assert_eq!(sel.len(), 1, "one Hit selected: {sel:?}");
    order.iter().position(|n| *n == sel[0]).unwrap()
}

#[test]
fn in_the_thumbnails_grid_the_arrows_move_as_the_tiles_are_laid_out() {
    let mut w = grid();
    press(&mut w, Key::Down, NONE); // from the Query: the first tile
    assert_eq!(focused_at(&w), 0);
    press(&mut w, Key::Right, NONE);
    assert_eq!(focused_at(&w), 1, "Right: the next tile");
    press(&mut w, Key::Down, NONE);
    assert_eq!(focused_at(&w), 5, "Down: the tile below");
    press(&mut w, Key::Down, NONE);
    assert_eq!(focused_at(&w), 9, "the tile below");
    press(&mut w, Key::Down, NONE);
    assert_eq!(focused_at(&w), 9, "no row below the last");
    press(&mut w, Key::Up, NONE);
    assert_eq!(focused_at(&w), 5, "Up: the tile above");
    press(&mut w, Key::Left, NONE);
    assert_eq!(focused_at(&w), 4, "Left: the previous tile");
    press(&mut w, Key::Left, NONE);
    assert_eq!(focused_at(&w), 3, "Left wraps to the end of the row above");
    press(&mut w, Key::Up, NONE);
    assert_eq!(focused_at(&w), 3, "no row above the first");
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, NONE);
    assert_eq!(
        focused_at(&w),
        9,
        "Down onto the shorter last row: its last tile"
    );
}

#[test]
fn shift_with_the_grid_arrows_extends_the_selection() {
    let mut w = grid();
    press(&mut w, Key::Down, NONE);
    press(&mut w, Key::Down, SHIFT);
    assert_eq!(selected(&w), names(&w)[0..=4].to_vec());
    press(&mut w, Key::Right, SHIFT);
    assert_eq!(selected(&w), names(&w)[0..=5].to_vec());
}

#[test]
fn left_and_right_move_nothing_outside_the_grid_or_in_the_query_field() {
    let mut w = grid();
    for key in [Key::Left, Key::Right] {
        assert!(!w.claims_key(key, NONE), "Query field: {key:?}");
    }
    press(&mut w, Key::Down, NONE);
    w.send(Ev::ViewSwitched(ViewMode::List));
    for key in [Key::Left, Key::Right] {
        assert!(!w.claims_key(key, NONE), "List: {key:?}");
    }
    press(&mut w, Key::Down, NONE);
    assert_eq!(
        focused_at(&w),
        1,
        "List: Down is the next Hit, whatever the grid's rows"
    );
}
