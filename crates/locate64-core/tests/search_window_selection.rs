//! Selection, Action bar and context-menu items of the search window
//! (search-window/11).
use crate::common;
use common::*;
use locate64_core::search_window::{
    Action, ActionTarget, ClickModifier, HitKey, MessageArg, PathState, Platform, RemapRule,
    SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_core::{Index, Query};

fn tree() -> Index {
    index_of([
        dir("/data", 1),
        file("/data/a.txt", 100, 3),
        file("/data/b.txt", 20, 2),
        file("/data/c.txt", 3, 1),
        dir("/data/docs.txt", 1),
        file("/data/docs.txt/x", 1000, 1),
    ])
}

fn window_with(platform: Platform, rules: Vec<RemapRule>) -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("m@a", "a.test", "media"),
        ],
        platform,
    );
    w.send(Ev::RemapRulesChanged {
        server: "a.test".into(),
        rules,
    });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let hits = tree().search(&Query::parse("txt").unwrap());
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: hits.clone(),
        capped: false,
    });
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.drain_commands();
    w
}

fn native_platform() -> Platform {
    Platform {
        can_copy_files: true,
        can_drag_out: true,
        ..Platform::default()
    }
}

fn window() -> SearchWindow {
    window_with(native_platform(), vec![])
}

fn key(source: &str, path: &str) -> HitKey {
    HitKey::new(SourceId::new(source), path)
}

fn click(w: &mut SearchWindow, source: &str, path: &str, modifier: ClickModifier) {
    w.send(Ev::HitClicked {
        hit: key(source, path),
        modifier,
    });
}

fn selected_paths(w: &SearchWindow) -> Vec<(String, String)> {
    w.view()
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(|r| {
            (
                r.source.as_str().to_string(),
                r.hit.published_path().to_string(),
            )
        })
        .collect()
}

fn text_arg(m: &locate64_core::search_window::Message, name: &str) -> Option<String> {
    m.args.iter().find_map(|(k, v)| match v {
        MessageArg::Text(t) if *k == name => Some(t.clone()),
        _ => None,
    })
}

fn number_arg(m: &locate64_core::search_window::Message, name: &str) -> Option<u64> {
    m.args.iter().find_map(|(k, v)| match v {
        MessageArg::Number(n) if *k == name => Some(*n),
        _ => None,
    })
}

#[test]
fn nothing_selected_means_no_selection_status_and_no_actions() {
    let w = window();
    let v = w.view();
    assert_eq!(v.selection.count, 0);
    assert!(v.selection_status.is_none());
    assert!(v.actions.is_empty());
    assert!(v.context_menu.is_empty());
}

#[test]
fn plain_click_selects_one_hit_and_replaces_the_selection() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Plain);
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/b.txt".to_string())]
    );
    let v = w.view();
    assert_eq!(v.selection.count, 1);
    assert_eq!(v.selection.total_size, 20);
    let m = v.selection_status.unwrap();
    assert_eq!(m.id, "status-selection");
    assert_eq!(number_arg(&m, "count"), Some(1));
    assert_eq!(number_arg(&m, "size"), Some(20));
}

#[test]
fn same_path_in_two_sources_is_two_hits() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    assert_eq!(w.view().selection.count, 1);
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Toggle);
    assert_eq!(w.view().selection.count, 2);
    assert_eq!(w.view().selection.total_size, 200);
}

#[test]
fn toggle_adds_and_removes() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "home", "/data/c.txt", ClickModifier::Toggle);
    assert_eq!(w.view().selection.count, 2);
    assert_eq!(w.view().selection.total_size, 103);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Toggle);
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/c.txt".to_string())]
    );
}

#[test]
fn folders_count_at_their_folder_size() {
    let mut w = window();
    click(&mut w, "home", "/data/docs.txt", ClickModifier::Plain);
    assert_eq!(w.view().selection.total_size, 1000);
}

#[test]
fn range_click_selects_between_the_anchor_and_the_click_in_display_order() {
    let mut w = window();
    let order: Vec<String> = w
        .view()
        .rows
        .iter()
        .filter(|r| r.source.as_str() == "home")
        .map(|r| r.hit.published_path().to_string())
        .collect();
    assert!(order.len() >= 3);
    // Rows are merged across Sources; take the full display order.
    let all: Vec<(String, String)> = w
        .view()
        .rows
        .iter()
        .map(|r| {
            (
                r.source.as_str().to_string(),
                r.hit.published_path().to_string(),
            )
        })
        .collect();
    click(&mut w, &all[1].0, &all[1].1, ClickModifier::Plain);
    click(&mut w, &all[3].0, &all[3].1, ClickModifier::Range);
    assert_eq!(selected_paths(&w), all[1..=3].to_vec());
    // The anchor stays: a later range pivots on the same row.
    click(&mut w, &all[0].0, &all[0].1, ClickModifier::Range);
    assert_eq!(selected_paths(&w), all[0..=1].to_vec());
}

#[test]
fn select_all_selects_every_shown_hit() {
    let mut w = window();
    w.send(Ev::SelectAll);
    let v = w.view();
    assert_eq!(v.selection.count as usize, v.rows.len());
    assert!(v.rows.iter().all(|r| r.selected));
}

#[test]
fn selection_survives_a_re_sort_and_new_pages() {
    let mut w = window();
    click(&mut w, "home", "/data/b.txt", ClickModifier::Plain);
    w.send(Ev::ColumnClicked(
        locate64_core::search_window::Column::Size,
    ));
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/b.txt".to_string())]
    );
    // The Server sends another page with more Hits.
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 5,
        hits: tree().search(&Query::parse("c.txt").unwrap()),
        total: 6,
        capped: false,
    });
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/b.txt".to_string())]
    );
    assert_eq!(w.view().selection.count, 1);
}

#[test]
fn native_action_bar_lists_file_actions_and_copy_path() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let v = w.view();
    let actions: Vec<Action> = v.actions.iter().map(|i| i.action).collect();
    assert_eq!(
        actions,
        [
            Action::Open,
            Action::OpenFolder,
            Action::CopyPath,
            Action::OpenWith,
            Action::CopyAsFile
        ]
    );
}

#[test]
fn web_action_bar_lists_download_and_link_instead_of_file_actions() {
    let mut w = window_with(
        Platform {
            web: true,
            content_permission: true,
            ..Platform::default()
        },
        vec![],
    );
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    let actions: Vec<Action> = w.view().actions.iter().map(|i| i.action).collect();
    assert_eq!(
        actions,
        [Action::CopyPath, Action::Download, Action::CopyLink]
    );
}

fn item(w: &SearchWindow, action: Action) -> locate64_core::search_window::ActionItem {
    w.view()
        .actions
        .into_iter()
        .find(|i| i.action == action)
        .unwrap()
}

#[test]
fn file_actions_are_disabled_for_a_remote_hit_no_rule_maps() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    for action in [Action::Open, Action::OpenFolder, Action::OpenWith] {
        let i = item(&w, action);
        assert!(!i.enabled, "{action:?}");
        assert_eq!(i.disabled_reason.unwrap().id, "action-disabled-no-remap");
    }
    assert!(item(&w, Action::CopyPath).enabled);
    assert!(item(&w, Action::CopyPath).disabled_reason.is_none());
    // No path to check, so no existence check is asked for.
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::CheckPathsExist { .. }))
    );
}

