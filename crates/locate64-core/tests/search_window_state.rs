//! The search window's Window state (window-state/03): the fragment the view
//! gives, and restoring it after a reload.
use crate::common::*;
use locate64_core::Query;
use locate64_core::search_window::{
    ClickModifier, Focus, HitKey, Platform, SearchWindow, Sheet, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceId, ViewMode, ViewSettings,
};

fn media() -> SourceId {
    SourceId::new("media")
}

fn window() -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![
            Source::server("media", "srv", "Media"),
            Source::server("docs", "srv", "Docs"),
        ],
        Platform {
            web: true,
            content_permission: true,
            ..Platform::default()
        },
    );
    w.send(Ev::Opened);
    w
}

fn phone_window() -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![
            Source::server("media", "srv", "Media"),
            Source::server("docs", "srv", "Docs"),
        ],
        Platform {
            web: true,
            phone: true,
            ..Platform::default()
        },
    );
    w.send(Ev::Opened);
    w
}

fn started(w: &mut SearchWindow) -> Vec<Cmd> {
    let mut cmds = w.drain_commands();
    let generation = cmds
        .iter()
        .find_map(|c| match c {
            Cmd::ScheduleDebounce { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("the Query was run");
    w.send(Ev::DebounceElapsed { generation });
    w.send(Ev::ServerPauseElapsed { generation });
    cmds.extend(w.drain_commands());
    cmds
}

fn generation_of(cmds: &[Cmd]) -> u64 {
    cmds.iter()
        .find_map(|c| match c {
            Cmd::StartServerSearch { generation, .. } => Some(*generation),
            _ => None,
        })
        .expect("a Server search")
}

fn answer(w: &mut SearchWindow, generation: u64, paths: &[&str]) {
    let hits =
        index_of(paths.iter().map(|p| file(p, 1, 1))).search(&Query::parse("regex:/").unwrap());
    let total = hits.len() as u64;
    w.send(Ev::ServerPageReceived {
        generation,
        source: media(),
        offset: 0,
        hits,
        total,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation,
        source: media(),
    });
}

fn restore(w: &mut SearchWindow, state: &str) -> Vec<Cmd> {
    w.send(Ev::WindowStateRestored {
        state: state.to_string(),
    });
    started(w)
}

fn checked(w: &SearchWindow) -> Vec<String> {
    w.view()
        .sidebar
        .rows
        .iter()
        .filter(|r| r.checked)
        .map(|r| r.source.as_str().to_string())
        .collect()
}

// ---- the view's window_state ----

#[test]
fn an_untouched_window_has_an_empty_window_state() {
    assert_eq!(window().view().window_state, "");
}

#[test]
fn the_window_state_follows_the_query_sources_and_view_settings() {
    let mut w = window();
    w.send(Ev::QueryChanged("a&b".to_string()));
    assert_eq!(w.view().window_state, "q=a%26b");
    w.send(Ev::SourceToggled {
        source: SourceId::new("docs"),
        checked: false,
    });
    assert_eq!(w.view().window_state, "q=a%26b&src=media");
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(w.view().window_state, "q=a%26b&src=media&view=list");
    w.send(Ev::PreviewToggled);
    assert_eq!(
        w.view().window_state,
        "q=a%26b&src=media&view=list&preview=1"
    );
}

#[test]
fn the_window_state_follows_the_focused_hit_and_the_viewer() {
    let mut w = window();
    w.send(Ev::QueryChanged("a".to_string()));
    let cmds = started(&mut w);
    answer(&mut w, generation_of(&cmds), &["/srv/a b.png"]);
    assert_eq!(w.view().window_state, "q=a");
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), "/srv/a b.png"),
        modifier: ClickModifier::Plain,
    });
    assert_eq!(w.view().window_state, "q=a&hit=media:/srv/a%20b.png");
    w.send(Ev::ViewerOpened);
    assert_eq!(
        w.view().window_state,
        "q=a&hit=media:/srv/a%20b.png&viewer=1"
    );
    w.send(Ev::ViewerClosed);
    assert_eq!(w.view().window_state, "q=a&hit=media:/srv/a%20b.png");
}

