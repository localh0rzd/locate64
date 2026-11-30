//! The phone layout of the search window (search-window/17, pass C): no
//! Details table, and Sources and Preview as sheets of which one shows at a
//! time. A phone is a platform input; native is unaffected.
use locate64_core::search_window::{
    Chip, Focus, Key, Modifiers, Platform, SavedSearch, SavedSearchKey, SavedSearchStore,
    SearchWindow, SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Sheet, Source, SourceId,
    ViewMode, ViewSettings,
};

fn phone_platform() -> Platform {
    Platform {
        web: true,
        phone: true,
        ..Platform::default()
    }
}

fn window(platform: Platform) -> SearchWindow {
    SearchWindow::new(vec![Source::server("media", "srv", "Media")], platform)
}

fn phone() -> SearchWindow {
    window(phone_platform())
}

fn desktop() -> SearchWindow {
    window(Platform {
        web: true,
        ..Platform::default()
    })
}

const NONE: Modifiers = Modifiers {
    ctrl: false,
    shift: false,
    alt: false,
    meta: false,
};

fn press(w: &mut SearchWindow, key: Key) {
    w.send(Ev::KeyPressed {
        key,
        modifiers: NONE,
    });
}

fn ctrl(w: &mut SearchWindow, c: char) {
    w.send(Ev::KeyPressed {
        key: Key::Char(c),
        modifiers: Modifiers { ctrl: true, ..NONE },
    });
}

fn persisted(w: &mut SearchWindow) -> Vec<ViewSettings> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::PersistViewSettings { settings, .. } => Some(settings),
            _ => None,
        })
        .collect()
}

#[test]
fn a_phone_starts_with_no_sheet_open_and_a_desktop_has_none_at_all() {
    let v = phone().view();
    assert!(v.phone);
    assert_eq!(v.sheet, None);
    assert!(v.sidebar.collapsed);
    assert!(!v.preview_open);
    assert_eq!(v.view_modes, vec![ViewMode::List, ViewMode::Thumbnails]);

    let v = desktop().view();
    assert!(!v.phone);
    assert_eq!(v.sheet, None);
    assert!(!v.sidebar.collapsed, "the desktop sidebar is open");
    assert_eq!(
        v.view_modes,
        vec![ViewMode::Details, ViewMode::List, ViewMode::Thumbnails]
    );
}

#[test]
fn opening_one_sheet_closes_the_other_and_toggling_closes_it() {
    let mut w = phone();
    w.send(Ev::SidebarToggled);
    let v = w.view();
    assert_eq!(v.sheet, Some(Sheet::Sources));
    assert!(!v.sidebar.collapsed);
    assert!(!v.preview_open);

    w.send(Ev::PreviewToggled);
    let v = w.view();
    assert_eq!(v.sheet, Some(Sheet::Preview));
    assert!(v.preview_open);
    assert!(v.sidebar.collapsed);

    w.send(Ev::PreviewToggled);
    assert_eq!(w.view().sheet, None);
    w.send(Ev::SidebarToggled);
    w.send(Ev::SidebarToggled);
    assert_eq!(w.view().sheet, None);
}

#[test]
fn escape_closes_the_open_sheet_before_anything_else() {
    let mut w = phone();
    w.send(Ev::SidebarToggled);
    press(&mut w, Key::Escape);
    assert_eq!(w.view().sheet, None);
    w.send(Ev::PreviewToggled);
    press(&mut w, Key::Escape);
    assert_eq!(w.view().sheet, None);
    assert!(!w.view().preview_open);
}

#[test]
fn an_open_sheet_has_the_focus_and_closing_gives_it_back_without_leaving_it_in_the_panel() {
    let mut w = phone();
    w.send(Ev::FocusChanged(Focus::Results));
    w.send(Ev::SidebarToggled);
    assert_eq!(
        w.view().focus,
        Focus::Panel,
        "the sheet, not the Query (no soft keyboard)"
    );
    // switching sheets keeps where the focus came from
    w.send(Ev::PreviewToggled);
    assert_eq!(w.view().focus, Focus::Panel);
    press(&mut w, Key::Escape);
    assert_eq!(w.view().focus, Focus::Results);

    // opened from the Panel itself: closing never leaves the focus there
    let mut w = phone();
    w.send(Ev::FocusChanged(Focus::Panel));
    w.send(Ev::SidebarToggled);
    press(&mut w, Key::Escape);
    assert_eq!(w.view().focus, Focus::Results);
}