#[test]
fn local_hit_file_actions_wait_for_the_existence_check() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let commands = w.drain_commands();
    let batch = batch_of(&commands);
    assert_eq!(
        commands,
        [
            Cmd::AppendHistory {
                query: "txt".into()
            },
            Cmd::StoreHistory {
                entries: vec!["txt".into()]
            },
            Cmd::CheckPathsExist {
                batch,
                paths: vec!["/data/a.txt".into()]
            }
        ]
    );
    // Open does not wait, as the Preview pane's Open button does not: a gone file fails in the host.
    assert!(item(&w, Action::Open).enabled);
    let i = item(&w, Action::OpenFolder);
    assert!(!i.enabled);
    assert_eq!(i.disabled_reason.unwrap().id, "action-checking-path");
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Exists);
    assert!(item(&w, Action::Open).enabled);
    assert!(item(&w, Action::OpenFolder).enabled);
    assert!(item(&w, Action::OpenWith).enabled);
}

/// A double-click is a click, then Open at once: the existence check the click began has no
/// answer yet, and the Hit opens all the same.
#[test]
fn open_right_after_a_click_opens_while_the_path_is_being_checked() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::Open));
    let cmds = w.drain_commands();
    assert!(
        cmds.iter().any(|c| matches!(c, Cmd::Open { targets } if targets.iter().map(|t| t.path.as_str()).eq(["/data/a.txt"]))),
        "{cmds:?}"
    );
}

#[test]
fn a_missing_local_path_disables_file_actions_with_a_reason() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Missing)]);
    let i = item(&w, Action::Open);
    assert!(!i.enabled);
    let reason = i.disabled_reason.unwrap();
    assert_eq!(reason.id, "action-disabled-path-missing");
    assert_eq!(text_arg(&reason, "path").as_deref(), Some("/data/a.txt"));
    assert!(item(&w, Action::CopyPath).enabled);
}

#[test]
fn remapped_remote_hit_checks_the_remapped_path() {
    let mut w = window_with(
        Platform::default(),
        vec![RemapRule::new("/data", "/mnt/nas")],
    );
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    let commands = w.drain_commands();
    let batch = batch_of(&commands);
    assert_eq!(
        commands,
        [
            Cmd::AppendHistory {
                query: "txt".into()
            },
            Cmd::StoreHistory {
                entries: vec!["txt".into()]
            },
            Cmd::CheckPathsExist {
                batch,
                paths: vec!["/mnt/nas/a.txt".into()]
            }
        ]
    );
    answer_batch(&mut w, batch, "/mnt/nas/a.txt", PathState::Exists);
    assert!(item(&w, Action::Open).enabled);
}

#[test]
fn file_actions_need_every_selected_hit_to_be_reachable() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Exists)]);
    let i = item(&w, Action::Open);
    assert!(!i.enabled);
    assert_eq!(i.disabled_reason.unwrap().id, "action-disabled-no-remap");
}

#[test]
fn open_emits_a_command_for_every_selected_hit_with_remapped_paths() {
    let mut w = window_with(
        Platform::default(),
        vec![RemapRule::new("/data", "/mnt/nas")],
    );
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    reply(
        &mut w,
        vec![
            ("/data/a.txt".into(), PathState::Exists),
            ("/mnt/nas/b.txt".into(), PathState::Exists),
        ],
    );
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::Open));
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 1);
    let Cmd::Open { targets } = &cmds[0] else {
        panic!("{cmds:?}")
    };
    let mut got: Vec<(&str, &str)> = targets
        .iter()
        .map(|t: &ActionTarget| (t.source.as_str(), t.path.as_str()))
        .collect();
    got.sort();
    assert_eq!(got, [("home", "/data/a.txt"), ("m@a", "/mnt/nas/b.txt")]);
    let remote = targets.iter().find(|t| t.source.as_str() == "m@a").unwrap();
    assert_eq!(remote.published_path, "/data/b.txt");
    assert_eq!(remote.server.as_deref(), Some("a.test"));
}

#[test]
fn invoking_a_disabled_action_does_nothing() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::OpenFolder));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn copy_path_copies_remapped_paths_of_every_selected_hit() {
    let mut w = window_with(
        Platform::default(),
        vec![RemapRule::new("/data", "/mnt/nas")],
    );
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyPath));
    let order: Vec<String> = w
        .view()
        .rows
        .iter()
        .filter(|r| r.selected)
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(order.len(), 2);
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyToClipboard {
            text: order.join("\n")
        }]
    );
    assert!(order.contains(&"/mnt/nas/b.txt".to_string()));
    assert!(order.contains(&"/data/a.txt".to_string()));
}

#[test]
fn download_is_disabled_with_a_reason_without_the_content_permission() {
    let mut w = window_with(
        Platform {
            web: true,
            content_permission: false,
            ..Platform::default()
        },
        vec![],
    );
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    let i = item(&w, Action::Download);
    assert!(!i.enabled);
    assert_eq!(
        i.disabled_reason.unwrap().id,
        "action-disabled-no-content-permission"
    );
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::Download));
    assert!(w.drain_commands().is_empty());
    assert!(item(&w, Action::CopyPath).enabled);
    assert!(item(&w, Action::CopyLink).enabled);
}

#[test]
fn a_content_permission_change_enables_or_disables_download_for_the_selection_and_the_open_menu() {
    let mut w = window_with(
        Platform {
            web: true,
            content_permission: false,
            ..Platform::default()
        },
        vec![],
    );
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.send(Ev::ContextMenuRequested {
        hit: key("m@a", "/data/a.txt"),
    });
    assert!(!item(&w, Action::Download).enabled);
    w.send(Ev::ContentPermissionChanged(true));
    let v = w.view();
    assert!(v.context_menu_open);
    assert!(item(&w, Action::Download).enabled);
    assert_eq!(v.context_menu, v.actions);
    assert!(
        v.context_menu
            .iter()
            .any(|i| i.action == Action::Download && i.enabled)
    );
    assert_eq!(w.view().selection.count, 1);
    w.send(Ev::ContentPermissionChanged(false));
    let download = item(&w, Action::Download);
    assert!(!download.enabled);
    assert_eq!(
        download.disabled_reason.unwrap().id,
        "action-disabled-no-content-permission"
    );
    assert!(
        w.view()
            .context_menu
            .iter()
            .any(|i| i.action == Action::Download && !i.enabled)
    );
}

#[test]
fn download_and_link_emit_commands_with_permission() {
    let mut w = window_with(
        Platform {
            web: true,
            content_permission: true,
            ..Platform::default()
        },
        vec![],
    );
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    assert!(item(&w, Action::Download).enabled);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::Download));
    let cmds = w.drain_commands();
    assert!(
        matches!(&cmds[0], Cmd::Download { targets } if targets.len() == 1
        && targets[0].published_path == "/data/a.txt")
    );
    w.send(Ev::ActionInvoked(Action::CopyLink));
    let cmds = w.drain_commands();
    assert!(matches!(&cmds[0], Cmd::CopyLink { targets } if targets.len() == 1));
}

#[test]
fn context_menu_matches_the_action_bar_and_selects_an_unselected_hit() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    // Right-click inside the selection keeps it.
    w.send(Ev::ContextMenuRequested {
        hit: key("home", "/data/a.txt"),
    });
    let v = w.view();
    assert_eq!(v.context_menu, v.actions);
    // Right-click outside the selection selects that Hit alone.
    w.send(Ev::ContextMenuRequested {
        hit: key("home", "/data/c.txt"),
    });
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/c.txt".to_string())]
    );
    let v = w.view();
    assert_eq!(v.context_menu, v.actions);
}

