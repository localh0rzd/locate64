//! Views, the Preview pane and remembered view settings of the search window
//! (search-window/13).
use crate::common;
use common::*;
use locate64_core::search_window::{
    Column, Focus, HitKey, Key, Modifiers, Platform, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceId, ViewMode, ViewSettings,
};
use locate64_core::{Direction, Index, Order, Query, SortKey};

fn tree() -> Index {
    index_of([
        dir("/data", 1),
        file("/data/a.txt", 100, 3),
        file("/data/b.txt", 20, 2),
        dir("/data/docs.txt", 1),
        file("/data/docs.txt/x", 1000, 1),
        file("/data/docs.txt/y", 24, 1),
    ])
}

fn window_on(sources: Vec<Source>) -> SearchWindow {
    let sources_len = sources.len();
    let mut w = SearchWindow::new(sources, Platform::default());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    let hits = tree().search(&Query::parse("txt").unwrap());
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits,
        capped: false,
    });
    if sources_len == 1 {
        // The host's start-up handshake: nothing stored.
        w.send(Ev::Opened);
        w.send(Ev::ViewSettingsLoaded {
            database: SourceId::new("home"),
            settings: None,
        });
    }
    w.drain_commands();
    w
}

fn window() -> SearchWindow {
    window_on(vec![Source::local("home")])
}

fn press(w: &mut SearchWindow, key: Key) {
    w.send(Ev::KeyPressed {
        key,
        modifiers: Modifiers::default(),
    });
}

fn persisted(w: &mut SearchWindow) -> Vec<(SourceId, ViewSettings)> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::PersistViewSettings { database, settings } => Some((database, settings)),
            _ => None,
        })
        .collect()
}

#[test]
fn switching_views_updates_the_view_state() {
    let mut w = window();
    assert_eq!(w.view().view_mode, ViewMode::Details);
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(w.view().view_mode, ViewMode::List);
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
}

#[test]
fn thumbnail_size_exists_only_in_thumbnails_view_and_is_remembered() {
    let mut w = window();
    assert_eq!(w.view().thumbnail_size, None);
    w.send(Ev::ThumbnailSizeChanged(200)); // ignored outside Thumbnails view
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    let default = w.view().thumbnail_size.expect("shown in Thumbnails view");
    assert_ne!(default, 200);
    w.send(Ev::ThumbnailSizeChanged(200));
    assert_eq!(w.view().thumbnail_size, Some(200));
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(w.view().thumbnail_size, None);
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    assert_eq!(w.view().thumbnail_size, Some(200));
    // The slider has a range.
    w.send(Ev::ThumbnailSizeChanged(1));
    let min = w.view().thumbnail_size.unwrap();
    assert!(min > 1);
    w.send(Ev::ThumbnailSizeChanged(100_000));
    assert!(w.view().thumbnail_size.unwrap() < 100_000);
}

#[test]
fn a_small_screen_starts_with_the_panes_closed_without_storing_that() {
    let mut w = window();
    w.send(Ev::PreviewToggled); // the stored preference: open
    assert!(w.view().preview_open);
    w.drain_commands();
    w.send(Ev::PanesStartClosed);
    let v = w.view();
    assert!(!v.preview_open && v.sidebar.collapsed);
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. })),
        "nothing is written for a session's start"
    );
    // the stored preference is still "open": the user's first toggle opens it
    w.send(Ev::PreviewToggled);
    assert!(w.view().preview_open);
    // and the next one closes it, and that is stored
    w.send(Ev::PreviewToggled);
    assert!(!w.view().preview_open);
    assert!(
        w.drain_commands().iter().any(
            |c| matches!(c, Cmd::PersistViewSettings { settings, .. } if !settings.preview_open)
        )
    );
}

#[test]
fn preview_toggles_and_follows_the_focused_hit() {
    let mut w = window();
    assert!(!w.view().preview_open);
    assert!(w.view().preview_target.is_none());
    w.send(Ev::PreviewToggled);
    assert!(w.view().preview_open);
    // Nothing focused yet.
    assert!(w.view().preview_target.is_none());

    press(&mut w, Key::Down); // Query -> results, first row focused
    let first = w.view().preview_target.expect("follows the focus");
    assert_eq!(
        first.hit.published_path(),
        w.view().rows[0].hit.published_path()
    );
    press(&mut w, Key::Down);
    let second = w.view().preview_target.unwrap();
    assert_eq!(
        second.hit.published_path(),
        w.view().rows[1].hit.published_path()
    );
    assert_ne!(first.hit.published_path(), second.hit.published_path());

    w.send(Ev::PreviewToggled);
    assert!(!w.view().preview_open);
    assert!(w.view().preview_target.is_none());
}

