//! Saved searches and the Start panel contents of the search window
//! (search-window/14).
use crate::common;
use common::*;
use locate64_core::search_window::{
    Chip, ChipState, Column, MAX_SAVED_SEARCH_NAME_CHARS, Mode, Platform, SavedSearch,
    SavedSearchKey, SavedSearchStore, SearchWindow, SearchWindowCommand as Cmd,
    SearchWindowEvent as Ev, Source, SourceHealth, SourceId, ViewMode, ViewSettings,
};
use locate64_core::{Direction, Index, Order, Query, SortKey};

fn tree() -> Index {
    index_of([
        dir("/d", 1),
        file("/d/report.txt", 5, 30),
        file("/d/notes.txt", 900, 20),
    ])
}

fn home() -> SourceId {
    SourceId::new("home")
}

fn window() -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("media", "srv", "Media"),
        ],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: home(),
        hits: tree().search(&Query::parse("txt").unwrap()),
        capped: false,
    });
    w.drain_commands();
    w
}

/// A window on one local Database, past its view-settings handshake.
fn single() -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: home(),
        settings: None,
    });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.drain_commands();
    w
}

fn saved_commands(w: &mut SearchWindow) -> Vec<SavedSearch> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::SaveSearch { search } => Some(search),
            _ => None,
        })
        .collect()
}

fn photos() -> SavedSearch {
    SavedSearch {
        name: "big photos".into(),
        store: SavedSearchStore::Local,
        query: "ext:jpg size:>1M".into(),
        settings: ViewSettings {
            view: ViewMode::Thumbnails,
            optional_columns: vec![Column::Created],
            sort: Order::By(SortKey::Size, Direction::Descending),
            preview_open: true,
            preview_width: 500,
            thumbnail_size: 200,
        },
        id: None,
    }
}

fn srv() -> SavedSearchStore {
    SavedSearchStore::Account {
        server: "srv".into(),
    }
}

fn account(id: i64, name: &str, query: &str) -> SavedSearch {
    SavedSearch {
        name: name.into(),
        store: srv(),
        query: query.into(),
        settings: ViewSettings::default(),
        id: Some(id),
    }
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

fn stored_details() -> ViewSettings {
    ViewSettings {
        view: ViewMode::Details,
        optional_columns: vec![Column::Ext],
        ..ViewSettings::default()
    }
}

/// A window on `home`, whose stored settings are `stored_details()`.
fn single_with_stored() -> SearchWindow {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::Opened);
    w.send(Ev::ViewSettingsLoaded {
        database: home(),
        settings: Some(stored_details()),
    });
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.drain_commands();
    w
}

fn key_of(s: &SavedSearch) -> SavedSearchKey {
    s.key()
}

#[test]
fn saving_emits_the_query_with_its_view_settings_to_local_storage() {
    let mut w = window();
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.send(Ev::PreviewToggled);
    w.drain_commands();
    w.send(Ev::SaveSearchRequested {
        name: Some("my texts".into()),
        store: SavedSearchStore::Local,
    });
    let saved = saved_commands(&mut w);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "my texts");
    assert_eq!(saved[0].store, SavedSearchStore::Local);
    assert_eq!(saved[0].query, "txt");
    assert_eq!(saved[0].settings.view, ViewMode::List);
    assert!(saved[0].settings.preview_open);
}

#[test]
fn saving_to_a_server_account_names_the_server() {
    let mut w = window();
    let store = SavedSearchStore::Account {
        server: "srv".into(),
    };
    assert_eq!(
        w.view().save_targets,
        vec![SavedSearchStore::Local, store.clone()]
    );
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: store.clone(),
    });
    let saved = saved_commands(&mut w);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].store, store);
    // Unnamed: the Query names it.
    assert_eq!(saved[0].name, "txt");
}

#[test]
fn saving_to_an_unknown_account_or_without_a_query_does_nothing() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: SavedSearchStore::Account {
            server: "elsewhere".into(),
        },
    });
    w.send(Ev::QueryChanged("size:".into())); // malformed
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: SavedSearchStore::Local,
    });
    w.send(Ev::QueryChanged("".into()));
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: SavedSearchStore::Local,
    });
    assert!(saved_commands(&mut w).is_empty());
    assert!(w.view().sidebar.saved_searches.is_empty());
}

