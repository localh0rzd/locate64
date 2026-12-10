//! The search window as the Guest (guest-access/04): no account features, a
//! header with "Guest" and Sign in, local history and Saved searches, and a
//! 429 turned into a status message.
use crate::common::*;
use locate64_core::search_window::{
    Header, MessageArg, Platform, SavedSearch, SavedSearchStore, SearchWindow,
    SearchWindowCommand as Cmd, SearchWindowEvent as Ev, Source, SourceHealth, SourceId,
    UserMenuItem, ViewSettings, Viewer,
};
use locate64_core::{Hit, Index, Query};

fn srv() -> SourceId {
    SourceId::new("media")
}

fn window(viewer: Viewer) -> SearchWindow {
    SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            viewer,
            server_name: Some("Public".into()),
            ..Platform::default()
        },
    )
}

fn started(w: &mut SearchWindow, text: &str) -> u64 {
    w.send(Ev::QueryChanged(text.into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::ServerPauseElapsed { generation: 1 });
    w.drain_commands();
    1
}

fn header(w: &SearchWindow) -> Header {
    w.view().header.expect("a web header")
}

#[test]
fn the_guests_header_says_guest_and_offers_sign_in_instead_of_the_user_menu() {
    let guest = header(&window(Viewer::Guest));
    assert!(guest.guest);
    assert_eq!(guest.user_menu, vec![UserMenuItem::SignIn]);
    assert_eq!(guest.server_name.as_deref(), Some("Public"));
    assert_eq!(guest.languages.len(), 2, "the language picker stays");

    let user = header(&window(Viewer::User));
    assert!(!user.guest);
    assert_eq!(
        user.user_menu,
        vec![
            UserMenuItem::Account,
            UserMenuItem::AccountSavedSearches,
            UserMenuItem::SignOut
        ]
    );
}

#[test]
fn the_guest_can_choose_sign_in_but_no_account_item() {
    let mut w = window(Viewer::Guest);
    for item in [
        UserMenuItem::Account,
        UserMenuItem::AccountSavedSearches,
        UserMenuItem::SignOut,
    ] {
        w.send(Ev::UserMenuItemChosen { item, server: None });
    }
    assert!(w.drain_commands().is_empty());
    w.send(Ev::UserMenuItemChosen {
        item: UserMenuItem::SignIn,
        server: None,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenSettings {
            category: Some(locate64_core::settings_window::SettingsCategory::SignIn)
        }]
    );
}

#[test]
fn a_user_cannot_choose_sign_in() {
    let mut w = window(Viewer::User);
    w.send(Ev::UserMenuItemChosen {
        item: UserMenuItem::SignIn,
        server: None,
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_guest_saves_searches_only_locally_and_ignores_an_account() {
    let mut w = window(Viewer::Guest);
    w.send(Ev::QueryChanged("txt".into()));
    w.drain_commands();
    assert_eq!(w.view().save_targets, vec![SavedSearchStore::Local]);
    let account = SavedSearchStore::Account {
        server: "srv".into(),
    };
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: account.clone(),
    });
    assert!(w.drain_commands().is_empty(), "no account to save to");
    w.send(Ev::SavedSearchesLoaded {
        store: account.clone(),
        searches: vec![SavedSearch {
            name: "a".into(),
            store: account,
            query: "x".into(),
            settings: ViewSettings::default(),
            id: Some(1),
        }],
        skipped: 0,
    });
    assert!(w.view().sidebar.saved_searches.is_empty());
    w.send(Ev::SaveSearchRequested {
        name: None,
        store: SavedSearchStore::Local,
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::SaveSearch { .. })),
        "a local Saved search is stored by the host"
    );
}

#[test]
fn the_guest_gets_no_update_controls_even_if_the_host_calls_it_an_admin() {
    let mut w = window(Viewer::Guest);
    w.send(Ev::ServerAdminChanged {
        server: "srv".into(),
        admin: true,
    });
    let row = w.view().sidebar.rows.remove(0);
    assert!(!row.update.can_start && !row.update.can_stop);
    assert!(!w.view().sidebar.can_update_all);
}

#[test]
fn a_429_becomes_a_status_message_with_the_retry_time_and_the_source_stays_reachable() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "txt");
    w.send(Ev::ServerSearchRateLimited {
        generation: g,
        source: srv(),
        retry_after_secs: 17,
    });
    let v = w.view();
    let m = v.rate_limited.expect("a message");
    assert_eq!(m.id, "status-rate-limited");
    assert_eq!(m.args, [("seconds", MessageArg::Number(17))]);
    assert!(v.warning.is_none(), "the Server answered: not unreachable");
    assert!(v.rows.is_empty());
    assert!(!v.complete, "a limited search is not a complete one");
    assert!(v.status.is_some(), "the search is over");
}