/// The (batch, paths) of every check the window asked for since the last drain.
fn asked(w: &mut SearchWindow) -> Vec<(u64, Vec<String>)> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::CheckPathsExist { batch, paths } => Some((batch, paths)),
            _ => None,
        })
        .collect()
}

fn checks(w: &mut SearchWindow) -> Vec<Vec<String>> {
    asked(w).into_iter().map(|(_, paths)| paths).collect()
}

/// The batch of the last check among `commands`.
fn batch_of(commands: &[Cmd]) -> u64 {
    commands
        .iter()
        .rev()
        .find_map(|c| match c {
            Cmd::CheckPathsExist { batch, .. } => Some(*batch),
            _ => None,
        })
        .expect("a CheckPathsExist command")
}

/// Answers the last check the window asked for, as the host would.
fn reply(w: &mut SearchWindow, results: Vec<(String, PathState)>) {
    let batch = batch_of(&w.drain_commands());
    w.send(Ev::PathsChecked { batch, results });
}

fn answer(w: &mut SearchWindow, source: &str, hits_query: &str, generation: u64) {
    w.send(Ev::LocalHitsReceived {
        generation,
        source: SourceId::new(source),
        hits: tree().search(&Query::parse(hits_query).unwrap()),
        capped: false,
    });
}

fn settle_server(w: &mut SearchWindow, generation: u64, query: &str) {
    w.send(Ev::ServerPauseElapsed { generation });
    let hits = tree().search(&Query::parse(query).unwrap());
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation,
        source: SourceId::new("m@a"),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation,
        source: SourceId::new("m@a"),
    });
}

#[test]
fn a_new_query_drops_selected_hits_that_are_replaced_and_they_stay_unselected() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    w.send(Ev::QueryChanged("c.txt".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    settle_server(&mut w, 2, "c.txt");
    answer(&mut w, "home", "c.txt", 2);
    let v = w.view();
    assert_eq!(v.selection.count, 0);
    assert!(v.selection_status.is_none());
    assert!(v.actions.is_empty());
    // The old Hit comes back with the old Query: still not selected.
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 3 });
    settle_server(&mut w, 3, "txt");
    answer(&mut w, "home", "txt", 3);
    assert!(selected_paths(&w).is_empty());
    assert!(w.view().actions.is_empty());
}

#[test]
fn unchecking_a_source_drops_its_selected_hits() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.send(Ev::SourceToggled {
        source: SourceId::new("m@a"),
        checked: false,
    });
    assert_eq!(w.view().selection.count, 0);
    assert!(w.view().actions.is_empty());
}

#[test]
fn a_dropped_anchor_does_not_anchor_a_range() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.send(Ev::SourceToggled {
        source: SourceId::new("m@a"),
        checked: false,
    });
    click(&mut w, "home", "/data/b.txt", ClickModifier::Range);
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/b.txt".to_string())]
    );
}

#[test]
fn checks_are_batched_in_one_command() {
    let mut w = window();
    w.send(Ev::SelectAll);
    let batches = checks(&mut w);
    assert_eq!(batches.len(), 1);
    // Only the local Hits are reachable; the Server has no Remap rule.
    let mut paths = batches[0].clone();
    paths.sort();
    assert_eq!(
        paths,
        [
            "/data/a.txt",
            "/data/b.txt",
            "/data/c.txt",
            "/data/docs.txt"
        ]
    );
}

#[test]
fn a_new_searchs_results_clear_confirmed_paths_and_check_again() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Exists)]);
    w.drain_commands();
    assert!(item(&w, Action::Open).enabled);
    w.send(Ev::QueryChanged("a.txt".into()));
    assert!(checks(&mut w).is_empty());
    w.send(Ev::DebounceElapsed { generation: 2 });
    answer(&mut w, "home", "a.txt", 2);
    assert!(!item(&w, Action::OpenFolder).enabled);
    assert_eq!(checks(&mut w), [vec!["/data/a.txt".to_string()]]);
}

#[test]
fn changing_the_selection_forgets_paths_no_longer_selected() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Exists)]);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Plain);
    w.drain_commands();
    // a.txt was forgotten: selecting it again asks again.
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    assert_eq!(checks(&mut w), [vec!["/data/a.txt".to_string()]]);
}

#[test]
fn a_still_requested_path_is_asked_again_on_the_next_selection_event() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    assert_eq!(checks(&mut w).len(), 1);
    // No answer yet; an unrelated event does not ask again.
    w.send(Ev::CursorMoved(0));
    assert!(checks(&mut w).is_empty());
    click(&mut w, "home", "/data/a.txt", ClickModifier::Toggle);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Toggle);
    assert!(!checks(&mut w).is_empty());
}

#[test]
fn an_unreachable_path_disables_file_actions_with_its_own_reason() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Unreachable)]);
    let i = item(&w, Action::Open);
    assert!(!i.enabled);
    let reason = i.disabled_reason.unwrap();
    assert_eq!(reason.id, "action-disabled-path-unreachable");
    assert_eq!(text_arg(&reason, "path").as_deref(), Some("/data/a.txt"));
}

#[test]
fn a_late_answer_for_a_deselected_path_is_ignored_and_reselecting_checks_again() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let batch = batch_of(&w.drain_commands());
    click(&mut w, "home", "/data/b.txt", ClickModifier::Plain);
    w.drain_commands();
    // a.txt is no longer selected; the host's answer arrives late.
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Exists);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    assert_eq!(checks(&mut w), [vec!["/data/a.txt".to_string()]]);
    assert!(!item(&w, Action::OpenFolder).enabled);
}

#[test]
fn typing_alone_does_not_check_the_selection_again() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::QueryChanged("txt ".into()));
    assert!(checks(&mut w).is_empty());
}

#[test]
fn a_chip_edit_checks_once_when_the_new_results_arrive() {
    use locate64_core::search_window::Chip;
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Exists)]);
    w.drain_commands();
    w.send(Ev::ChipSet {
        chip: Chip::Ext,
        value: "txt".into(),
    });
    assert!(checks(&mut w).is_empty());
    w.send(Ev::DebounceElapsed { generation: 2 });
    answer(&mut w, "home", "txt", 2);
    assert_eq!(checks(&mut w), [vec!["/data/a.txt".to_string()]]);
}

#[test]
fn a_requested_path_the_host_left_out_is_unreachable_not_stuck_checking() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
    reply(&mut w, vec![("/data/a.txt".into(), PathState::Exists)]);
    let reason = item(&w, Action::Open).disabled_reason.unwrap();
    assert_eq!(reason.id, "action-disabled-path-unreachable");
    assert_eq!(text_arg(&reason, "path").as_deref(), Some("/data/b.txt"));
}

#[test]
fn selection_survives_a_capped_re_sort_across_two_sources() {
    let mut w = window();
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: tree().search(&Query::parse("txt").unwrap()),
        capped: true,
    });
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    w.drain_commands();
    w.send(Ev::ColumnClicked(
        locate64_core::search_window::Column::Size,
    ));
    let cmds = w.drain_commands();
    for c in cmds {
        match c {
            Cmd::RunLocalSearch { generation, .. } => answer(&mut w, "home", "txt", generation),
            Cmd::StartServerSearch { generation, .. } => {
                // The Server answers later than the local Source.
                assert_eq!(w.view().selection.count, 1);
                w.send(Ev::ServerPageReceived {
                    generation,
                    source: SourceId::new("m@a"),
                    offset: 0,
                    hits: tree().search(&Query::parse("txt").unwrap()),
                    total: 5,
                    capped: false,
                });
                w.send(Ev::ServerSearchFinished {
                    generation,
                    source: SourceId::new("m@a"),
                });
            }
            _ => {}
        }
    }
    assert_eq!(w.view().selection.count, 2);
}