#[test]
fn preview_target_of_a_folder_carries_folder_size_and_entry_count() {
    let mut w = window();
    w.send(Ev::PreviewToggled);
    w.send(Ev::HitClicked {
        hit: HitKey::new(SourceId::new("home"), "/data/docs.txt"),
        modifier: locate64_core::search_window::ClickModifier::Plain,
    });
    let target = w.view().preview_target.unwrap();
    assert_eq!(target.hit.published_path(), "/data/docs.txt");
    assert_eq!(target.hit.folder_size(), Some(1024));
    assert_eq!(target.hit.entry_count(), Some(2));
}

#[test]
fn preview_keeps_its_width_across_toggles() {
    let mut w = window();
    let default = w.view().preview_width;
    w.send(Ev::PreviewWidthChanged(default + 100));
    assert_eq!(w.view().preview_width, default + 100);
    w.send(Ev::PreviewToggled);
    w.send(Ev::PreviewToggled);
    assert_eq!(w.view().preview_width, default + 100);
    // Resizable within a range.
    w.send(Ev::PreviewWidthChanged(1));
    assert!(w.view().preview_width > 1);
    w.send(Ev::PreviewWidthChanged(1_000_000));
    assert!(w.view().preview_width < 1_000_000);
}

#[test]
fn space_moves_into_no_other_focus_and_toggles_the_preview() {
    let mut w = window();
    press(&mut w, Key::Down);
    press(&mut w, Key::Space);
    assert!(w.view().preview_open);
    assert_eq!(w.view().focus, Focus::Results);
}

#[test]
fn a_view_settings_change_emits_a_persist_command_keyed_by_database() {
    let mut w = window();
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, SourceId::new("home"));
    assert_eq!(sent[0].1.view, ViewMode::Thumbnails);

    w.send(Ev::ThumbnailSizeChanged(180));
    w.send(Ev::PreviewToggled);
    w.send(Ev::PreviewWidthChanged(500));
    w.send(Ev::ColumnAdded(Column::Ext));
    w.send(Ev::ColumnClicked(Column::Size));
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 5);
    let last = &sent.last().unwrap().1;
    assert_eq!(last.view, ViewMode::Thumbnails);
    assert_eq!(last.thumbnail_size, 180);
    assert!(last.preview_open);
    assert_eq!(last.preview_width, 500);
    assert_eq!(last.optional_columns, vec![Column::Ext]);
    assert_eq!(last.sort, Order::By(SortKey::Size, Direction::Ascending));
}

#[test]
fn nothing_is_persisted_when_nothing_changed_or_no_single_database_is_the_scope() {
    let mut w = window();
    w.send(Ev::ViewSwitched(ViewMode::Details)); // already Details
    assert!(persisted(&mut w).is_empty());

    let mut two = window_on(vec![Source::local("home"), Source::local("work")]);
    two.send(Ev::ViewSwitched(ViewMode::List));
    assert!(persisted(&mut two).is_empty());
    assert_eq!(two.view().view_mode, ViewMode::List);
}

#[test]
fn opening_asks_for_the_stored_settings_of_the_active_database() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    assert!(w.drain_commands().is_empty());
    w.send(Ev::Opened);
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::LoadViewSettings {
            database: SourceId::new("home")
        }]
    );

    let mut two = SearchWindow::new(
        vec![Source::local("home"), Source::local("work")],
        Platform::default(),
    );
    two.send(Ev::Opened);
    assert!(two.drain_commands().is_empty());
}

#[test]
fn stored_settings_restore_view_columns_sort_and_preview() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    let stored = ViewSettings {
        view: ViewMode::Thumbnails,
        optional_columns: vec![Column::Created, Column::Ext],
        sort: Order::By(SortKey::Size, Direction::Descending),
        preview_open: true,
        preview_width: 420,
        thumbnail_size: 160,
    };
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: Some(stored.clone()),
    });
    let v = w.view();
    assert_eq!(v.view_mode, ViewMode::Thumbnails);
    assert_eq!(v.thumbnail_size, Some(160));
    assert_eq!(
        v.columns,
        vec![
            Column::Name,
            Column::Path,
            Column::Size,
            Column::Modified,
            Column::Created,
            Column::Ext
        ]
    );
    assert_eq!(v.sort, Order::By(SortKey::Size, Direction::Descending));
    assert!(v.preview_open);
    assert_eq!(v.preview_width, 420);
    // Restoring is not a change to persist.
    assert!(persisted(&mut w).is_empty());
}