#[test]
fn viewer_one_is_not_written_beside_a_hit_the_viewer_cannot_show() {
    let mut w = window();
    w.send(Ev::QueryChanged("a".to_string()));
    let cmds = started(&mut w);
    answer(&mut w, generation_of(&cmds), &["/srv/a.png", "/srv/b.txt"]);
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), "/srv/a.png"),
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::ViewerOpened);
    assert_eq!(w.view().window_state, "q=a&hit=media:/srv/a.png&viewer=1");
    // the Viewer seeks past a Hit it cannot show
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), "/srv/b.txt"),
        modifier: ClickModifier::Plain,
    });
    assert_eq!(w.view().window_state, "q=a&hit=media:/srv/b.txt");
}

#[test]
fn viewer_one_of_a_restored_hit_is_not_paired_with_another_hit_the_user_clicked() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/later.png&viewer=1");
    let generation = generation_of(&cmds);
    // an answer without the awaited Hit, the search not finished yet
    let hits = index_of([file("/srv/other.txt", 1, 1)]).search(&Query::parse("regex:/").unwrap());
    w.send(Ev::ServerPageReceived {
        generation,
        source: media(),
        offset: 0,
        total: hits.len() as u64,
        hits,
        capped: false,
    });
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), "/srv/other.txt"),
        modifier: ClickModifier::Plain,
    });
    assert_eq!(
        w.view().window_state,
        "q=a&src=media&hit=media:/srv/other.txt"
    );
}

// ---- restoring ----

#[test]
fn restoring_checks_the_named_sources_and_runs_the_query() {
    let mut w = window();
    let cmds = restore(&mut w, "q=report&src=media");
    assert_eq!(checked(&w), ["media"]);
    assert_eq!(w.view().query, "report");
    let searched: Vec<_> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::StartServerSearch { source, query, .. } => Some((source.clone(), query.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(searched, [(media(), "report".to_string())]);
}

#[test]
fn restoring_adds_no_history_entry() {
    let mut w = window();
    let cmds = restore(&mut w, "q=report");
    let generation = generation_of(&cmds);
    answer(&mut w, generation, &["/srv/report.txt"]);
    let mut after = w.drain_commands();
    // the host plays every pause it was asked for
    let pauses: Vec<u64> = after
        .iter()
        .filter_map(|c| match c {
            Cmd::ScheduleHistoryPause { generation, .. } => Some(*generation),
            _ => None,
        })
        .collect();
    for generation in pauses {
        w.send(Ev::HistoryPauseElapsed { generation });
    }
    after.extend(w.drain_commands());
    assert!(
        !after
            .iter()
            .any(|c| matches!(c, Cmd::AppendHistory { .. } | Cmd::StoreHistory { .. })),
        "{after:?}"
    );
    w.send(Ev::QueryChanged(String::new()));
    assert!(!w.view().history_requestable);
}

#[test]
fn an_unknown_source_is_dropped_quietly() {
    let mut w = window();
    restore(&mut w, "q=a&src=media,gone");
    assert_eq!(checked(&w), ["media"]);
    assert!(w.view().source_gone.is_none());
}

#[test]
fn with_no_visible_source_the_defaults_stay_and_the_status_bar_says_so() {
    let mut w = window();
    restore(&mut w, "q=a&src=gone");
    assert_eq!(checked(&w), ["media", "docs"]);
    assert!(w.view().source_gone.is_some());
}

fn stored_list_view() -> ViewSettings {
    ViewSettings {
        view: ViewMode::List,
        ..ViewSettings::default()
    }
}

#[test]
fn restored_view_settings_win_over_the_stored_ones_and_are_not_persisted() {
    let mut w = window();
    w.drain_commands();
    w.send(Ev::WindowStateRestored {
        state: "q=a&src=media&view=thumbs&ts=200".to_string(),
    });
    let mut cmds = w.drain_commands();
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(stored_list_view()),
    });
    cmds.extend(w.drain_commands());
    let view = w.view();
    assert_eq!(view.view_mode, ViewMode::Thumbnails);
    assert_eq!(view.thumbnail_size, Some(200));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. })),
        "{cmds:?}"
    );
    // a later change by the User persists as today
    w.send(Ev::ViewSwitched(ViewMode::Details));
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );
}