#[test]
fn selection_survives_a_paged_server_refresh() {
    let mut w = window();
    let page = |q: &str| tree().search(&Query::parse(q).unwrap());
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 5,
        hits: page("b.txt"),
        total: 6,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Plain);
    w.send(Ev::IndexUpdated {
        source: SourceId::new("m@a"),
    });
    let started = w
        .drain_commands()
        .into_iter()
        .any(|c| matches!(c, Cmd::StartServerSearch { .. }));
    assert!(started);
    // Page one replaces the Hits; the selected Hit is on a later page.
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 0,
        hits: page("a.txt"),
        total: 2,
        capped: false,
    });
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("m@a"),
        offset: 1,
        hits: page("b.txt"),
        total: 2,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    assert_eq!(
        selected_paths(&w),
        [("m@a".to_string(), "/data/b.txt".to_string())]
    );
}

#[test]
fn selection_survives_the_synced_fallback() {
    let mut w = window();
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    w.send(Ev::LastSyncedChanged {
        source: SourceId::new("m@a"),
        age_secs: Some(60),
    });
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Plain);
    w.send(Ev::IndexUpdated {
        source: SourceId::new("m@a"),
    });
    w.drain_commands();
    w.send(Ev::ServerSearchFailed {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    // The Synced index answers.
    answer(&mut w, "m@a", "txt", 1);
    assert_eq!(
        selected_paths(&w),
        [("m@a".to_string(), "/data/b.txt".to_string())]
    );
}

#[test]
fn a_folder_and_a_file_inside_it_each_count_at_their_own_size() {
    let index = index_of([
        dir("/data", 1),
        dir("/data/pics", 1),
        file("/data/pics/pic-a", 7, 1),
        file("/data/pics/pic-b", 1000, 1),
    ]);
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("pic".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: index.search(&Query::parse("pic").unwrap()),
        capped: false,
    });
    click(&mut w, "home", "/data/pics", ClickModifier::Plain);
    click(&mut w, "home", "/data/pics/pic-a", ClickModifier::Toggle);
    let v = w.view();
    assert_eq!(v.selection.count, 2);
    assert_eq!(v.selection.total_size, 1007 + 7);
}

#[test]
fn same_named_folders_of_two_sources_keep_their_own_folder_sizes() {
    let a = index_of([dir("/d", 1), dir("/d/pics", 1), file("/d/pics/x", 10, 1)]);
    let b = index_of([dir("/d", 1), dir("/d/pics", 1), file("/d/pics/y", 500, 1)]);
    let mut w = SearchWindow::new(
        vec![Source::local("a"), Source::local("b")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("pics".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    for (id, idx) in [("a", &a), ("b", &b)] {
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: SourceId::new(id),
            hits: idx.search(&Query::parse("pics").unwrap()),
            capped: false,
        });
    }
    let v = w.view();
    let mut got: Vec<_> = v
        .rows
        .iter()
        .map(|r| (r.source.as_str().to_string(), r.hit.folder_size()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        [("a".to_string(), Some(10)), ("b".to_string(), Some(500))]
    );
    click(&mut w, "a", "/d/pics", ClickModifier::Plain);
    click(&mut w, "b", "/d/pics", ClickModifier::Toggle);
    assert_eq!(w.view().selection.total_size, 510);
}

/// Selects a.txt and returns the batch of its existence check.
fn select_local_a(w: &mut SearchWindow) -> u64 {
    click(w, "home", "/data/a.txt", ClickModifier::Plain);
    batch_of(&w.drain_commands())
}

fn answer_batch(w: &mut SearchWindow, batch: u64, path: &str, state: PathState) {
    w.send(Ev::PathsChecked {
        batch,
        results: vec![(path.into(), state)],
    });
}

#[test]
fn copy_as_file_is_a_native_action_enabled_like_the_file_actions() {
    let mut w = window();
    let batch = select_local_a(&mut w);
    let i = item(&w, Action::CopyAsFile);
    assert!(!i.enabled);
    assert_eq!(i.disabled_reason.unwrap().id, "action-checking-path");
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Exists);
    assert!(item(&w, Action::CopyAsFile).enabled);
    w.send(Ev::ActionInvoked(Action::CopyAsFile));
    assert_eq!(
        w.drain_commands(),
        [Cmd::CopyAsFile {
            targets: vec![ActionTarget {
                source: SourceId::new("home"),
                published_path: "/data/a.txt".into(),
                server: None,
                path: "/data/a.txt".into(),
            }]
        }]
    );
}

#[test]
fn copy_as_file_is_disabled_for_unmapped_and_missing_paths() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    let i = item(&w, Action::CopyAsFile);
    assert_eq!(i.disabled_reason.unwrap().id, "action-disabled-no-remap");
    w.send(Ev::ActionInvoked(Action::CopyAsFile));
    assert!(w.drain_commands().is_empty());

    let batch = select_local_a(&mut w);
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Missing);
    let i = item(&w, Action::CopyAsFile);
    assert_eq!(
        i.disabled_reason.unwrap().id,
        "action-disabled-path-missing"
    );
    w.send(Ev::ActionInvoked(Action::CopyAsFile));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn dragging_out_asks_the_host_to_drag_the_selection_when_every_path_exists() {
    let mut w = window();
    let batch = select_local_a(&mut w);
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Exists);
    w.send(Ev::DragOutStarted);
    let cmds = w.drain_commands();
    assert!(matches!(
        &cmds[..],
        [Cmd::DragOut { targets }] if targets.len() == 1 && targets[0].path == "/data/a.txt"
    ));
}

#[test]
fn dragging_out_does_nothing_for_unmapped_missing_or_unchecked_paths() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::DragOutStarted);
    assert!(w.drain_commands().is_empty());

    let batch = select_local_a(&mut w);
    w.send(Ev::DragOutStarted); // not checked yet
    assert!(w.drain_commands().is_empty());
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Missing);
    w.send(Ev::DragOutStarted);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn copy_as_file_is_disabled_when_the_host_cannot_copy_files() {
    let mut w = window_with(
        Platform {
            can_copy_files: false,
            ..native_platform()
        },
        vec![],
    );
    let batch = select_local_a(&mut w);
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Exists);
    let i = item(&w, Action::CopyAsFile);
    assert!(!i.enabled);
    assert_eq!(i.disabled_reason.unwrap().id, "action-disabled-unsupported");
    w.send(Ev::ActionInvoked(Action::CopyAsFile));
    assert!(w.drain_commands().is_empty());
    // Dragging only needs its own capability.
    w.send(Ev::DragOutStarted);
    assert!(matches!(&w.drain_commands()[..], [Cmd::DragOut { .. }]));
}

#[test]
fn dragging_out_does_nothing_when_the_host_cannot_drag() {
    let mut w = window_with(
        Platform {
            can_drag_out: false,
            ..native_platform()
        },
        vec![],
    );
    let batch = select_local_a(&mut w);
    answer_batch(&mut w, batch, "/data/a.txt", PathState::Exists);
    w.send(Ev::DragOutStarted);
    assert!(w.drain_commands().is_empty());
    assert!(item(&w, Action::CopyAsFile).enabled);
}