#[test]
fn saved_searches_are_listed_and_saving_again_replaces_by_name() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    assert_eq!(w.view().sidebar.saved_searches, vec![photos()]);
    // A new one is added.
    w.send(Ev::SaveSearchRequested {
        name: Some("texts".into()),
        store: SavedSearchStore::Local,
    });
    let names: Vec<String> = w
        .view()
        .sidebar
        .saved_searches
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, ["big photos", "texts"]);
    // The same name replaces: the stored entry takes the new Query.
    w.send(Ev::QueryChanged("notes".into()));
    w.send(Ev::SaveSearchRequested {
        name: Some("texts".into()),
        store: SavedSearchStore::Local,
    });
    let list = w.view().sidebar.saved_searches;
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].query, "notes");
    // Loading a store replaces only that store's entries.
    let account = SavedSearch {
        store: srv(),
        ..photos()
    };
    w.send(Ev::SavedSearchesLoaded {
        store: account.store.clone(),
        searches: vec![account.clone()],
        skipped: 0,
    });
    let all = w.view().sidebar.saved_searches;
    assert_eq!(all.len(), 3);
    assert_eq!(all[2], account);
}

#[test]
fn running_a_saved_search_restores_query_chips_sort_view_and_preview() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.drain_commands();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    let v = w.view();
    assert_eq!(v.query, "ext:jpg size:>1M");
    let chip = |c: Chip| v.chips.iter().find(|x| x.chip == c).unwrap().state.clone();
    assert_eq!(chip(Chip::Ext), ChipState::Set("jpg".into()));
    assert_eq!(chip(Chip::Size), ChipState::Set(">1M".into()));
    assert_eq!(v.sort, Order::By(SortKey::Size, Direction::Descending));
    assert_eq!(v.view_mode, ViewMode::Thumbnails);
    assert_eq!(v.thumbnail_size, Some(200));
    assert!(v.preview_open);
    assert_eq!(v.preview_width, 500);
    assert!(v.columns.contains(&Column::Created));
    assert_eq!(v.active_saved_search, Some(key_of(&photos())));
    // It runs at once, in the restored order.
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(
        c,
        Cmd::RunLocalSearch { query, order, .. }
            if query == "ext:jpg size:>1M"
                && *order == Order::By(SortKey::Size, Direction::Descending)
    )));
}

#[test]
fn restoring_a_saved_search_persists_nothing() {
    let mut w = single();
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.drain_commands();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. } | Cmd::SaveSearch { .. }))
    );
}

#[test]
fn view_settings_changed_under_a_saved_search_belong_to_it() {
    let mut w = single();
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    w.send(Ev::ViewSwitched(ViewMode::List));
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::PersistViewSettings { .. }))
    );
    let saved: Vec<&SavedSearch> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::SaveSearch { search } => Some(search),
            _ => None,
        })
        .collect();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "big photos");
    assert_eq!(saved[0].query, "ext:jpg size:>1M");
    assert_eq!(saved[0].settings.view, ViewMode::List);
    assert!(saved[0].settings.preview_open);
    // The list shows the updated settings.
    assert_eq!(
        w.view().sidebar.saved_searches[0].settings.view,
        ViewMode::List
    );
}

#[test]
fn choosing_an_unknown_saved_search_does_nothing() {
    let mut w = window();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    assert_eq!(w.view().query, "txt");
}