#[test]
fn the_focused_hit_is_selected_and_previewed_when_it_arrives() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&preview=1&hit=media:/srv/a.txt");
    assert!(w.view().focused_hit.is_none());
    // still on its way, so a second reload would keep it
    assert_eq!(
        w.view().window_state,
        "q=a&src=media&hit=media:/srv/a.txt&preview=1"
    );
    answer(&mut w, generation_of(&cmds), &["/srv/a.txt", "/srv/b.txt"]);
    let view = w.view();
    assert_eq!(view.focused_hit, Some(HitKey::new(media(), "/srv/a.txt")));
    assert_eq!(view.rows.iter().filter(|r| r.selected).count(), 1);
    assert!(view.preview_open);
    assert!(!view.hit_link_gone);
}

#[test]
fn a_hit_that_never_arrives_leaves_no_focus_and_no_notice() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/gone.txt&viewer=1");
    answer(&mut w, generation_of(&cmds), &["/srv/b.txt"]);
    let view = w.view();
    assert!(view.focused_hit.is_none());
    assert!(!view.hit_link_gone);
    assert!(!view.viewer_open);
    assert_eq!(view.window_state, "q=a&src=media");
}

#[test]
fn viewer_one_opens_the_viewer_on_a_hit_it_can_show() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/a.png&viewer=1");
    assert!(!w.view().viewer_open, "not before the Hit is there");
    answer(&mut w, generation_of(&cmds), &["/srv/a.png"]);
    assert!(w.view().viewer_open);
}

#[test]
fn viewer_one_does_not_open_the_viewer_on_a_hit_it_cannot_show() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/a.txt&viewer=1");
    answer(&mut w, generation_of(&cmds), &["/srv/a.txt"]);
    let view = w.view();
    assert_eq!(view.focused_hit, Some(HitKey::new(media(), "/srv/a.txt")));
    assert!(!view.viewer_open);
}

#[test]
fn the_restored_preview_state_decides_whether_the_hit_is_previewed() {
    for (state, open) in [
        ("q=a&src=media&hit=media:/srv/a.txt", false),
        ("q=a&src=media&preview=0&hit=media:/srv/a.txt", false),
        ("q=a&src=media&preview=1&hit=media:/srv/a.txt", true),
    ] {
        let mut w = window();
        let cmds = restore(&mut w, state);
        answer(&mut w, generation_of(&cmds), &["/srv/a.txt"]);
        let view = w.view();
        assert_eq!(view.focused_hit, Some(HitKey::new(media(), "/srv/a.txt")));
        assert_eq!(view.preview_open, open, "{state}");
        assert_eq!(view.preview_target.is_some(), open, "{state}");
    }
}

#[test]
fn a_phone_restores_the_hit_without_opening_the_preview_sheet() {
    let mut w = phone_window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/a.txt");
    answer(&mut w, generation_of(&cmds), &["/srv/a.txt"]);
    let view = w.view();
    assert_eq!(view.focused_hit, Some(HitKey::new(media(), "/srv/a.txt")));
    assert!(!view.preview_open);
}

#[test]
fn a_phone_does_not_focus_the_query_on_a_restore() {
    let mut w = phone_window();
    restore(&mut w, "q=a&src=media");
    assert_ne!(w.view().focus, Focus::Query);
}

#[test]
fn a_hit_of_a_database_that_is_not_there_is_not_awaited() {
    let mut w = window();
    restore(&mut w, "q=a&src=media&hit=nowhere:/srv/a.png&viewer=1");
    assert_eq!(w.view().window_state, "q=a&src=media");
}