#[test]
fn the_preview_open_button_opens_the_focused_hit_not_the_selection() {
    let mut w = window();
    w.send(Ev::PreviewToggled);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
    // b stays focused (and so previewed) but leaves the selection
    click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
    assert_eq!(
        selected_paths(&w),
        [("home".to_string(), "/data/a.txt".to_string())]
    );
    assert_eq!(
        w.view()
            .preview_target
            .map(|r| r.hit.published_path().to_string()),
        Some("/data/b.txt".to_string())
    );
    w.drain_commands();
    w.send(Ev::PreviewOpenRequested);
    let cmds = w.drain_commands();
    let [Cmd::Open { targets }] = cmds.as_slice() else {
        panic!("{cmds:?}")
    };
    assert_eq!(
        targets
            .iter()
            .map(|t| (t.source.as_str(), t.path.as_str()))
            .collect::<Vec<_>>(),
        [("home", "/data/b.txt")]
    );
}

#[test]
fn the_preview_open_button_does_nothing_for_a_server_hit_without_a_remap() {
    let mut w = window();
    w.send(Ev::PreviewToggled);
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::PreviewOpenRequested);
    assert_eq!(w.drain_commands(), []);
}

#[test]
fn rows_say_whether_a_server_hit_was_remapped_even_by_an_identity_rule() {
    use locate64_core::search_window::SourceKind;
    let kinds = |w: &SearchWindow| {
        w.view()
            .rows
            .iter()
            .map(|r| (r.source.as_str().to_string(), r.source_kind, r.remapped))
            .collect::<Vec<_>>()
    };
    let plain = kinds(&window());
    assert!(plain.iter().all(|(s, k, remapped)| match s.as_str() {
        "home" => *k == SourceKind::Local && !remapped,
        _ => *k == SourceKind::Server && !remapped,
    }));
    let identity = kinds(&window_with(
        native_platform(),
        vec![RemapRule::new("/data", "/data")],
    ));
    assert!(
        identity
            .iter()
            .any(|(s, _, remapped)| s == "m@a" && *remapped)
    );
    assert!(
        identity
            .iter()
            .all(|(s, _, remapped)| s != "home" || !remapped)
    );
}

fn shell_platform() -> Platform {
    Platform {
        can_shell_menu: true,
        ..native_platform()
    }
}

fn context_item(
    w: &SearchWindow,
    action: Action,
) -> Option<locate64_core::search_window::ActionItem> {
    w.view()
        .context_menu
        .into_iter()
        .find(|i| i.action == action)
}

fn checked_window(platform: Platform, paths: &[&str]) -> SearchWindow {
    let mut w = window_with(platform, vec![]);
    for (i, p) in paths.iter().enumerate() {
        let modifier = if i == 0 {
            ClickModifier::Plain
        } else {
            ClickModifier::Toggle
        };
        click(&mut w, "home", p, modifier);
    }
    reply(
        &mut w,
        paths
            .iter()
            .map(|p| (p.to_string(), PathState::Exists))
            .collect(),
    );
    w.drain_commands();
    w
}

#[test]
fn the_explorer_menu_is_a_context_menu_item_only_where_the_host_has_one() {
    let w = checked_window(native_platform(), &["/data/a.txt"]);
    assert!(context_item(&w, Action::ExplorerMenu).is_none());
    let w = checked_window(shell_platform(), &["/data/a.txt"]);
    assert!(context_item(&w, Action::ExplorerMenu).unwrap().enabled);
    // Never on the Action bar.
    assert!(
        w.view()
            .actions
            .iter()
            .all(|i| i.action != Action::ExplorerMenu)
    );
}

#[test]
fn choosing_the_explorer_menu_asks_the_host_to_show_it_for_the_selected_paths() {
    let mut w = checked_window(shell_platform(), &["/data/a.txt", "/data/b.txt"]);
    w.send(Ev::ContextMenuRequested {
        hit: key("home", "/data/a.txt"),
    });
    w.send(Ev::ActionInvoked(Action::ExplorerMenu));
    let [Cmd::ShellMenu { targets, extended }] = &w.drain_commands()[..] else {
        panic!("one ShellMenu command");
    };
    let paths: Vec<_> = targets.iter().map(|t| t.path.as_str()).collect();
    assert_eq!(paths, ["/data/a.txt", "/data/b.txt"]);
    assert!(!extended);
    assert!(!w.view().context_menu_open);
}

/// A local Hit in /data and a Server Hit remapped to /mnt/nas, both selected and present.
fn spanning_window() -> SearchWindow {
    let mut w = window_with(shell_platform(), vec![RemapRule::new("/data", "/mnt/nas")]);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Toggle);
    reply(
        &mut w,
        vec![
            ("/data/a.txt".into(), PathState::Exists),
            ("/mnt/nas/a.txt".into(), PathState::Exists),
        ],
    );
    w.drain_commands();
    w
}

#[test]
fn the_explorer_menu_is_disabled_when_the_selection_spans_folders() {
    let w = spanning_window();
    let i = context_item(&w, Action::ExplorerMenu).unwrap();
    assert!(!i.enabled);
    assert_eq!(
        i.disabled_reason.unwrap().id,
        "action-disabled-several-folders"
    );
}

#[test]
fn a_disabled_explorer_menu_is_not_shown_by_the_shift_request() {
    let mut w = spanning_window();
    w.send(Ev::ExplorerMenuRequested {
        hit: key("home", "/data/a.txt"),
    });
    // Falls back to our own menu.
    assert!(w.drain_commands().is_empty());
    assert!(w.view().context_menu_open);
}

fn shell_menus(commands: &[Cmd]) -> Vec<(&Vec<ActionTarget>, bool)> {
    commands
        .iter()
        .filter_map(|c| match c {
            Cmd::ShellMenu { targets, extended } => Some((targets, *extended)),
            _ => None,
        })
        .collect()
}

/// Shift+right-click on b.txt while a.txt is selected: b.txt is now being checked.
/// Returns the window and the batch of that check.
fn pending_shift_request() -> (SearchWindow, u64) {
    let mut w = checked_window(shell_platform(), &["/data/a.txt"]);
    w.send(Ev::ExplorerMenuRequested {
        hit: key("home", "/data/b.txt"),
    });
    let batch = batch_of(&w.drain_commands());
    (w, batch)
}

#[test]
fn shift_right_click_on_a_hit_still_being_checked_waits_for_the_check() {
    let (mut w, _) = pending_shift_request();
    // Checking can block on a dead share: no OS menu, and none of ours either, yet.
    assert!(shell_menus(&w.drain_commands()).is_empty());
    assert!(!w.view().context_menu_open);
}

#[test]
fn the_pending_shift_request_shows_the_os_menu_once_every_path_exists() {
    let (mut w, batch) = pending_shift_request();
    w.drain_commands();
    answer_batch(&mut w, batch, "/data/b.txt", PathState::Exists);
    let commands = w.drain_commands();
    let [(targets, extended)] = shell_menus(&commands)[..] else {
        panic!("one ShellMenu command in {commands:?}");
    };
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].path, "/data/b.txt");
    assert!(extended);
    assert!(!w.view().context_menu_open);
}

#[test]
fn the_pending_shift_request_falls_back_to_our_menu_when_a_path_is_missing() {
    let (mut w, batch) = pending_shift_request();
    w.drain_commands();
    answer_batch(&mut w, batch, "/data/b.txt", PathState::Missing);
    assert!(shell_menus(&w.drain_commands()).is_empty());
    assert!(w.view().context_menu_open);
}