#[test]
fn settings_for_another_database_are_ignored() {
    let mut w = window();
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("other"),
        settings: Some(ViewSettings {
            view: ViewMode::List,
            ..ViewSettings::default()
        }),
    });
    assert_eq!(w.view().view_mode, ViewMode::Details);
}

#[test]
fn a_sort_by_a_column_the_settings_do_not_show_falls_back_to_ranked() {
    let mut w = window();
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: Some(ViewSettings {
            sort: Order::By(SortKey::Created, Direction::Ascending),
            ..ViewSettings::default()
        }),
    });
    assert_eq!(w.view().sort, Order::Ranked);
}

#[test]
fn becoming_the_single_checked_database_loads_its_settings_and_none_means_defaults() {
    let mut w = window_on(vec![Source::local("home"), Source::local("work")]);
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    });
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::LoadViewSettings {
        database: SourceId::new("home")
    }));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );

    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: None,
    });
    assert_eq!(w.view().view_mode, ViewMode::Details);
    assert!(persisted(&mut w).is_empty());

    // Checking another Source again ends the single-Database scope.
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: true,
    });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::LoadViewSettings { .. }))
    );
}

fn ctrl(w: &mut SearchWindow, c: char) {
    w.send(Ev::KeyPressed {
        key: Key::Char(c),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    });
}

#[test]
fn shortcuts_for_views_and_preview_persist_like_the_events() {
    let mut w = window();
    ctrl(&mut w, '2');
    ctrl(&mut w, '3');
    ctrl(&mut w, '1');
    let views: Vec<ViewMode> = persisted(&mut w).iter().map(|(_, s)| s.view).collect();
    assert_eq!(
        views,
        [ViewMode::List, ViewMode::Thumbnails, ViewMode::Details]
    );

    press(&mut w, Key::Down);
    press(&mut w, Key::Space);
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.preview_open);
}

#[test]
fn restoring_clamps_sizes_and_drops_duplicate_and_default_columns() {
    let mut w = window();
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: Some(ViewSettings {
            optional_columns: vec![Column::Ext, Column::Name, Column::Ext, Column::Flags],
            preview_width: 1,
            thumbnail_size: 1_000_000,
            view: ViewMode::Thumbnails,
            ..ViewSettings::default()
        }),
    });
    let v = w.view();
    assert_eq!(
        &v.columns[4..],
        &[Column::Ext, Column::Flags],
        "no duplicate or default columns"
    );
    assert_eq!(v.columns.len(), 6);
    assert!(v.preview_width > 1 && v.preview_width < 1_000_000);
    assert!(v.thumbnail_size.unwrap() < 1_000_000);
}

#[test]
fn restoring_a_sort_on_a_capped_result_searches_again_in_the_new_order() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: tree().search(&Query::parse("txt").unwrap()),
        capped: true,
    });
    w.send(Ev::Opened);
    w.drain_commands();
    let order = Order::By(SortKey::Size, Direction::Descending);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: Some(ViewSettings {
            sort: order,
            ..ViewSettings::default()
        }),
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::RunLocalSearch { order: o, .. } if *o == order))
    );
}

fn two_sources_then_work_unchecked() -> SearchWindow {
    let mut w = window_on(vec![Source::local("home"), Source::local("work")]);
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    });
    w.drain_commands();
    w
}

#[test]
fn a_change_while_the_stored_settings_load_is_not_persisted_over_them() {
    let mut w = two_sources_then_work_unchecked();
    ctrl(&mut w, '3');
    assert!(
        persisted(&mut w).is_empty(),
        "nothing written before the load answers"
    );
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);

    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: Some(ViewSettings {
            optional_columns: vec![Column::Ext],
            preview_open: true,
            ..ViewSettings::default()
        }),
    });
    // The user's later choice is kept over the loaded settings, and persisted then.
    let v = w.view();
    assert_eq!(v.view_mode, ViewMode::Thumbnails);
    assert!(v.preview_open);
    assert!(v.columns.contains(&Column::Ext));
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, SourceId::new("home"));
    assert_eq!(sent[0].1.view, ViewMode::Thumbnails);
    assert!(sent[0].1.preview_open);
    assert_eq!(sent[0].1.optional_columns, vec![Column::Ext]);

    // The load is over: later changes persist at once.
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(persisted(&mut w).len(), 1);
}