#[test]
fn the_start_panel_lists_history_saved_searches_cheat_sheet_and_source_status() {
    let mut w = SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("media", "srv", "Media"),
        ],
        Platform::default(),
    );
    assert_eq!(w.view().mode, Mode::StartPanel);
    w.send(Ev::HistoryLoaded(vec!["alpha".into(), "beta".into()]));
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    let panel = w.view().start_panel.expect("shown without a Query");
    assert_eq!(panel.history, ["alpha", "beta"]);
    assert_eq!(panel.saved_searches, vec![photos()]);
    assert_eq!(panel.sources.len(), 2);
    assert_eq!(panel.sources[1].source, SourceId::new("media"));
    // One cheat-sheet entry per modifier, starting with its syntax.
    assert!(panel.cheat_sheet.len() >= 9);
    assert!(
        panel
            .cheat_sheet
            .iter()
            .any(|e| e.syntax.starts_with("size:"))
    );
    for entry in &panel.cheat_sheet {
        assert!(
            Query::parse(entry.syntax).is_ok(),
            "{} does not parse",
            entry.syntax
        );
    }
    // With a Query there is no Start panel.
    w.send(Ev::QueryChanged("x".into()));
    assert!(w.view().start_panel.is_none());
}

#[test]
fn start_panel_history_is_capped_and_items_are_runnable() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    let many: Vec<String> = (0..30).map(|i| format!("q{i}")).collect();
    w.send(Ev::HistoryLoaded(many));
    let panel = w.view().start_panel.unwrap();
    assert_eq!(panel.history.len(), 10);
    assert_eq!(panel.history[0], "q0");
    // Clicking a History item runs it.
    w.drain_commands();
    w.send(Ev::HistoryItemChosen("q3".into()));
    assert_eq!(w.view().query, "q3");
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::RunLocalSearch { query, .. } if query == "q3"))
    );
    // Clearing the Query brings the Start panel back.
    w.send(Ev::QueryChanged("".into()));
    assert!(w.view().start_panel.is_some());
}

#[test]
fn leaving_a_saved_search_brings_back_the_databases_settings() {
    let mut w = single_with_stored();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    w.drain_commands();
    w.send(Ev::QueryChanged("foo".into()));
    assert_eq!(w.view().active_saved_search, None);
    // The Database's own settings are back, and nothing was written for that.
    let v = w.view();
    assert_eq!(v.view_mode, ViewMode::Details);
    assert_eq!(v.columns.last(), Some(&Column::Ext));
    assert!(!v.preview_open);
    assert_eq!(v.sort, Order::Ranked);
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| !matches!(c, Cmd::PersistViewSettings { .. } | Cmd::SaveSearch { .. }))
    );
    // The next change is stored over the Database's settings, not the Saved search's.
    w.send(Ev::PreviewToggled);
    let stored = persisted(&mut w);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].1.view, ViewMode::Details);
    assert_eq!(stored[0].1.optional_columns, [Column::Ext]);
    assert!(stored[0].1.preview_open);
    assert_eq!(stored[0].1.preview_width, 360);
}

#[test]
fn clearing_the_query_also_leaves_the_saved_search() {
    let mut w = single_with_stored();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.send(Ev::QueryChanged("".into()));
    assert_eq!(w.view().view_mode, ViewMode::Details);
    assert_eq!(w.view().active_saved_search, None);
}

#[test]
fn a_saved_search_chosen_while_the_load_is_pending_keeps_the_databases_answer() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::Opened);
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    // The answer arrives under the Saved search: it does not touch the screen.
    w.send(Ev::ViewSettingsLoaded {
        database: home(),
        settings: Some(stored_details()),
    });
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    assert!(w.view().preview_open);
    assert!(persisted(&mut w).is_empty());
    // Leaving the Saved search shows the Database's settings.
    w.send(Ev::QueryChanged("foo".into()));
    assert_eq!(w.view().view_mode, ViewMode::Details);
    assert_eq!(w.view().columns.last(), Some(&Column::Ext));
    assert!(!w.view().preview_open);
    assert!(persisted(&mut w).is_empty());
}

#[test]
fn edits_made_before_choosing_a_saved_search_merge_into_the_databases_answer() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::Opened);
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.send(Ev::PreviewToggled); // an edit during the load
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    w.send(Ev::ViewSettingsLoaded {
        database: home(),
        settings: Some(stored_details()),
    });
    // The merge differs from what is stored, so it is stored; the saved
    // view is not part of it.
    let stored = persisted(&mut w);
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].1.view, ViewMode::Details);
    assert_eq!(stored[0].1.optional_columns, [Column::Ext]);
    assert!(stored[0].1.preview_open);
    assert_eq!(stored[0].1.preview_width, 360);
    w.send(Ev::QueryChanged("foo".into()));
    assert_eq!(w.view().view_mode, ViewMode::Details);
    assert!(w.view().preview_open);
}