fn exists_b(batch: u64) -> Ev {
    Ev::PathsChecked {
        batch,
        results: vec![("/data/b.txt".into(), PathState::Exists)],
    }
}

#[test]
fn focus_and_background_events_keep_the_pending_shift_request() {
    let (mut w, batch) = pending_shift_request();
    w.drain_commands();
    w.send(Ev::FocusChanged(
        locate64_core::search_window::Focus::Results,
    ));
    w.send(Ev::SourceHealthChanged {
        source: SourceId::new("home"),
        health: locate64_core::search_window::SourceHealth::Reachable,
    });
    w.send(exists_b(batch));
    assert_eq!(shell_menus(&w.drain_commands()).len(), 1);
}

#[test]
fn an_unrelated_paths_checked_keeps_the_pending_shift_request() {
    let (mut w, batch) = pending_shift_request();
    w.drain_commands();
    answer_batch(&mut w, batch + 1, "/data/elsewhere.txt", PathState::Exists);
    assert!(shell_menus(&w.drain_commands()).is_empty());
    w.send(exists_b(batch));
    assert_eq!(shell_menus(&w.drain_commands()).len(), 1);
}

#[test]
fn a_click_drops_the_pending_shift_request() {
    let (mut w, batch) = pending_shift_request();
    w.drain_commands();
    click(&mut w, "home", "/data/c.txt", ClickModifier::Plain);
    let c_batch = batch_of(&w.drain_commands());
    w.send(exists_b(batch));
    answer_batch(&mut w, c_batch, "/data/c.txt", PathState::Exists);
    assert!(shell_menus(&w.drain_commands()).is_empty());
    assert!(!w.view().context_menu_open);
}

#[test]
fn a_query_change_drops_the_pending_shift_request() {
    let (mut w, batch) = pending_shift_request();
    w.drain_commands();
    w.send(Ev::QueryChanged("b".into()));
    w.send(exists_b(batch));
    assert!(shell_menus(&w.drain_commands()).is_empty());
}

#[test]
fn shift_right_click_on_a_checked_selected_hit_shows_the_os_menu_at_once() {
    let mut w = checked_window(shell_platform(), &["/data/a.txt"]);
    w.send(Ev::ExplorerMenuRequested {
        hit: key("home", "/data/a.txt"),
    });
    let commands = w.drain_commands();
    let [(targets, extended)] = shell_menus(&commands)[..] else {
        panic!("one ShellMenu command in {commands:?}");
    };
    assert_eq!(targets[0].path, "/data/a.txt");
    assert!(extended);
    assert!(!w.view().context_menu_open);
}

#[test]
fn the_explorer_menu_request_does_nothing_without_a_host_menu() {
    let mut w = checked_window(native_platform(), &["/data/a.txt"]);
    w.send(Ev::ExplorerMenuRequested {
        hit: key("home", "/data/a.txt"),
    });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().context_menu_open);
}

fn answer_all(batch: u64, paths: &[String], state: PathState) -> Ev {
    Ev::PathsChecked {
        batch,
        results: paths.iter().map(|p| (p.clone(), state)).collect(),
    }
}

#[test]
fn answers_to_checks_still_out_when_the_selection_is_extended_quickly_leave_every_path_existing() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let first = asked(&mut w);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
    let second = asked(&mut w);
    click(&mut w, "home", "/data/c.txt", ClickModifier::Toggle);
    let third = asked(&mut w);
    assert_eq!(first.len() + second.len() + third.len(), 3);
    // The answers come in the order asked, each for its own batch.
    for (batch, paths) in first.iter().chain(&second).chain(&third) {
        w.send(answer_all(*batch, paths, PathState::Exists));
    }
    for action in [Action::Open, Action::OpenFolder, Action::OpenWith] {
        let i = item(&w, action);
        assert!(i.enabled, "{action:?}: {:?}", i.disabled_reason);
    }
}

#[test]
fn a_late_older_answer_does_not_close_the_newer_batch() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let (old, old_paths) = asked(&mut w).remove(0);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
    let (new, new_paths) = asked(&mut w).remove(0);
    assert_ne!(old, new);
    // Only the newer batch holds b.txt; the older answer arrives first.
    w.send(answer_all(old, &old_paths, PathState::Exists));
    let reason = item(&w, Action::OpenFolder).disabled_reason.unwrap();
    assert_eq!(reason.id, "action-checking-path");
    w.send(answer_all(new, &new_paths, PathState::Exists));
    assert!(item(&w, Action::Open).enabled);
}

#[test]
fn a_path_deselected_and_selected_again_while_its_check_is_out_is_not_closed_by_the_older_answer() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let (old, old_paths) = asked(&mut w).remove(0);
    click(&mut w, "home", "/data/b.txt", ClickModifier::Plain);
    asked(&mut w);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    let (new, new_paths) = asked(&mut w).remove(0);
    assert_eq!(new_paths, ["/data/a.txt"]);
    w.send(answer_all(old, &old_paths, PathState::Exists));
    // Still waiting for its own answer.
    let i = item(&w, Action::OpenFolder);
    assert_eq!(i.disabled_reason.unwrap().id, "action-checking-path");
    w.send(answer_all(new, &new_paths, PathState::Exists));
    assert!(item(&w, Action::Open).enabled);
}

#[test]
fn an_answer_for_an_older_batch_leaves_the_paths_of_a_newer_batch_requested() {
    // The rules change adds a second check without forgetting the first.
    let mut w = window_with(native_platform(), vec![]);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    let (old, old_paths) = asked(&mut w).remove(0);
    assert_eq!(old_paths, ["/data/a.txt"]);
    w.send(Ev::RemapRulesChanged {
        server: "a.test".into(),
        rules: vec![RemapRule::new("/data", "/mnt/nas")],
    });
    let (new, new_paths) = asked(&mut w).remove(0);
    assert_ne!(old, new);
    assert_eq!(new_paths, ["/mnt/nas/b.txt"]);
    w.send(answer_all(old, &old_paths, PathState::Exists));
    let reason = item(&w, Action::OpenFolder).disabled_reason.unwrap();
    assert_eq!(reason.id, "action-checking-path");
    w.send(answer_all(new, &new_paths, PathState::Exists));
    let i = item(&w, Action::Open);
    assert!(i.enabled, "{:?}", i.disabled_reason);
}

#[test]
fn missing_and_unreachable_paths_are_asked_again_on_the_next_selection_event() {
    for state in [PathState::Missing, PathState::Unreachable] {
        let mut w = window();
        click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
        let (batch, paths) = asked(&mut w).remove(0);
        w.send(answer_all(batch, &paths, state));
        click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
        let again = asked(&mut w);
        assert_eq!(again.len(), 1, "{state:?}");
        assert_ne!(again[0].0, batch);
        let mut asked_paths = again[0].1.clone();
        asked_paths.sort();
        assert_eq!(asked_paths, ["/data/a.txt", "/data/b.txt"], "{state:?}");
    }
}

// ---- Copy link in the native window (web-ui-polish/08) ----

fn has_copy_link(w: &SearchWindow) -> bool {
    w.view()
        .actions
        .iter()
        .any(|i| i.action == Action::CopyLink && i.enabled)
}