#[test]
fn a_hit_of_an_unchecked_database_is_not_awaited() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=docs:/srv/a.png&viewer=1");
    answer(&mut w, generation_of(&cmds), &["/srv/b.txt"]);
    assert_eq!(w.view().window_state, "q=a&src=media");
}

#[test]
fn restored_settings_win_over_the_load_still_pending_from_opened() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            ..Platform::default()
        },
    );
    w.send(Ev::Opened);
    w.send(Ev::WindowStateRestored {
        state: "q=a&view=thumbs".to_string(),
    });
    let mut cmds = w.drain_commands();
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(stored_list_view()),
    });
    cmds.extend(w.drain_commands());
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. })),
        "{cmds:?}"
    );
}

#[test]
fn restored_settings_win_over_every_databases_stored_answer_even_a_late_one() {
    let mut w = window();
    w.drain_commands();
    w.send(Ev::WindowStateRestored {
        state: "q=a&src=media,docs&view=thumbs&ts=200".to_string(),
    });
    let mut cmds = w.drain_commands();
    for database in ["media", "docs"] {
        w.send(Ev::ViewSettingsLoaded {
            database: SourceId::new(database),
            settings: Some(stored_list_view()),
        });
        cmds.extend(w.drain_commands());
        assert_eq!(w.view().view_mode, ViewMode::Thumbnails, "{database}");
    }
    assert_eq!(w.view().thumbnail_size, Some(200));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. })),
        "{cmds:?}"
    );
}

// ---- the open phone sheet (navigation-history/01) ----

#[test]
fn window_state_follows_a_phone_sheet_opening_and_closing() {
    let mut w = phone_window();
    w.send(Ev::PreviewToggled);
    assert_eq!(w.view().window_state, "sheet=preview");
    w.send(Ev::SheetClosed(Sheet::Preview));
    assert_eq!(w.view().window_state, "");
    w.send(Ev::SidebarToggled);
    assert_eq!(w.view().window_state, "sheet=sources");
    w.send(Ev::SidebarToggled);
    assert_eq!(w.view().window_state, "");
}

#[test]
fn a_restored_sheet_opens_on_a_phone_and_is_ignored_on_a_desktop() {
    let mut w = phone_window();
    w.send(Ev::WindowStateRestored {
        state: "sheet=sources".into(),
    });
    assert_eq!(
        w.view().sheet,
        Some(Sheet::Sources)
    );
    assert_eq!(w.view().window_state, "sheet=sources");

    let mut d = window();
    d.send(Ev::WindowStateRestored {
        state: "sheet=preview".into(),
    });
    assert_eq!(d.view().sheet, None);
    assert_eq!(d.view().window_state, "");
}

#[test]
fn a_restored_sheet_keeps_the_focus_when_the_restored_hit_settles() {
    let mut w = phone_window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/a.txt&sheet=preview");
    answer(&mut w, generation_of(&cmds), &["/srv/a.txt"]);
    let view = w.view();
    assert_eq!(view.sheet, Some(Sheet::Preview));
    assert_eq!(view.focused_hit, Some(HitKey::new(media(), "/srv/a.txt")));
    assert_eq!(view.focus, Focus::Panel);
}

// ---- navigation depth and navigating to an entry ----

fn depth(w: &SearchWindow) -> u32 {
    w.view().navigation_depth
}

fn navigate(w: &mut SearchWindow, state: &str) {
    w.send(Ev::WindowStateNavigated {
        state: state.to_string(),
    });
}

fn searches(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .filter(|c| {
            matches!(
                c,
                Cmd::StartServerSearch { .. }
                    | Cmd::ScheduleDebounce { .. }
                    | Cmd::RunLocalSearch { .. }
            )
        })
        .count()
}

/// A window showing `q=a` with the Hits `a.png` and `b.png`, `a.png` focused.
fn searched_window() -> SearchWindow {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/a.png");
    answer(&mut w, generation_of(&cmds), &["/srv/a.png", "/srv/b.png"]);
    w.drain_commands();
    w
}