#[test]
fn changing_the_scope_leaves_the_saved_search_and_loads_the_new_databases_settings() {
    let mut w = SearchWindow::new(
        vec![Source::local("home"), Source::local("work")],
        Platform::default(),
    );
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    w.send(Ev::SourceToggled {
        source: SourceId::new("work"),
        checked: false,
    });
    assert_eq!(w.view().active_saved_search, None);
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::LoadViewSettings { database } if *database == home()))
    );
    w.send(Ev::ViewSettingsLoaded {
        database: home(),
        settings: Some(stored_details()),
    });
    assert_eq!(w.view().view_mode, ViewMode::Details);
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| !matches!(c, Cmd::SaveSearch { .. }))
    );
}

#[test]
fn account_searches_are_keyed_by_the_servers_id_and_names_may_repeat() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(7, "mine", "txt"), account(9, "mine", "report")],
        skipped: 0,
    });
    assert_eq!(w.view().sidebar.saved_searches.len(), 2);
    w.send(Ev::SavedSearchChosen(account(9, "mine", "report").key()));
    assert_eq!(w.view().query, "report");
    assert_eq!(
        w.view().active_saved_search,
        Some(account(9, "mine", "report").key())
    );
    // A change under it is an update of that id.
    w.drain_commands();
    w.send(Ev::ViewSwitched(ViewMode::List));
    let saved = saved_commands(&mut w);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, Some(9));
    assert_eq!(saved[0].query, "report");
}

#[test]
fn a_new_account_search_is_created_without_an_id_until_the_server_answers() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].id, None);
    // A change before the id is known is not sent as a second create...
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert!(saved_commands(&mut w).is_empty());
    // ...the answer brings the id, and then the change is sent as an update.
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(42),
    });
    let updated = saved_commands(&mut w);
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, Some(42));
    assert_eq!(updated[0].settings.view, ViewMode::List);
    assert_eq!(w.view().sidebar.saved_searches[0].id, Some(42));
    assert_eq!(w.view().active_saved_search.unwrap().id, Some(42));
    // Saving under the same name later updates that one.
    w.send(Ev::SaveSearchStored {
        key: updated[0].key(),
        id: Some(42),
    });
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    assert_eq!(saved_commands(&mut w)[0].id, Some(42));
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);
}

#[test]
fn unreachable_servers_are_not_save_targets() {
    let mut w = window();
    w.send(Ev::SourceHealthChanged {
        source: SourceId::new("media"),
        health: SourceHealth::Unreachable,
    });
    assert_eq!(w.view().save_targets, vec![SavedSearchStore::Local]);
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: srv(),
    });
    assert!(saved_commands(&mut w).is_empty());
}

#[test]
fn a_long_default_name_is_cut_to_the_servers_limit() {
    let mut w = window();
    let long = format!("a{}", "b".repeat(300));
    w.send(Ev::QueryChanged(long.clone()));
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: srv(),
    });
    let saved = saved_commands(&mut w);
    assert_eq!(saved[0].name.chars().count(), MAX_SAVED_SEARCH_NAME_CHARS);
    assert!(long.starts_with(&saved[0].name));
    assert_eq!(saved[0].query, long);
}

#[test]
fn a_failed_save_removes_a_new_entry_and_says_so() {
    let mut w = single_with_stored();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: SavedSearchStore::Local,
    });
    let mut sent = w.drain_commands();
    sent.retain(|c| matches!(c, Cmd::SaveSearch { .. }));
    let Some(Cmd::SaveSearch { search }) = sent.pop() else {
        panic!("no save sent")
    };
    w.send(Ev::SaveSearchFailed { key: search.key() });
    assert_eq!(w.view().sidebar.saved_searches, vec![photos()]);
    // The Database's own settings are back, and nothing is written for that.
    assert_eq!(w.view().view_mode, ViewMode::Details);
    assert!(persisted(&mut w).is_empty());
    assert_eq!(w.view().active_saved_search, None);
    assert_eq!(
        w.view().saved_search_notice.map(|m| m.id),
        Some("saved-search-save-failed")
    );
    // The notice goes with the next event.
    w.send(Ev::CursorMoved(1));
    assert_eq!(w.view().saved_search_notice, None);
}