#[test]
fn the_rate_limit_message_goes_with_the_next_search() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "txt");
    w.send(Ev::ServerSearchRateLimited {
        generation: g,
        source: srv(),
        retry_after_secs: 5,
    });
    assert!(w.view().rate_limited.is_some());
    w.send(Ev::QueryChanged("txt2".into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 2 });
    w.send(Ev::ServerPauseElapsed { generation: 2 });
    w.send(Ev::ServerPageReceived {
        generation: 2,
        source: srv(),
        offset: 0,
        hits: Vec::new(),
        total: 0,
        capped: false,
    });
    assert!(w.view().rate_limited.is_none());
}

#[test]
fn a_late_429_for_an_old_search_is_ignored() {
    let mut w = window(Viewer::Guest);
    started(&mut w, "txt");
    // a new Query starts generation 2; the answer for generation 1 is old
    w.send(Ev::QueryChanged("txt2".into()));
    w.drain_commands();
    w.send(Ev::DebounceElapsed { generation: 2 });
    w.send(Ev::ServerPauseElapsed { generation: 2 });
    w.drain_commands();
    w.send(Ev::ServerSearchRateLimited {
        generation: 1,
        source: srv(),
        retry_after_secs: 5,
    });
    assert!(w.view().rate_limited.is_none());
    // generation 2 is still awaited: its page is taken
    w.send(page(2, found()));
    assert_eq!(w.view().rows.len(), 1);
}

fn found() -> Vec<Hit> {
    let index: Index = index_of([dir("/d", 1), file("/d/f-a", 1, 1)]);
    index.search(&Query::parse("f-").unwrap())
}

fn page(generation: u64, hits: Vec<Hit>) -> Ev {
    Ev::ServerPageReceived {
        generation,
        source: srv(),
        offset: 0,
        total: hits.len() as u64,
        hits,
        capped: false,
    }
}

fn limited(generation: u64) -> Ev {
    Ev::ServerSearchRateLimited {
        generation,
        source: srv(),
        retry_after_secs: 9,
    }
}

fn server_searches(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, Cmd::StartServerSearch { .. }))
        .count()
}

#[test]
fn a_successful_rerun_of_the_same_query_clears_the_429() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "f-");
    w.send(limited(g));
    assert!(w.view().rate_limited.is_some());
    w.send(Ev::IndexUpdated { source: srv() });
    assert_eq!(server_searches(&w.drain_commands()), 1);
    assert!(w.view().rate_limited.is_none(), "the re-run is under way");
    w.send(page(g, found()));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    let v = w.view();
    assert!(v.rate_limited.is_none());
    assert!(v.complete, "no leftover incomplete flag");
}

#[test]
fn enter_searches_again_after_a_429() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "f-");
    w.send(limited(g));
    w.drain_commands();
    w.send(Ev::EnterPressed);
    assert_eq!(server_searches(&w.drain_commands()), 1);
    assert!(w.view().rate_limited.is_none());
}

#[test]
fn enter_does_not_repeat_a_search_that_was_not_limited() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "f-");
    w.send(page(g, found()));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    w.drain_commands();
    w.send(Ev::EnterPressed);
    assert_eq!(server_searches(&w.drain_commands()), 0);
}

#[test]
fn a_limited_source_does_not_make_a_no_hits_notice() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "f-");
    w.send(limited(g));
    let v = w.view();
    assert!(v.rate_limited.is_some());
    assert!(v.notice.is_none(), "{:?}", v.notice);
}