#[test]
fn the_navigation_depth_counts_the_query_the_viewer_and_the_sheet() {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            phone: true,
            content_permission: true,
            ..Platform::default()
        },
    );
    w.send(Ev::Opened);
    assert_eq!(depth(&w), 0);
    w.send(Ev::SidebarToggled);
    assert_eq!(depth(&w), 1);
    w.send(Ev::SheetClosed(Sheet::Sources));
    assert_eq!(depth(&w), 0);
    let cmds = restore(&mut w, "q=a&src=media");
    assert_eq!(depth(&w), 1);
    answer(&mut w, generation_of(&cmds), &["/srv/a.png"]);
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), "/srv/a.png"),
        modifier: ClickModifier::Plain,
    });
    assert_eq!(depth(&w), 1);
    w.send(Ev::ViewerOpened);
    assert_eq!(depth(&w), 2);
    w.send(Ev::PreviewToggled);
    assert_eq!(depth(&w), 3);
    w.send(Ev::SheetClosed(Sheet::Preview));
    w.send(Ev::ViewerClosed);
    w.send(Ev::SidebarToggled);
    assert_eq!(depth(&w), 2);
    w.send(Ev::SheetClosed(Sheet::Sources));
    w.send(Ev::QueryChanged(String::new()));
    assert_eq!(depth(&w), 0);
}

#[test]
fn the_navigation_depth_ignores_query_edits_focus_sources_and_view_settings() {
    let mut w = searched_window();
    assert_eq!(depth(&w), 1);
    w.send(Ev::QueryChanged("ab".into()));
    w.send(Ev::HitClicked {
        hit: HitKey::new(media(), "/srv/b.png"),
        modifier: ClickModifier::Plain,
    });
    w.send(Ev::SourceToggled {
        source: SourceId::new("docs"),
        checked: false,
    });
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(depth(&w), 1);
}

#[test]
fn a_restored_viewer_counts_while_its_hit_is_on_its_way() {
    let mut w = window();
    let cmds = restore(&mut w, "q=a&src=media&hit=media:/srv/a.png&viewer=1");
    assert_eq!(depth(&w), 2);
    answer(&mut w, generation_of(&cmds), &["/srv/a.png"]);
    assert_eq!(depth(&w), 2);
}

#[test]
fn navigating_with_the_same_query_and_sources_runs_no_search_and_opens_the_viewer() {
    let mut w = searched_window();
    navigate(&mut w, "q=a&src=media&hit=media:/srv/b.png&viewer=1");
    let cmds = w.drain_commands();
    assert_eq!(searches(&cmds), 0, "{cmds:?}");
    let v = w.view();
    assert_eq!(v.focused_hit, Some(HitKey::new(media(), "/srv/b.png")));
    assert!(v.viewer_open);
    assert_eq!(v.row_count, 2);
    navigate(&mut w, "q=a&src=media&hit=media:/srv/b.png");
    assert!(!w.view().viewer_open);
    assert_eq!(
        w.view().focused_hit,
        Some(HitKey::new(media(), "/srv/b.png"))
    );
    assert_eq!(searches(&w.drain_commands()), 0);
}

#[test]
fn navigating_with_the_same_query_opens_and_closes_a_phone_sheet() {
    let mut w = phone_window();
    let cmds = restore(&mut w, "q=a&src=media");
    answer(&mut w, generation_of(&cmds), &["/srv/a.png"]);
    w.drain_commands();
    navigate(&mut w, "q=a&src=media&sheet=sources");
    assert_eq!(w.view().sheet, Some(Sheet::Sources));
    assert_eq!(searches(&w.drain_commands()), 0);
    navigate(&mut w, "q=a&src=media");
    assert_eq!(w.view().sheet, None);
}