// A focus in the Query raises a phone's soft keyboard: only a tap on the
// field, typing, or Ctrl+L may put it there.
#[test]
fn a_phone_does_not_focus_the_query_by_itself() {
    assert_eq!(phone().view().focus, Focus::Results, "not on open");
    assert_eq!(desktop().view().focus, Focus::Query);

    // not when a sheet closes, even if the User had been in the Query before
    for close in [
        |w: &mut SearchWindow| press(w, Key::Escape),
        |w: &mut SearchWindow| w.send(Ev::SheetClosed(Sheet::Sources)),
        |w: &mut SearchWindow| w.send(Ev::SidebarToggled),
    ] {
        let mut w = phone();
        w.send(Ev::FocusChanged(Focus::Query));
        w.send(Ev::SidebarToggled);
        close(&mut w);
        assert_eq!(w.view().sheet, None);
        assert_eq!(w.view().focus, Focus::Results);
    }
    // a desktop gives it back as before
    let mut d = desktop();
    d.send(Ev::FocusChanged(Focus::Query));
    d.send(Ev::SidebarToggled);
    d.send(Ev::SidebarToggled);
    assert_eq!(d.view().focus, Focus::Query);

    // a layout that becomes a phone's moves the focus out of the Query
    let mut w = desktop();
    assert_eq!(w.view().focus, Focus::Query);
    w.send(Ev::PhoneLayoutChanged(true));
    assert_eq!(w.view().focus, Focus::Results);

    // the User asking for it still works
    ctrl(&mut w, 'l');
    assert_eq!(w.view().focus, Focus::Query);
    let mut w = phone();
    w.send(Ev::FocusChanged(Focus::Query));
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn while_a_sheet_is_open_keys_that_would_move_the_focus_to_the_query_are_not_claimed() {
    let mut w = phone();
    w.send(Ev::SidebarToggled);
    let ctrl_l = Modifiers { ctrl: true, ..NONE };
    assert!(!w.claims_key(Key::Char('l'), ctrl_l));
    assert!(!w.claims_key(Key::Char('x'), NONE));
    ctrl(&mut w, 'l');
    press(&mut w, Key::Char('x'));
    let v = w.view();
    assert_eq!(
        v.sheet,
        Some(Sheet::Sources),
        "the sheet stays with the focus"
    );
    assert_eq!(v.focus, Focus::Panel);
    assert_eq!(v.query, "");

    // closed, they work again
    press(&mut w, Key::Escape);
    assert!(w.claims_key(Key::Char('l'), ctrl_l));
    ctrl(&mut w, 'l');
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn escape_in_the_panel_goes_to_the_query_on_a_desktop_and_to_the_results_on_a_phone() {
    let mut d = desktop();
    d.send(Ev::FocusChanged(Focus::Panel));
    press(&mut d, Key::Escape);
    assert_eq!(d.view().focus, Focus::Query);

    let mut p = phone();
    p.send(Ev::FocusChanged(Focus::Panel));
    press(&mut p, Key::Escape);
    assert_eq!(
        p.view().focus,
        Focus::Results,
        "never into the Query: that raises the keyboard"
    );
}

#[test]
fn closing_a_sheet_twice_is_harmless_and_a_stale_close_leaves_another_sheet_open() {
    let mut w = phone();
    w.send(Ev::SidebarToggled);
    w.send(Ev::SheetClosed(Sheet::Sources));
    w.send(Ev::SheetClosed(Sheet::Sources));
    assert_eq!(w.view().sheet, None);

    w.send(Ev::PreviewToggled);
    w.send(Ev::SheetClosed(Sheet::Sources));
    assert_eq!(w.view().sheet, Some(Sheet::Preview));
}

#[test]
fn a_phone_does_not_change_what_is_stored_for_the_database() {
    let mut w = phone();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("media"),
        settings: Some(ViewSettings {
            view: ViewMode::Details,
            preview_open: true,
            ..ViewSettings::default()
        }),
    });
    let v = w.view();
    assert_eq!(v.view_mode, ViewMode::List, "Details is shown as List");
    assert_eq!(
        v.sheet, None,
        "a stored open Preview does not cover a phone"
    );
    assert!(persisted(&mut w).is_empty(), "nothing is written back");

    // opening and closing the Preview sheet writes nothing either
    w.send(Ev::PreviewToggled);
    w.send(Ev::PreviewToggled);
    assert!(persisted(&mut w).is_empty());

    // choosing Details on a phone stores Details, as on a desktop, and still shows a List
    w.send(Ev::ViewSwitched(ViewMode::Thumbnails));
    w.send(Ev::ViewSwitched(ViewMode::Details));
    ctrl(&mut w, '3');
    ctrl(&mut w, '1');
    assert_eq!(w.view().view_mode, ViewMode::List);
    let stored = persisted(&mut w);
    assert_eq!(stored.last().map(|s| s.view), Some(ViewMode::Details));
    assert!(
        stored.iter().all(|s| s.preview_open),
        "preview_open stays as it was stored"
    );
}

#[test]
fn settings_that_arrive_while_a_sheet_is_open_leave_it_open() {
    let mut w = phone();
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::PreviewToggled);
    w.send(Ev::ViewSettingsLoaded {
        database: SourceId::new("media"),
        settings: Some(ViewSettings {
            preview_open: false,
            ..ViewSettings::default()
        }),
    });
    assert_eq!(w.view().sheet, Some(Sheet::Preview));
    assert!(w.view().preview_open);
}