#[test]
fn a_failed_save_restores_the_entry_it_replaced() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![photos()],
        skipped: 0,
    });
    w.send(Ev::SaveSearchRequested {
        name: Some("big photos".into()),
        store: SavedSearchStore::Local,
    });
    assert_eq!(w.view().sidebar.saved_searches[0].query, "txt");
    w.send(Ev::SaveSearchFailed {
        key: key_of(&photos()),
    });
    assert_eq!(w.view().sidebar.saved_searches, vec![photos()]);
}

#[test]
fn saving_makes_the_new_saved_search_the_one_in_use() {
    let mut w = single();
    w.send(Ev::SaveSearchRequested {
        name: Some("mine".into()),
        store: SavedSearchStore::Local,
    });
    let key = w.view().sidebar.saved_searches[0].key();
    assert_eq!(w.view().active_saved_search, Some(key.clone()));
    w.send(Ev::SaveSearchStored { key, id: None });
    w.drain_commands();
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(saved_commands(&mut w)[0].settings.view, ViewMode::List);
}

#[test]
fn saving_while_the_databases_settings_load_parks_the_answer() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("txt".into()));
    w.send(Ev::Opened);
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.drain_commands();
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: SavedSearchStore::Local,
    });
    // It saves what is shown...
    let saved = saved_commands(&mut w);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].settings.view, ViewMode::List);
    // ...and the Database's answer waits behind the Saved search.
    w.send(Ev::ViewSettingsLoaded {
        database: home(),
        settings: Some(stored_details()),
    });
    assert_eq!(w.view().view_mode, ViewMode::List);
    w.send(Ev::QueryChanged("foo".into()));
    assert_eq!(w.view().view_mode, ViewMode::List); // the edit made during the load wins
    assert_eq!(w.view().columns.last(), Some(&Column::Ext));
}

#[test]
fn entries_the_host_could_not_read_are_counted_in_the_skipped_notice() {
    use locate64_core::search_window::MessageArg;
    let mut w = window();
    let blank = SavedSearch {
        name: "blank".into(),
        query: " ".into(),
        ..photos()
    };
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![blank, photos()],
        skipped: 2,
    });
    let notice = w
        .view()
        .saved_search_notice
        .expect("says some were skipped");
    assert_eq!(notice.id, "saved-search-skipped");
    assert_eq!(notice.args, vec![("count", MessageArg::Number(3))]);
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![],
        skipped: 1,
    });
    let notice = w
        .view()
        .saved_search_notice
        .expect("an unreadable file too");
    assert_eq!(notice.args, vec![("count", MessageArg::Number(1))]);
}

#[test]
fn loaded_searches_with_a_blank_or_malformed_query_are_skipped() {
    let mut w = window();
    let blank = SavedSearch {
        name: "blank".into(),
        query: "  ".into(),
        ..photos()
    };
    let bad = SavedSearch {
        name: "bad".into(),
        query: "size:".into(),
        ..photos()
    };
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![blank, bad.clone(), photos()],
        skipped: 0,
    });
    assert_eq!(w.view().sidebar.saved_searches, vec![photos()]);
    let notice = w
        .view()
        .saved_search_notice
        .expect("says some were skipped");
    assert_eq!(notice.id, "saved-search-skipped");
    // Choosing a skipped one runs nothing.
    w.send(Ev::SavedSearchChosen(bad.key()));
    assert_eq!(w.view().query, "txt");
    assert_eq!(w.view().active_saved_search, None);
    assert_eq!(
        w.view().saved_search_notice.map(|m| m.id),
        Some("saved-search-unavailable")
    );
}