#[test]
fn native_copy_link_is_offered_only_when_every_selected_hit_comes_from_a_server() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    assert!(!has_copy_link(&w), "a local Hit");
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    assert!(has_copy_link(&w), "a Server Hit");
    click(&mut w, "home", "/data/b.txt", ClickModifier::Toggle);
    assert_eq!(w.view().selection.count, 2);
    assert!(!has_copy_link(&w), "a Server Hit and a local one");
    click(&mut w, "m@a", "/data/c.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    assert!(has_copy_link(&w), "Server Hits only");
}

#[test]
fn native_copy_link_names_each_hit_by_its_server_database_and_published_path() {
    let mut w = window();
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyLink));
    let cmds = w.drain_commands();
    let [Cmd::CopyHitLinks { links }] = &cmds[..] else {
        panic!("{cmds:?}")
    };
    let seen: Vec<(&str, &str, &str)> = links
        .iter()
        .map(|l| {
            (
                l.server.as_str(),
                l.link.database(),
                l.link.published_path(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("a.test", "media", "/data/a.txt"),
            ("a.test", "media", "/data/b.txt")
        ]
    );
}

#[test]
fn native_copy_link_does_nothing_with_a_local_hit_selected() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyLink));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_server_sources_display_name_is_the_database_in_the_hit_link() {
    let mut w = SearchWindow::new(
        vec![Source::server("media@a.test", "a.test", "My Media")],
        native_platform(),
    );
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    let hits = tree().search(&Query::parse("txt").unwrap());
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation: 1,
        source: SourceId::new("media@a.test"),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    click(&mut w, "media@a.test", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::ActionInvoked(Action::CopyLink));
    let cmds = w.drain_commands();
    let [Cmd::CopyHitLinks { links }] = &cmds[..] else {
        panic!("{cmds:?}")
    };
    assert_eq!(links[0].link.database(), "My Media");
}

// ---- local Databases that come and go (native-ui-overhaul/12) ----

#[test]
fn a_removed_local_database_takes_its_hits_and_selection_and_says_so() {
    let mut w = window();
    w.send(Ev::PreviewToggled);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    assert!(w.view().preview_target.is_some());
    w.send(Ev::LocalDatabasesChanged {
        databases: Vec::new(),
    });
    let v = w.view();
    assert!(v.rows.iter().all(|r| r.source.as_str() != "home"));
    assert_eq!(v.selection.count, 0);
    assert!(v.preview_target.is_none());
    assert!(v.sidebar.rows.iter().all(|r| r.source.as_str() != "home"));
    let m = v.source_gone.expect("a status message");
    assert_eq!(m.id, "status-source-gone");
    assert_eq!(text_arg(&m, "name").as_deref(), Some("home"));
}

#[test]
fn a_database_that_comes_back_takes_the_warning_about_it_away() {
    let mut w = window();
    w.send(Ev::LocalDatabasesChanged {
        databases: Vec::new(),
    });
    let m = w.view().source_gone.expect("a status message");
    assert_eq!(text_arg(&m, "name").as_deref(), Some("home"));
    // back: the warning goes
    w.send(Ev::LocalDatabasesChanged {
        databases: vec!["home".into()],
    });
    assert!(w.view().source_gone.is_none());
    // two gone, one of them back: the warning is about the other
    w.send(Ev::LocalDatabasesChanged {
        databases: vec!["extra".into(), "home".into()],
    });
    w.send(Ev::LocalDatabasesChanged {
        databases: Vec::new(),
    });
    w.send(Ev::LocalDatabasesChanged {
        databases: vec!["home".into()],
    });
    let m = w.view().source_gone.expect("a status message");
    assert_eq!(text_arg(&m, "name").as_deref(), Some("extra"));
}

#[test]
fn a_new_local_database_joins_checked_and_is_searched_for_the_current_query() {
    let mut w = window();
    w.drain_commands();
    w.send(Ev::LocalDatabasesChanged {
        databases: vec!["home".into(), "extra".into()],
    });
    let row = w
        .view()
        .sidebar
        .rows
        .iter()
        .find(|r| r.source.as_str() == "extra")
        .cloned()
        .expect("in the sidebar");
    assert!(row.checked);
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::RunLocalSearch { source, .. } if source.as_str() == "extra"))
    );
    // its Hits merge in
    let hits = tree().search(&Query::parse("txt").unwrap());
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("extra"),
        hits,
        capped: false,
    });
    assert!(w.view().rows.iter().any(|r| r.source.as_str() == "extra"));
}

#[test]
fn local_databases_keep_their_state_and_servers_stay() {
    let mut w = window();
    w.send(Ev::SourceToggled {
        source: SourceId::new("home"),
        checked: false,
    });
    w.send(Ev::LocalDatabasesChanged {
        databases: vec!["docs".into(), "home".into()],
    });
    let ids: Vec<_> = w
        .view()
        .sidebar
        .rows
        .iter()
        .map(|r| (r.source.as_str().to_string(), r.checked))
        .collect();
    assert_eq!(
        ids,
        [
            ("docs".into(), true),
            ("home".into(), false),
            ("m@a".into(), true)
        ]
    );
}

#[test]
fn removing_a_local_database_keeps_selected_hits_of_other_sources() {
    let mut w = window();
    click(&mut w, "home", "/data/a.txt", ClickModifier::Plain);
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Toggle);
    assert_eq!(selected_paths(&w).len(), 2);
    w.send(Ev::LocalDatabasesChanged {
        databases: Vec::new(),
    });
    let kept = selected_paths(&w);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].0, "m@a");
    assert_eq!(w.view().selection.count, 1);
}

#[test]
fn several_removed_local_databases_are_named_together_with_their_count() {
    let mut w = window();
    w.send(Ev::LocalDatabasesChanged {
        databases: vec!["extra".into(), "home".into()],
    });
    w.send(Ev::LocalDatabasesChanged {
        databases: Vec::new(),
    });
    let m = w.view().source_gone.expect("a status message");
    assert_eq!(text_arg(&m, "name").as_deref(), Some("extra', 'home"));
    assert!(
        m.args
            .iter()
            .any(|(k, v)| *k == "count" && matches!(v, MessageArg::Number(2)))
    );
}

// Select all survives the Hits being replaced (native-ui-overhaul/19): it names Hits by index
// inside the window, but what the User sees is as at search-window/11, keyed by Hit.

fn selected_count(w: &SearchWindow) -> u64 {
    w.view().selection.count
}

/// The local Source's Index changed: it is searched again. The generation of that search.
fn reindex_home(w: &mut SearchWindow) -> u64 {
    w.send(Ev::IndexUpdated {
        source: SourceId::new("home"),
    });
    w.drain_commands()
        .into_iter()
        .find_map(|c| match c {
            Cmd::RunLocalSearch {
                generation, source, ..
            } if source.as_str() == "home" => Some(generation),
            _ => None,
        })
        .expect("the local Source is searched again")
}

/// The local Source's answer to its new search, with a Hit more than before when `more`.
fn answer_again(w: &mut SearchWindow, generation: u64, more: bool) {
    let mut entries = vec![
        dir("/data", 1),
        file("/data/a.txt", 100, 3),
        file("/data/b.txt", 20, 2),
        file("/data/c.txt", 3, 1),
        dir("/data/docs.txt", 1),
    ];
    if more {
        entries.push(file("/data/d.txt", 5, 1));
    }
    w.send(Ev::LocalHitsReceived {
        generation,
        source: SourceId::new("home"),
        hits: index_of(entries).search(&Query::parse("txt").unwrap()),
        capped: false,
    });
}