#[test]
fn a_429_means_the_server_answered_and_held_hits_stay_on_a_refresh() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "f-");
    w.send(page(g, found()));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    w.send(Ev::IndexUpdated { source: srv() });
    assert_eq!(server_searches(&w.drain_commands()), 1, "the re-run");
    // the Server is thought unreachable while the re-run is out
    w.send(Ev::SourceHealthChanged {
        source: srv(),
        health: SourceHealth::Unreachable,
    });
    assert_eq!(w.view().sidebar.rows[0].health, SourceHealth::Unreachable);
    w.send(limited(g));
    assert_eq!(w.view().sidebar.rows[0].health, SourceHealth::Reachable);
    assert_eq!(w.view().rows.len(), 1, "the Hits held before are kept");
}

#[test]
fn a_401_on_a_search_says_to_sign_in_again_and_a_stale_one_is_ignored() {
    let mut w = window(Viewer::Guest);
    let g = started(&mut w, "f-");
    w.send(Ev::ServerSearchUnauthorized {
        generation: g + 5,
        source: srv(),
    });
    assert!(w.view().sign_in_again.is_none());
    w.send(Ev::ServerSearchUnauthorized {
        generation: g,
        source: srv(),
    });
    let v = w.view();
    assert_eq!(
        v.sign_in_again.unwrap().id,
        "settings-admin-error-not-signed-in"
    );
    assert!(v.warning.is_none(), "the Server did not fail to answer");
    assert!(!v.complete);
    // searching again clears it
    w.send(Ev::EnterPressed);
    assert_eq!(server_searches(&w.drain_commands()), 1, "Enter alone");
    assert!(w.view().sign_in_again.is_none());
}

// a native window with a guest Server next to a User's

fn mixed() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::server("u1", "user.srv", "Mine"),
            Source::server("g1", "guest.srv", "Public").as_guest(),
        ],
        Platform::default(),
    )
}

#[test]
fn each_server_gets_the_menu_of_its_own_viewer() {
    let w = mixed();
    let groups = w.view().sidebar.groups;
    let menu = |name: &str| {
        groups
            .iter()
            .find(|g| g.server.as_deref() == Some(name))
            .unwrap()
            .user_menu
            .clone()
    };
    assert_eq!(menu("guest.srv"), vec![UserMenuItem::SignIn]);
    assert_eq!(menu("user.srv"), UserMenuItem::ALL.to_vec());
}

#[test]
fn menu_items_are_checked_against_the_servers_viewer() {
    let mut w = mixed();
    let choose = |w: &mut SearchWindow, item, server: &str| {
        w.send(Ev::UserMenuItemChosen {
            item,
            server: Some(server.into()),
        });
        w.drain_commands().len()
    };
    assert_eq!(choose(&mut w, UserMenuItem::Account, "guest.srv"), 0);
    assert_eq!(choose(&mut w, UserMenuItem::SignIn, "guest.srv"), 1);
    assert_eq!(choose(&mut w, UserMenuItem::Account, "user.srv"), 1);
    assert_eq!(choose(&mut w, UserMenuItem::SignIn, "user.srv"), 0);
}

#[test]
fn a_guest_server_has_no_account_storage_and_no_admin_while_the_users_server_keeps_it() {
    let mut w = mixed();
    for id in ["u1", "g1"] {
        w.send(Ev::SourceHealthChanged {
            source: SourceId::new(id),
            health: SourceHealth::Reachable,
        });
    }
    w.send(Ev::QueryChanged("txt".into()));
    w.drain_commands();
    assert_eq!(
        w.view().save_targets,
        vec![
            SavedSearchStore::Local,
            SavedSearchStore::Account {
                server: "user.srv".into()
            }
        ]
    );
    let account = |server: &str| SavedSearchStore::Account {
        server: server.into(),
    };
    let loaded = |server: &str| Ev::SavedSearchesLoaded {
        store: account(server),
        searches: vec![SavedSearch {
            name: "a".into(),
            store: account(server),
            query: "x".into(),
            settings: ViewSettings::default(),
            id: Some(1),
        }],
        skipped: 0,
    };
    w.send(loaded("guest.srv"));
    assert!(w.view().sidebar.saved_searches.is_empty());
    w.send(loaded("user.srv"));
    assert_eq!(w.view().sidebar.saved_searches.len(), 1);

    for server in ["guest.srv", "user.srv"] {
        w.send(Ev::ServerAdminChanged {
            server: server.into(),
            admin: true,
        });
    }
    let rows = w.view().sidebar.rows;
    assert!(!rows[1].update.can_start, "the guest Server's row");
    assert!(rows[0].update.can_start, "the User's Server's row");
}