#[test]
fn reloading_the_saved_search_in_use_applies_its_changed_settings() {
    let mut w = single_with_stored();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    let mut changed = photos();
    changed.settings.view = ViewMode::List;
    changed.settings.preview_open = false;
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![changed],
        skipped: 0,
    });
    assert_eq!(w.view().view_mode, ViewMode::List);
    assert!(!w.view().preview_open);
    assert_eq!(w.view().active_saved_search, Some(key_of(&photos())));
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| !matches!(c, Cmd::PersistViewSettings { .. } | Cmd::SaveSearch { .. }))
    );
}

#[test]
fn reloading_without_the_saved_search_in_use_leaves_it() {
    let mut w = single_with_stored();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.drain_commands();
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![],
        skipped: 0,
    });
    assert_eq!(w.view().active_saved_search, None);
    assert_eq!(w.view().view_mode, ViewMode::Details);
    // Showing the Database's own settings again writes nothing.
    assert!(persisted(&mut w).is_empty());
}

#[test]
fn a_change_held_for_the_servers_id_is_sent_even_after_the_saved_search_ends() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    w.send(Ev::ViewSwitched(ViewMode::List)); // held
    w.send(Ev::QueryChanged("other".into())); // the Saved search ends
    assert_eq!(w.view().active_saved_search, None);
    assert!(saved_commands(&mut w).is_empty());
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(5),
    });
    let updated = saved_commands(&mut w);
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, Some(5));
    assert_eq!(updated[0].settings.view, ViewMode::List);
    assert_eq!(updated[0].query, "txt");
}

#[test]
fn saving_the_same_account_name_twice_before_the_id_is_one_create() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("x".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    w.send(Ev::QueryChanged("report".into()));
    w.send(Ev::SaveSearchRequested {
        name: Some("x".into()),
        store: srv(),
    });
    assert!(saved_commands(&mut w).is_empty());
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(3),
    });
    let updated = saved_commands(&mut w);
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, Some(3));
    assert_eq!(updated[0].query, "report");
}

#[test]
fn a_reload_keeps_the_entry_whose_create_is_in_flight() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(1, "older", "report")],
        skipped: 0,
    });
    let names: Vec<String> = w
        .view()
        .sidebar
        .saved_searches
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"fresh".to_string()));
    assert_eq!(w.view().active_saved_search, Some(created[0].key()));
}

#[test]
fn an_id_for_an_entry_a_reload_already_listed_does_not_duplicate_it() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    // The reload already lists what the Server created.
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(7, "fresh", "txt")],
        skipped: 0,
    });
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(7),
    });
    let listed = w.view().sidebar.saved_searches;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, Some(7));
    assert_eq!(w.view().active_saved_search.unwrap().id, Some(7));
}

#[test]
fn a_reload_during_an_update_keeps_the_pending_version() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(9, "mine", "txt")],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(account(9, "mine", "txt").key()));
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(saved_commands(&mut w).len(), 1);
    // A reload with the old version arrives before the update's answer.
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(9, "mine", "txt")],
        skipped: 0,
    });
    assert_eq!(w.view().view_mode, ViewMode::List);
    assert_eq!(
        w.view().sidebar.saved_searches[0].settings.view,
        ViewMode::List
    );
}

#[test]
fn a_local_create_with_a_held_change_that_fails_leaves_nothing_behind() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("a".into()),
        store: SavedSearchStore::Local,
    });
    let created = saved_commands(&mut w);
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert!(saved_commands(&mut w).is_empty());
    w.send(Ev::SaveSearchFailed {
        key: created[0].key(),
    });
    assert!(w.view().sidebar.saved_searches.is_empty());
    assert!(saved_commands(&mut w).is_empty());
}

#[test]
fn a_failed_change_goes_back_to_the_last_confirmed_version() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("a".into()),
        store: SavedSearchStore::Local,
    });
    let created = saved_commands(&mut w);
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: None,
    });
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(saved_commands(&mut w).len(), 1);
    w.send(Ev::SaveSearchFailed {
        key: created[0].key(),
    });
    let listed = w.view().sidebar.saved_searches;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].settings.view, ViewMode::Details);
    // A late failure for something already answered changes nothing.
    w.send(Ev::SaveSearchFailed {
        key: created[0].key(),
    });
    assert_eq!(w.view().sidebar.saved_searches, listed);
    assert_eq!(w.view().saved_search_notice, None);
}