#[test]
fn select_all_survives_a_source_answering_again() {
    let mut w = window();
    w.send(Ev::SelectAll);
    assert_eq!(selected_count(&w), 8);
    let generation = reindex_home(&mut w);
    answer_again(&mut w, generation, false);
    assert_eq!(selected_count(&w), 8);
    assert!(w.view().rows.iter().all(|r| r.selected));
}

#[test]
fn select_all_survives_an_index_update_of_one_source_and_a_new_hit_is_not_selected() {
    let mut w = window();
    w.send(Ev::SelectAll);
    let generation = reindex_home(&mut w);
    answer_again(&mut w, generation, true);
    assert_eq!(w.view().rows.len(), 9);
    assert_eq!(selected_count(&w), 8);
    let new = ("home".to_string(), "/data/d.txt".to_string());
    assert!(!selected_paths(&w).contains(&new));
}

#[test]
fn select_all_keeps_one_sources_hits_while_another_sources_stream_starts() {
    let mut w = window();
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    w.send(Ev::SelectAll);
    w.send(Ev::IndexUpdated {
        source: SourceId::new("m@a"),
    });
    let generation = w
        .drain_commands()
        .into_iter()
        .find_map(|c| match c {
            Cmd::StartServerSearch { generation, .. } => Some(generation),
            _ => None,
        })
        .expect("the Server is searched again");
    w.send(Ev::StreamStarted {
        generation,
        source: SourceId::new("m@a"),
    });
    assert_eq!(selected_count(&w), 4);
    assert!(
        w.view()
            .rows
            .iter()
            .all(|r| r.selected && r.source.as_str() == "home")
    );
    // its Hits come again: selected as before
    w.send(Ev::StreamBatchReceived {
        generation,
        source: SourceId::new("m@a"),
        hits: tree().search(&Query::parse("txt").unwrap()),
    });
    assert_eq!(selected_count(&w), 8);
}

#[test]
fn select_all_then_unchecking_one_source_leaves_the_other_selected() {
    let mut w = window();
    w.send(Ev::SelectAll);
    w.send(Ev::SourceToggled {
        source: SourceId::new("m@a"),
        checked: false,
    });
    assert_eq!(selected_count(&w), 4);
    assert!(w.view().rows.iter().all(|r| r.selected));
    w.send(Ev::SourceToggled {
        source: SourceId::new("m@a"),
        checked: true,
    });
    assert_eq!(selected_count(&w), 4);
}

#[test]
fn select_all_then_a_refined_query_keeps_the_hits_that_still_match_selected() {
    let mut w = window();
    w.send(Ev::SelectAll);
    w.send(Ev::QueryChanged("a.txt".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    settle_server(&mut w, 2, "a.txt");
    answer(&mut w, "home", "a.txt", 2);
    let v = w.view();
    assert_eq!(v.rows.len(), 2);
    assert!(v.rows.iter().all(|r| r.selected));
    assert_eq!(v.selection.count, 2);
}

#[test]
fn a_hit_taken_out_after_select_all_stays_out_when_hits_are_replaced() {
    let mut w = window();
    w.send(Ev::SelectAll);
    click(&mut w, "home", "/data/a.txt", ClickModifier::Toggle);
    assert_eq!(selected_count(&w), 7);
    let generation = reindex_home(&mut w);
    answer_again(&mut w, generation, false);
    assert_eq!(selected_count(&w), 7);
    assert!(
        !selected_paths(&w).contains(&("home".to_string(), "/data/a.txt".to_string())),
        "the Hit that was taken out is selected again"
    );
    // and a later Ctrl+click puts it back
    click(&mut w, "home", "/data/a.txt", ClickModifier::Toggle);
    assert_eq!(selected_count(&w), 8);
}

#[test]
fn hits_clicked_after_select_all_are_not_the_only_ones_selected_once_hits_are_replaced() {
    let mut w = window();
    w.send(Ev::SelectAll);
    click(&mut w, "m@a", "/data/b.txt", ClickModifier::Toggle);
    let generation = reindex_home(&mut w);
    answer_again(&mut w, generation, true);
    assert_eq!(w.view().rows.len(), 9);
    assert_eq!(selected_count(&w), 7);
}

#[test]
fn a_selected_server_hit_that_arrives_again_in_a_batch_is_counted_and_checked() {
    let mut w = window_with(native_platform(), vec![RemapRule::new("/data", "/mnt/nas")]);
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("m@a"),
    });
    click(&mut w, "m@a", "/data/a.txt", ClickModifier::Plain);
    w.drain_commands();
    w.send(Ev::IndexUpdated {
        source: SourceId::new("m@a"),
    });
    let generation = w
        .drain_commands()
        .into_iter()
        .find_map(|c| match c {
            Cmd::StartServerSearch { generation, .. } => Some(generation),
            _ => None,
        })
        .expect("the Server is searched again");
    w.send(Ev::StreamStarted {
        generation,
        source: SourceId::new("m@a"),
    });
    assert_eq!(w.view_window().selection.count, 0);
    w.drain_commands();
    w.send(Ev::StreamBatchReceived {
        generation,
        source: SourceId::new("m@a"),
        hits: tree().search(&Query::parse("a.txt").unwrap()),
    });
    assert_eq!(w.view_window().selection.count, 1);
    // its path is asked about, so Open does not stay "checking"
    assert_eq!(checks(&mut w), [vec!["/mnt/nas/a.txt".to_string()]]);
}

#[test]
fn select_all_follows_its_sources_when_one_is_inserted_or_removed_before_them() {
    use locate64_core::search_window::ListedDatabase;
    let listed = |names: &[&str]| -> Vec<ListedDatabase> {
        names
            .iter()
            .map(|n| ListedDatabase {
                id: SourceId::new(*n),
                display_name: n.to_string(),
                marked_for_sync: false,
            })
            .collect()
    };
    let mut w = window();
    w.send(Ev::SelectAll);
    assert_eq!(selected_count(&w), 8);
    // a Database appears before "m@a" in the list: its Hits are still all selected
    w.send(Ev::ServerDatabasesChanged {
        server: "a.test".into(),
        guest: false,
        databases: listed(&["new", "m@a"]),
    });
    let ids: Vec<_> = w
        .view()
        .sidebar
        .rows
        .iter()
        .map(|r| r.source.as_str().to_string())
        .collect();
    assert_eq!(ids, ["home", "new", "m@a"]);
    let v = w.view();
    assert_eq!(v.selection.count, 8);
    assert!(v.rows.iter().all(|r| r.selected));
    // and goes again
    w.send(Ev::ServerDatabasesChanged {
        server: "a.test".into(),
        guest: false,
        databases: listed(&["m@a"]),
    });
    let v = w.view();
    assert_eq!(v.rows.len(), 8);
    assert_eq!(v.selection.count, 8);
    assert!(v.rows.iter().all(|r| r.selected));
}

#[test]
fn a_new_query_counts_as_a_search_begun_and_a_refresh_in_the_background_does_not() {
    let mut w = window();
    let at_first = w.view().searches_begun;
    // the Index changed: the same search runs again, the Hits shown stay where they are
    let generation = reindex_home(&mut w);
    answer_again(&mut w, generation, true);
    assert_eq!(w.view().searches_begun, at_first, "a refresh");
    // a new Query replaces the Hits
    w.send(Ev::QueryChanged("c.txt".into()));
    w.send(Ev::DebounceElapsed { generation: 2 });
    settle_server(&mut w, 2, "c.txt");
    answer(&mut w, "home", "c.txt", 2);
    assert!(w.view().searches_begun > at_first, "a new Query");
}