// round 3: nothing partial is ever shown as complete

fn failed(generation: u64) -> Ev {
    Ev::ServerSearchFailed {
        generation,
        source: srv(),
    }
}

#[test]
fn a_cut_off_stream_stays_incomplete_when_its_rerun_fails() {
    let mut w = window(Viewer::User);
    let g = started(&mut w, "f-");
    w.send(Ev::StreamStarted {
        generation: g,
        source: srv(),
    });
    w.send(Ev::StreamBatchReceived {
        generation: g,
        source: srv(),
        hits: found(),
    });
    w.send(Ev::StreamCutOff {
        generation: g,
        source: srv(),
    });
    assert!(!w.view().complete);
    w.send(Ev::IndexUpdated { source: srv() });
    assert_eq!(server_searches(&w.drain_commands()), 1, "the re-run");
    assert!(
        !w.view().complete,
        "the old Hits are still the partial ones"
    );
    w.send(failed(g));
    let v = w.view();
    assert_eq!(v.rows.len(), 1, "the old Hits stay");
    assert!(!v.complete, "and still do not look complete");
}

#[test]
fn a_failed_rerun_after_a_429_or_a_401_does_not_look_complete() {
    for refusal in [
        limited(1),
        Ev::ServerSearchUnauthorized {
            generation: 1,
            source: srv(),
        },
    ] {
        let mut w = window(Viewer::Guest);
        let g = started(&mut w, "f-");
        w.send(page(g, found()));
        w.send(Ev::ServerSearchFinished {
            generation: g,
            source: srv(),
        });
        w.send(Ev::IndexUpdated { source: srv() });
        w.drain_commands();
        w.send(refusal);
        assert!(!w.view().complete);
        w.send(Ev::EnterPressed);
        assert_eq!(server_searches(&w.drain_commands()), 1);
        w.send(failed(g));
        let v = w.view();
        assert!(!v.complete, "the held Hits are not a full answer");
        assert!(v.rate_limited.is_none() && v.sign_in_again.is_none());
        assert_eq!(v.rows.len(), 1);
    }
}

#[test]
fn a_successful_answer_after_a_cut_off_stream_is_complete() {
    let mut w = window(Viewer::User);
    let g = started(&mut w, "f-");
    w.send(Ev::StreamStarted {
        generation: g,
        source: srv(),
    });
    w.send(Ev::StreamCutOff {
        generation: g,
        source: srv(),
    });
    w.send(Ev::IndexUpdated { source: srv() });
    w.drain_commands();
    w.send(page(g, found()));
    w.send(Ev::ServerSearchFinished {
        generation: g,
        source: srv(),
    });
    assert!(w.view().complete);
}

// A Hit whose content the viewer may not see (web-ui-redesign/08): the Preview
// is locked and says why, and which action helps.

fn previewing(viewer: Viewer, content_permission: bool) -> SearchWindow {
    let mut w = SearchWindow::new(
        vec![Source::server("media", "srv", "Media")],
        Platform {
            web: true,
            viewer,
            content_permission,
            ..Platform::default()
        },
    );
    let g = started(&mut w, "f-");
    w.send(page(g, found()));
    w.send(Ev::PreviewToggled);
    w.drain_commands();
    w
}

fn first_hit(w: &SearchWindow) -> locate64_core::search_window::HitKey {
    w.view()
        .rows
        .iter()
        .find(|r| r.hit.published_path().ends_with("f-a"))
        .expect("the file")
        .key()
}

fn focus_file(w: &mut SearchWindow) {
    let hit = first_hit(w);
    w.send(Ev::HitClicked {
        hit,
        modifier: locate64_core::search_window::ClickModifier::Plain,
    });
}