fn loaded_local(name: &str, query: &str) -> SavedSearch {
    SavedSearch {
        name: name.into(),
        store: SavedSearchStore::Local,
        query: query.into(),
        settings: ViewSettings::default(),
        id: None,
    }
}

#[test]
fn a_failed_update_goes_back_to_the_version_a_reload_brought() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(9, "mine", "txt")],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(account(9, "mine", "txt").key()));
    w.send(Ev::ViewSwitched(ViewMode::List));
    assert_eq!(saved_commands(&mut w).len(), 1);
    let mut v2 = account(9, "mine", "txt");
    v2.settings.view = ViewMode::Thumbnails;
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![v2.clone()],
        skipped: 0,
    });
    w.send(Ev::SaveSearchFailed { key: v2.key() });
    assert_eq!(w.view().sidebar.saved_searches, vec![v2]);
}

#[test]
fn a_failed_create_keeps_the_entry_a_reload_already_listed() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("a".into()),
        store: SavedSearchStore::Local,
    });
    let created = saved_commands(&mut w);
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![loaded_local("a", "report")],
        skipped: 0,
    });
    w.send(Ev::SaveSearchFailed {
        key: created[0].key(),
    });
    assert_eq!(
        w.view().sidebar.saved_searches,
        vec![loaded_local("a", "report")]
    );
}

#[test]
fn a_failed_update_after_a_create_with_a_held_change_goes_back_to_the_created_version() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("x".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    w.send(Ev::ViewSwitched(ViewMode::List));
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(4),
    });
    let updated = saved_commands(&mut w);
    assert_eq!(updated[0].id, Some(4));
    w.send(Ev::SaveSearchFailed {
        key: updated[0].key(),
    });
    let listed = w.view().sidebar.saved_searches;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, Some(4));
    assert_eq!(listed[0].settings.view, ViewMode::Details);
}

#[test]
fn two_saved_searches_can_be_pending_at_once() {
    let mut w = window();
    for name in ["a", "b"] {
        w.send(Ev::SaveSearchRequested {
            name: Some(name.into()),
            store: SavedSearchStore::Local,
        });
    }
    let sent = saved_commands(&mut w);
    assert_eq!(sent.len(), 2);
    w.send(Ev::SaveSearchFailed { key: sent[0].key() });
    let names: Vec<String> = w
        .view()
        .sidebar
        .saved_searches
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, ["b"]);
    w.send(Ev::SaveSearchStored {
        key: sent[1].key(),
        id: None,
    });
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);
}

#[test]
fn a_create_failing_after_another_saved_search_was_chosen_leaves_that_one_in_use() {
    let mut w = single_with_stored();
    w.send(Ev::SaveSearchRequested {
        name: Some("a".into()),
        store: SavedSearchStore::Local,
    });
    let created = saved_commands(&mut w);
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    w.send(Ev::SaveSearchFailed {
        key: created[0].key(),
    });
    assert_eq!(w.view().active_saved_search, Some(key_of(&photos())));
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    assert_eq!(w.view().sidebar.saved_searches, vec![photos()]);
    // Leaving still brings back the Database's settings.
    w.send(Ev::QueryChanged("foo".into()));
    assert_eq!(w.view().view_mode, ViewMode::Details);
}

#[test]
fn between_a_reload_and_the_ack_the_entry_is_listed_twice() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(7, "fresh", "txt")],
        skipped: 0,
    });
    // Ours has no id yet, the loaded copy has: two entries until the ack.
    assert_eq!(w.view().sidebar.saved_searches.len(), 2);
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(7),
    });
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);
}