#[test]
fn the_layout_can_change_while_the_window_stays_open() {
    let mut w = desktop();
    w.send(Ev::QueryChanged("beach".into()));
    w.send(Ev::SidebarToggled); // the desktop sidebar is now collapsed
    assert!(w.view().sidebar.collapsed);

    w.send(Ev::PhoneLayoutChanged(true));
    let v = w.view();
    assert!(v.phone);
    assert_eq!(v.sheet, None);
    assert_eq!(v.query, "beach", "the session survives");
    assert_eq!(v.view_modes, vec![ViewMode::List, ViewMode::Thumbnails]);
    w.send(Ev::SidebarToggled);
    assert_eq!(w.view().sheet, Some(Sheet::Sources));

    w.send(Ev::PhoneLayoutChanged(false));
    let v = w.view();
    assert!(!v.phone);
    assert_eq!(v.sheet, None);
    assert!(v.sidebar.collapsed, "the desktop's own state comes back");
    assert_ne!(v.focus, Focus::Panel);
    assert_eq!(v.query, "beach");
    // telling it the same thing again changes nothing
    w.send(Ev::PhoneLayoutChanged(false));
    assert!(!w.view().phone);
}

// A Query the program replaces (a chip, History, a Saved search) is not the
// User typing: on a phone it must not raise the keyboard.
#[test]
fn a_query_replaced_by_the_program_keeps_a_phones_focus_out_of_the_query() {
    let mut w = phone();
    w.send(Ev::ChipSet {
        chip: Chip::Ext,
        value: "jpg".into(),
    });
    assert_eq!(w.view().query, "ext:jpg");
    assert_eq!(w.view().focus, Focus::Results);
    w.send(Ev::ChipCleared(Chip::Ext));
    assert_eq!(w.view().query, "");
    assert_eq!(w.view().focus, Focus::Results);

    w.send(Ev::HistoryLoaded(vec!["old search".into()]));
    w.send(Ev::HistoryItemChosen("old search".into()));
    assert_eq!(w.view().query, "old search");
    assert_eq!(w.view().focus, Focus::Results);

    // an accepted suggestion is the program writing too
    w.send(Ev::QueryChanged("si".into()));
    w.send(Ev::QueryBlurred);
    assert_eq!(w.view().focus, Focus::Results);
    w.send(Ev::SuggestionAccepted("size:".into()));
    assert_eq!(w.view().query, "size:");
    assert_eq!(w.view().focus, Focus::Results);

    // typing is the User's: the Query has the focus then
    w.send(Ev::QueryChanged("typed".into()));
    assert_eq!(w.view().focus, Focus::Query);
    // and so is a character typed on a hardware keyboard while the results have the focus
    w.send(Ev::FocusChanged(Focus::Results));
    press(&mut w, Key::Char('x'));
    assert_eq!(w.view().query, "typedx");
    assert_eq!(w.view().focus, Focus::Query);
}

#[test]
fn on_a_desktop_the_program_replacing_the_query_still_focuses_it() {
    let mut d = desktop();
    d.send(Ev::FocusChanged(Focus::Results));
    d.send(Ev::ChipSet {
        chip: Chip::Ext,
        value: "jpg".into(),
    });
    assert_eq!(d.view().focus, Focus::Query);
}

#[test]
fn choosing_a_saved_search_from_the_sources_sheet_closes_it_with_the_focus_on_the_results() {
    let mut w = phone();
    let saved = SavedSearch {
        name: "Pics".into(),
        store: SavedSearchStore::Local,
        query: "ext:jpg".into(),
        settings: ViewSettings::default(),
        id: None,
    };
    w.send(Ev::SavedSearchesLoaded {
        store: SavedSearchStore::Local,
        searches: vec![saved],
        skipped: 0,
    });
    w.send(Ev::SidebarToggled);
    assert_eq!(w.view().sheet, Some(Sheet::Sources));
    w.send(Ev::SavedSearchChosen(SavedSearchKey {
        store: SavedSearchStore::Local,
        name: "Pics".into(),
        id: None,
    }));
    let v = w.view();
    assert_eq!(v.query, "ext:jpg");
    assert_eq!(v.sheet, None);
    assert_eq!(v.focus, Focus::Results);
}

#[test]
fn a_phone_whose_query_loses_the_focus_does_not_get_it_back() {
    let mut w = phone();
    w.send(Ev::FocusChanged(Focus::Query));
    w.send(Ev::QueryBlurred);
    assert_eq!(w.view().focus, Focus::Results);

    // the focus had already gone to a sheet: a blur that follows is old news
    w.send(Ev::FocusChanged(Focus::Query));
    w.send(Ev::SidebarToggled);
    w.send(Ev::QueryBlurred);
    assert_eq!(w.view().focus, Focus::Panel);

    // a desktop keeps the Query as the place the focus belongs
    let mut d = desktop();
    d.send(Ev::QueryBlurred);
    assert_eq!(d.view().focus, Focus::Query);
}