#[test]
fn navigating_to_another_query_runs_it_without_a_history_entry_and_settles_the_hit() {
    let mut w = searched_window();
    navigate(&mut w, "q=b&src=media&hit=media:/srv/b.txt");
    let cmds = started(&mut w);
    assert_eq!(w.view().query, "b");
    let generation = generation_of(&cmds);
    answer(&mut w, generation, &["/srv/b.txt", "/srv/c.txt"]);
    let mut after = w.drain_commands();
    let pauses: Vec<u64> = after
        .iter()
        .filter_map(|c| match c {
            Cmd::ScheduleHistoryPause { generation, .. } => Some(*generation),
            _ => None,
        })
        .collect();
    for generation in pauses {
        w.send(Ev::HistoryPauseElapsed { generation });
    }
    after.extend(w.drain_commands());
    assert!(
        !after
            .iter()
            .any(|c| matches!(c, Cmd::AppendHistory { .. } | Cmd::StoreHistory { .. })),
        "{after:?}"
    );
    assert_eq!(
        w.view().focused_hit,
        Some(HitKey::new(media(), "/srv/b.txt"))
    );
}

#[test]
fn navigating_to_other_sources_checks_them() {
    let mut w = searched_window();
    navigate(&mut w, "q=a&src=docs");
    assert_eq!(checked(&w), ["docs"]);
    navigate(&mut w, "q=a");
    assert_eq!(checked(&w), ["media", "docs"]);
}

#[test]
fn navigating_to_an_empty_query_shows_the_start_panel_and_closes_the_viewer() {
    let mut w = searched_window();
    w.send(Ev::ViewerOpened);
    navigate(&mut w, "");
    let v = w.view();
    assert_eq!(v.query, "");
    assert!(!v.viewer_open);
    assert_eq!(v.navigation_depth, 0);
    assert_eq!(v.focused_hit, None);
}

#[test]
fn navigating_never_changes_the_view_settings_or_persists_them() {
    let mut w = searched_window();
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(ViewSettings::default()),
    });
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    let size = w.view().thumbnail_size;
    w.drain_commands();
    for state in [
        "q=a&src=media&view=list&hit=media:/srv/b.png",
        "q=zzz&src=docs&view=list&ts=300",
        "",
    ] {
        navigate(&mut w, state);
        let mut cmds = w.drain_commands();
        for database in ["media", "docs"] {
            w.send(Ev::ViewSettingsLoaded {
                database: SourceId::new(database),
                settings: Some(stored_list_view()),
            });
        }
        cmds.extend(w.drain_commands());
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, Cmd::PersistViewSettings { .. })),
            "{cmds:?}"
        );
        assert_eq!(w.view().view_mode, ViewMode::Thumbnails, "{state}");
        assert_eq!(w.view().thumbnail_size, size, "{state}");
    }
}

#[test]
fn an_edit_made_while_the_settings_load_is_pending_is_still_persisted_after_navigating() {
    let mut w = searched_window();
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.drain_commands();
    navigate(&mut w, "q=a&src=media&hit=media:/srv/a.png&viewer=1");
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(ViewSettings::default()),
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );
}

#[test]
fn navigating_to_sources_that_are_all_gone_says_so_like_a_restore() {
    let mut w = searched_window();
    navigate(&mut w, "q=a&src=nowhere");
    assert!(w.view().source_gone.is_some());
}

#[test]
fn a_pending_load_keeps_an_edit_when_navigating_to_another_query() {
    let mut w = searched_window();
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.drain_commands();
    navigate(&mut w, "q=b&src=media");
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(ViewSettings::default()),
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );
}

#[test]
fn an_edit_made_while_a_load_started_by_narrowing_is_pending_survives_navigating() {
    let mut w = window();
    w.drain_commands();
    w.send(Ev::QueryChanged("a".into()));
    w.send(Ev::SourceToggled {
        source: SourceId::new("docs"),
        checked: false,
    });
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.drain_commands();
    navigate(&mut w, "q=b&src=media");
    w.send(Ev::ViewSettingsLoaded {
        database: media(),
        settings: Some(ViewSettings::default()),
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );
}