#[test]
fn a_loaded_copy_with_its_own_pending_update_merges_into_one_entry_and_one_update() {
    let mut w = window();
    w.send(Ev::SaveSearchRequested {
        name: Some("fresh".into()),
        store: srv(),
    });
    let created = saved_commands(&mut w);
    w.send(Ev::ViewSwitched(ViewMode::List)); // held on ours
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(7, "fresh", "txt")],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(account(7, "fresh", "txt").key()));
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    let loaded_update = saved_commands(&mut w);
    assert_eq!(loaded_update.len(), 1);
    // The create is answered: one entry remains, holding our latest version.
    w.send(Ev::SaveSearchStored {
        key: created[0].key(),
        id: Some(7),
    });
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);
    assert!(saved_commands(&mut w).is_empty());
    // When the other update is answered, the entry is sent once more.
    w.send(Ev::SaveSearchStored {
        key: loaded_update[0].key(),
        id: Some(7),
    });
    let last = saved_commands(&mut w);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].id, Some(7));
    assert_eq!(last[0].settings.view, ViewMode::List);
}

#[test]
fn saving_a_name_that_several_account_entries_share_updates_the_one_in_use() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(7, "mine", "txt"), account(9, "mine", "report")],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(account(9, "mine", "report").key()));
    w.send(Ev::SaveSearchRequested {
        name: Some("mine".into()),
        store: srv(),
    });
    let saved = saved_commands(&mut w);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, Some(9));
}

#[test]
fn a_reload_refreshes_the_name_of_the_saved_search_in_use() {
    let mut w = window();
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(9, "mine", "txt")],
        skipped: 0,
    });
    w.send(Ev::SavedSearchChosen(account(9, "mine", "txt").key()));
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(9, "renamed", "txt")],
        skipped: 0,
    });
    assert_eq!(
        w.view().active_saved_search,
        Some(account(9, "renamed", "txt").key())
    );
}

#[test]
fn the_star_is_enabled_only_for_a_runnable_query_with_a_place_to_store_it() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    assert!(!w.view().can_save, "start panel");
    w.send(Ev::QueryChanged("txt".into()));
    assert!(w.view().can_save);
    w.send(Ev::QueryChanged("(".into()));
    assert!(!w.view().can_save, "malformed");
    let mut none = SearchWindow::new(vec![], Platform::default());
    none.send(Ev::QueryChanged("txt".into()));
    assert!(none.view().can_save, "local is always a target");
}

#[test]
fn the_skipped_notice_comes_again_only_when_the_count_changes() {
    let mut w = window();
    let blank = SavedSearch {
        name: "blank".into(),
        query: " ".into(),
        ..photos()
    };
    let load = |w: &mut SearchWindow, skipped: u64| {
        w.send(Ev::SavedSearchesLoaded {
            store: SavedSearchStore::Local,
            searches: vec![blank.clone(), photos()],
            skipped,
        });
        w.view().saved_search_notice.map(|n| n.id)
    };
    assert_eq!(load(&mut w, 1), Some("saved-search-skipped"));
    // the same list read again (a refetch): nothing new to tell
    assert_eq!(load(&mut w, 1), None);
    assert_eq!(load(&mut w, 2), Some("saved-search-skipped"));
}

#[test]
fn a_user_with_no_databases_on_a_server_keeps_their_account_saved_searches() {
    let mut w = SearchWindow::new(Vec::new(), Platform::default());
    w.send(Ev::SavedSearchesLoaded {
        store: srv(),
        searches: vec![account(7, "mine", "txt")],
        skipped: 0,
    });
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);
}

#[test]
fn navigating_to_another_query_ends_a_saved_search_and_gives_the_databases_layout_back() {
    let mut w = single_with_stored();
    w.send(Ev::SavedSearchChosen(key_of(&photos())));
    assert_eq!(w.view().view_mode, ViewMode::Thumbnails);
    w.drain_commands();
    w.send(Ev::WindowStateNavigated {
        state: "q=txt&view=thumbs".into(),
    });
    let v = w.view();
    assert_eq!(v.active_saved_search, None);
    assert_eq!(v.view_mode, ViewMode::Details);
    assert!(v.columns.contains(&Column::Ext));
    assert!(persisted(&mut w).is_empty());
}