#[test]
fn a_load_that_nobody_changed_anything_during_persists_nothing() {
    let mut w = two_sources_then_work_unchecked();
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: None,
    });
    assert!(persisted(&mut w).is_empty());
}

fn capped_window() -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: tree().search(&Query::parse("txt").unwrap()),
        capped: true,
    });
    w.send(Ev::Opened);
    w.drain_commands();
    w
}

fn local_searches(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, Cmd::RunLocalSearch { .. }))
        .count()
}

fn loaded(w: &mut SearchWindow, settings: ViewSettings) {
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("home"),
        settings: Some(settings),
    });
}

#[test]
fn preview_opened_during_a_load_beats_stored_closed() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    press(&mut w, Key::Down);
    press(&mut w, Key::Space);
    loaded(&mut w, ViewSettings::default()); // stored: closed
    assert!(w.view().preview_open);
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.preview_open);
}

#[test]
fn a_view_chosen_during_a_load_beats_the_stored_one() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    loaded(&mut w, ViewSettings::default()); // stored: Details
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.view, ViewMode::Thumbnails);
}

#[test]
fn an_edit_that_ends_where_it_started_leaves_the_stored_value_alone() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::PreviewToggled);
    w.send(Ev::PreviewToggled);
    loaded(
        &mut w,
        ViewSettings {
            preview_open: true,
            ..ViewSettings::default()
        },
    );
    assert!(w.view().preview_open);
    assert!(persisted(&mut w).is_empty());
}

fn columns(w: &SearchWindow) -> Vec<Column> {
    w.view().columns[4..].to_vec()
}

#[test]
fn a_column_added_during_a_load_joins_the_stored_columns() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ColumnAdded(Column::Ext));
    loaded(
        &mut w,
        ViewSettings {
            optional_columns: vec![Column::Created, Column::Flags],
            ..ViewSettings::default()
        },
    );
    let expected = vec![Column::Created, Column::Flags, Column::Ext];
    assert_eq!(columns(&w), expected);
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.optional_columns, expected);
}

/// Window on two Sources that has Created shown (not sorted by), with
/// `work` unchecked so a load for `home` is pending.
fn pending_home_with_created_shown() -> SearchWindow {
    let mut w = window_on(vec![Source::local("home"), Source::local("work")]);
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    });
    w.drain_commands();
    w
}

#[test]
fn columns_of_the_previous_scope_do_not_leak_into_the_new_one() {
    let mut w = pending_home_with_created_shown();
    w.send(Ev::ColumnAdded(Column::Ext));
    loaded(
        &mut w,
        ViewSettings {
            optional_columns: vec![Column::Flags],
            ..ViewSettings::default()
        },
    );
    assert_eq!(columns(&w), vec![Column::Flags, Column::Ext]);
    assert_eq!(
        persisted(&mut w)[0].1.optional_columns,
        vec![Column::Flags, Column::Ext]
    );
}

#[test]
fn removing_a_column_during_a_load_does_not_overwrite_the_stored_sort() {
    let mut w = window_on(vec![Source::local("home"), Source::local("work")]);
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnClicked(Column::Created)); // sorted by Created
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    });
    w.drain_commands();
    w.send(Ev::ColumnRemoved(Column::Created)); // falls back to Ranked meanwhile
    assert_eq!(w.view().sort, Order::Ranked);
    let stored = Order::By(SortKey::Name, Direction::Descending);
    loaded(
        &mut w,
        ViewSettings {
            optional_columns: vec![Column::Ext],
            sort: stored,
            ..ViewSettings::default()
        },
    );
    assert_eq!(w.view().sort, stored);
    assert_eq!(columns(&w), vec![Column::Ext]);
}

#[test]
fn a_column_added_then_removed_during_a_load_leaves_the_stored_one() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ColumnAdded(Column::Ext));
    w.send(Ev::ColumnRemoved(Column::Ext));
    w.send(Ev::ColumnAdded(Column::Flags));
    loaded(
        &mut w,
        ViewSettings {
            optional_columns: vec![Column::Ext],
            ..ViewSettings::default()
        },
    );
    assert_eq!(columns(&w), vec![Column::Ext, Column::Flags]);
}

#[test]
fn a_column_removed_then_re_added_during_a_load_does_not_come_back_from_the_old_scope() {
    let mut w = pending_home_with_created_shown();
    w.send(Ev::ColumnRemoved(Column::Created));
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnAdded(Column::Ext));
    loaded(
        &mut w,
        ViewSettings {
            optional_columns: vec![Column::Flags],
            ..ViewSettings::default()
        },
    );
    assert_eq!(columns(&w), vec![Column::Flags, Column::Ext]);
}