#[test]
fn a_hit_with_content_allowed_has_an_unlocked_preview() {
    let mut w = previewing(Viewer::User, true);
    focus_file(&mut w);
    let v = w.view();
    assert!(v.rows.iter().all(|r| r.content_allowed));
    assert!(v.preview_target.is_some());
    assert!(v.preview_lock.is_none());
}

#[test]
fn the_guest_without_the_content_permission_gets_a_locked_preview_that_offers_sign_in() {
    let mut w = previewing(Viewer::Guest, false);
    focus_file(&mut w);
    let v = w.view();
    assert!(v.rows.iter().all(|r| !r.content_allowed));
    let lock = v.preview_lock.expect("locked");
    assert_eq!(lock.reason.id, "preview-locked-guest");
    assert!(lock.sign_in);
}

#[test]
fn a_user_without_the_content_permission_is_told_to_ask_the_admin() {
    let mut w = previewing(Viewer::User, false);
    focus_file(&mut w);
    let lock = w.view().preview_lock.expect("locked");
    assert_eq!(lock.reason.id, "preview-locked-user");
    assert!(!lock.sign_in);
}

#[test]
fn a_refused_preview_locks_that_hit_only_until_the_permission_changes() {
    let mut w = previewing(Viewer::User, true);
    focus_file(&mut w);
    let key = first_hit(&w);
    w.send(Ev::ContentRefused(key.clone()));
    let v = w.view();
    assert!(
        !v.rows
            .iter()
            .find(|r| r.key() == key)
            .unwrap()
            .content_allowed
    );
    assert!(
        v.rows
            .iter()
            .filter(|r| r.key() != key)
            .all(|r| r.content_allowed)
    );
    assert_eq!(
        v.preview_lock.expect("locked").reason.id,
        "preview-locked-user"
    );
    w.send(Ev::ContentPermissionChanged(true));
    assert!(
        w.view().preview_lock.is_none(),
        "the rules changed: ask again"
    );
}

#[test]
fn download_is_disabled_for_a_hit_whose_content_was_refused() {
    let mut w = previewing(Viewer::User, true);
    focus_file(&mut w);
    let enabled = |w: &SearchWindow| {
        w.view()
            .actions
            .iter()
            .find(|a| a.action == locate64_core::search_window::Action::Download)
            .map(|a| a.enabled)
    };
    assert_eq!(enabled(&w), Some(true));
    let key = first_hit(&w);
    w.send(Ev::ContentRefused(key));
    assert_eq!(enabled(&w), Some(false));
}

#[test]
fn a_refusal_is_forgotten_when_the_results_are_replaced() {
    let mut w = previewing(Viewer::User, true);
    focus_file(&mut w);
    let key = first_hit(&w);
    w.send(Ev::ContentRefused(key));
    assert!(w.view().rows.iter().any(|r| !r.content_allowed));
    let g = started(&mut w, "f-a");
    w.send(page(g, found()));
    assert!(w.view().rows.iter().all(|r| r.content_allowed));
}

#[test]
fn a_local_hit_is_never_locked() {
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    w.send(Ev::QueryChanged("f-".into()));
    w.send(Ev::DebounceElapsed { generation: 1 });
    w.send(Ev::LocalHitsReceived {
        generation: 1,
        source: SourceId::new("home"),
        hits: found(),
        capped: false,
    });
    assert!(w.view().rows.iter().all(|r| r.content_allowed));
}

#[test]
fn a_change_of_the_account_saved_searches_asks_for_them_again_but_not_for_the_guest() {
    let account = |server: &str| Cmd::LoadAccountSavedSearches {
        server: server.into(),
    };
    let mut user = window(Viewer::User);
    user.drain_commands();
    user.send(Ev::ServerSavedSearchesChanged {
        server: "srv".into(),
    });
    assert_eq!(user.drain_commands(), vec![account("srv")]);

    let mut guest = window(Viewer::Guest);
    guest.drain_commands();
    guest.send(Ev::ServerSavedSearchesChanged {
        server: "srv".into(),
    });
    assert_eq!(guest.drain_commands(), vec![]);
}