#[test]
fn a_fresh_column_added_then_removed_during_a_load_persists_nothing() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ColumnAdded(Column::Ext));
    w.send(Ev::ColumnRemoved(Column::Ext));
    loaded(&mut w, ViewSettings::default());
    assert!(columns(&w).is_empty());
    assert!(persisted(&mut w).is_empty());
}

#[test]
fn an_edit_equal_to_the_stored_value_is_not_persisted() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::PreviewToggled); // opens
    loaded(
        &mut w,
        ViewSettings {
            preview_open: true,
            ..ViewSettings::default()
        },
    );
    assert!(w.view().preview_open);
    assert!(persisted(&mut w).is_empty());
}

#[test]
fn a_sort_clicked_during_a_load_that_the_stored_columns_cannot_show_keeps_the_stored_sort() {
    let mut w = pending_home_with_created_shown();
    w.send(Ev::ColumnClicked(Column::Created));
    let stored = Order::By(SortKey::Name, Direction::Ascending);
    loaded(
        &mut w,
        ViewSettings {
            sort: stored,
            ..ViewSettings::default()
        },
    );
    assert_eq!(w.view().sort, stored);
}
#[test]
fn a_column_click_during_a_load_costs_one_re_query_in_all() {
    let mut w = capped_window();
    w.send(Ev::ColumnClicked(Column::Size));
    let during = local_searches(&w.drain_commands());
    loaded(
        &mut w,
        ViewSettings {
            sort: Order::By(SortKey::Name, Direction::Ascending),
            ..ViewSettings::default()
        },
    );
    let cmds = w.drain_commands();
    assert_eq!(during + local_searches(&cmds), 1);
    assert_eq!(
        w.view().sort,
        Order::By(SortKey::Size, Direction::Ascending)
    );
    assert_eq!(
        cmds.iter()
            .filter(|c| matches!(c, Cmd::PersistViewSettings { .. }))
            .count(),
        1
    );
}

#[test]
fn a_thumbnail_size_changed_during_a_load_is_kept_when_the_load_returns_details() {
    let mut w = two_sources_then_work_unchecked();
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: true,
    });
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    });
    w.drain_commands();
    // Now pending again, in Thumbnails view carried over from before.
    w.send(Ev::ThumbnailSizeChanged(200));
    loaded(&mut w, ViewSettings::default());
    assert_eq!(w.view().view_mode, ViewMode::Details);
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.thumbnail_size, 200);
}

#[test]
fn a_late_answer_for_an_earlier_scope_or_a_duplicate_is_ignored() {
    let mut w = window_on(vec![Source::local("home"), Source::local("work")]);
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    }); // loading home
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: true,
    });
    w.send(Ev::SourceToggled {
        source: SourceId::new("home"),
        checked: false,
    }); // loading work
    w.drain_commands();
    let stale = ViewSettings {
        view: ViewMode::List,
        ..ViewSettings::default()
    };
    loaded(&mut w, stale.clone()); // for home: late
    assert_eq!(w.view().view_mode, ViewMode::Details);

    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("work"),
        settings: Some(ViewSettings::default()),
    });
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    w.drain_commands();
    // A duplicate answer for work after it was answered.
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("work"),
        settings: Some(stale),
    });
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
}

#[test]
fn changes_before_opened_are_not_persisted_over_stored_settings() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert!(w.drain_commands().is_empty());
    w.send(Ev::Opened);
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::LoadViewSettings {
            database: SourceId::new("home")
        }]
    );
    loaded(
        &mut w,
        ViewSettings {
            preview_open: true,
            ..ViewSettings::default()
        },
    );
    assert_eq!(w.view().view_mode, ViewMode::List);
    assert!(w.view().preview_open);
    let sent = persisted(&mut w);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.view, ViewMode::List);
    assert!(sent[0].1.preview_open);
}

#[test]
fn a_sort_whose_column_the_user_removed_during_a_load_is_not_applied() {
    let mut w = window();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ColumnAdded(Column::Created));
    w.send(Ev::ColumnClicked(Column::Created));
    w.send(Ev::ColumnRemoved(Column::Created)); // falls back to Ranked
    let stored = Order::By(SortKey::Name, Direction::Ascending);
    loaded(
        &mut w,
        ViewSettings {
            optional_columns: vec![Column::Created],
            sort: stored,
            ..ViewSettings::default()
        },
    );
    assert_eq!(w.view().sort, stored);
}
