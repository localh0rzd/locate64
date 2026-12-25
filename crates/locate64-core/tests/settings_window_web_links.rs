//! The Web links section of the settings model (web-links/04): the Admin's
//! editable list, a User's read-only view of it plus their own list, "try a
//! path", the Server's field errors and the folder row's "Add a web link for
//! me…".
use locate64_core::settings_window::{
    Platform, SaveMark, SavedKey, SettingsCategory as Cat, SettingsSection as Section,
    SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, Viewer, WebLinkField,
    WebLinkFieldError, WebLinkProblem, WebLinkScope as Scope, WebLinkText, WebLinksFailure,
    WebLinksServerView, {CloseAnswer, FooterButton, ServerConfigPart},
};

const SRV: &str = "https://srv.test";

fn link(prefix: &str, url: &str) -> WebLinkText {
    WebLinkText::new(prefix, url)
}

fn web(viewer: Viewer, admin: bool) -> SettingsWindow {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            admin_servers: if admin { vec![SRV.into()] } else { vec![] },
            viewer,
            ..Platform::default()
        },
    )
    .unwrap();
    // the lists are asked for once their category is open
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    w
}

#[test]
fn nothing_is_asked_while_another_category_is_open() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::LoadWebLinks { .. }))
    );
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    assert!(w.drain_commands().contains(&Cmd::LoadWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None
    }));
}

fn loaded(mut w: SettingsWindow, admin: &[(&str, &str)], own: &[(&str, &str)]) -> SettingsWindow {
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: admin.iter().map(|(p, u)| link(p, u)).collect(),
        own: own.iter().map(|(p, u)| link(p, u)).collect(),
    });
    w.drain_commands();
    w
}

fn server(w: &SettingsWindow) -> WebLinksServerView {
    w.view()
        .web_links
        .unwrap()
        .servers
        .into_iter()
        .next()
        .unwrap()
}

/// The id of the row at `index` of a list.
fn id(w: &SettingsWindow, scope: Scope, index: usize) -> u64 {
    let s = server(w);
    match scope {
        Scope::Admin => s.admin.rows[index].id,
        Scope::Own => s.own.rows[index].id,
    }
}

fn typed(w: &SettingsWindow, scope: Scope, index: usize, prefix: &str, url: &str) -> Ev {
    Ev::WebLinkTyped {
        server: SRV.into(),
        scope,
        id: id(w, scope, index),
        prefix: prefix.into(),
        url: url.into(),
    }
}

fn commit(w: &SettingsWindow, scope: Scope, index: usize, prefix: &str, url: &str) -> Ev {
    Ev::WebLinkEdited {
        server: SRV.into(),
        scope,
        id: id(w, scope, index),
        prefix: prefix.into(),
        url: url.into(),
    }
}

fn add(scope: Scope, prefix: &str, url: &str) -> Ev {
    Ev::WebLinkAdded {
        server: SRV.into(),
        scope,
        prefix: prefix.into(),
        url: url.into(),
    }
}

fn new_typed(scope: Scope, prefix: &str, url: &str) -> Ev {
    Ev::WebLinkNewTyped {
        server: SRV.into(),
        scope,
        prefix: prefix.into(),
        url: url.into(),
    }
}

fn remove(w: &mut SettingsWindow, scope: Scope, index: usize) {
    let id = id(w, scope, index);
    w.send(Ev::WebLinkRemoved {
        server: SRV.into(),
        scope,
        id,
    });
}

fn confirm(w: &mut SettingsWindow, scope: Scope) {
    w.send(Ev::WebLinkRemoveConfirmed {
        server: SRV.into(),
        scope,
    });
}

fn answer(w: &mut SettingsWindow, scope: Scope, result: Result<(), WebLinksFailure>) {
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope,
        result,
    });
}

fn refused(index: usize, field: WebLinkField, problem: WebLinkProblem) -> WebLinksFailure {
    WebLinksFailure::Rejected(vec![WebLinkFieldError {
        index,
        field,
        problem,
    }])
}

/// The lists sent since the last call, the Admin's and own ones alike.
fn sent(w: &mut SettingsWindow) -> Vec<(Scope, Vec<(String, String)>)> {
    let pairs = |links: Vec<WebLinkText>| links.into_iter().map(|l| (l.prefix, l.url)).collect();
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::StoreAdminWebLinks { links, .. } => Some((Scope::Admin, pairs(links))),
            Cmd::StoreOwnWebLinks { links, .. } => Some((Scope::Own, pairs(links))),
            _ => None,
        })
        .collect()
}

fn list(scope: Scope, links: &[(&str, &str)]) -> (Scope, Vec<(String, String)>) {
    let links = links.iter().map(|(p, u)| (p.to_string(), u.to_string()));
    (scope, links.collect())
}

fn footer(w: &SettingsWindow) -> FooterButton {
    w.view().footer.button
}

fn closed(w: &mut SettingsWindow) -> bool {
    w.drain_commands().contains(&Cmd::CloseWindow)
}

fn changed_on_the_server() -> Ev {
    Ev::ServerConfigChanged {
        server: SRV.into(),
        part: ServerConfigPart::WebLinks,
        database: None,
    }
}

/// Whether the list is marked "Saving…".
fn list_saving(w: &SettingsWindow, scope: Scope) -> bool {
    let key = SavedKey::WebLinks {
        server: SRV.into(),
        scope,
    };
    w.view().mark(&key) == Some(SaveMark::Saving)
}

const A: (&str, &str) = ("/a", "https://f.test/a");
const B: (&str, &str) = ("/b", "https://f.test/b");

/// The Admin's window with the Admin's list `A`, `B`.
fn admin_ab() -> SettingsWindow {
    loaded(web(Viewer::User, true), &[A, B], &[])
}

fn rows(list: &locate64_core::settings_window::WebLinkListView) -> Vec<(String, String)> {
    list.rows
        .iter()
        .map(|r| (r.prefix.clone(), r.url.clone()))
        .collect()
}

#[test]
fn the_web_links_section_is_in_the_web_links_category_before_remap() {
    let w = web(Viewer::User, false);
    let cat = w
        .view()
        .categories
        .into_iter()
        .find(|c| c.category == Cat::WebLinks)
        .unwrap();
    assert_eq!(cat.sections, [Section::WebLinks, Section::Remap]);
}

#[test]
fn the_guest_has_no_web_links_category_or_section() {
    let w = web(Viewer::Guest, false);
    let v = w.view();
    assert!(v.categories.iter().all(|c| c.category != Cat::WebLinks));
    assert!(v.web_links.is_none());
}

#[test]
fn the_model_asks_the_host_for_each_servers_links() {
    let mut w = web(Viewer::User, false);
    assert_eq!(
        w.drain_commands()
            .iter()
            .filter(|c| matches!(c, Cmd::LoadWebLinks { server, .. } if server == SRV))
            .count(),
        1
    );
    assert!(server(&w).loading);
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![link("/media", "https://f.test/m")],
        own: vec![],
    });
    assert!(!server(&w).loading);
    assert_eq!(
        rows(&server(&w).admin),
        [("/media".into(), "https://f.test/m".into())]
    );
}

#[test]
fn a_failed_load_says_so_and_can_be_retried() {
    let mut w = web(Viewer::User, false);
    w.drain_commands();
    w.send(Ev::WebLinksLoadFailed { server: SRV.into() });
    let s = server(&w);
    assert!(!s.loading);
    assert_eq!(s.load_error.unwrap().id, "settings-web-links-error-load");
    w.send(Ev::WebLinksReloadRequested { server: SRV.into() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::LoadWebLinks {
            server: SRV.into(),
            storage: Default::default(),
            pin: None
        }]
    );
    assert!(server(&w).loading);
}

#[test]
fn committing_a_row_sends_the_list_once() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    assert!(sent(&mut w).is_empty(), "typing sends nothing");
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[("/a", "https://f.test/a2"), B])]
    );
    assert!(list_saving(&w, Scope::Admin));
    // the focus leaving after Return
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    assert!(sent(&mut w).is_empty());
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(!list_saving(&w, Scope::Admin));
    assert!(sent(&mut w).is_empty());
    assert_eq!(footer(&w), FooterButton::Close);
}

#[test]
fn an_invalid_row_is_not_sent_and_the_others_are() {
    let mut w = admin_ab();
    // an existing link keeps what the Server has
    w.send(commit(&w, Scope::Admin, 0, "/a", "ftp://nope"));
    assert!(sent(&mut w).is_empty());
    assert!(server(&w).admin.rows[0].url_error.is_some());
    // a new row is left out
    w.send(add(Scope::Admin, "c", "https://f.test/c"));
    assert!(sent(&mut w).is_empty());
    assert!(server(&w).admin.rows[2].prefix_error.is_some());
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[A, ("/b", "https://f.test/b2")])]
    );
    answer(&mut w, Scope::Admin, Ok(()));
    let rows = rows(&server(&w).admin);
    assert_eq!(rows[0].1, "ftp://nope", "the typed text stays");
    assert_eq!(rows.len(), 3);
    assert_eq!(footer(&w), FooterButton::Save);
}

#[test]
fn a_commit_while_a_store_is_on_its_way_is_sent_after_the_answer() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.drain_commands();
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a3"));
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/half"));
    assert!(sent(&mut w).is_empty());
    answer(&mut w, Scope::Admin, Ok(()));
    // the newest committed list, without what is only typed
    assert_eq!(
        sent(&mut w),
        [list(
            Scope::Admin,
            &[("/a", "https://f.test/a3"), ("/b", "https://f.test/b2")]
        )]
    );
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(sent(&mut w).is_empty());
    assert_eq!(rows(&server(&w).admin)[1].1, "https://f.test/half");
}

#[test]
fn the_two_lists_are_stored_independently() {
    let mut w = loaded(web(Viewer::User, true), &[A], &[B]);
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(commit(&w, Scope::Own, 0, "/b", "https://f.test/b2"));
    assert_eq!(
        sent(&mut w),
        [
            list(Scope::Admin, &[("/a", "https://f.test/a2")]),
            list(Scope::Own, &[("/b", "https://f.test/b2")])
        ]
    );
}

#[test]
fn removing_asks_and_only_the_confirmed_removal_is_sent() {
    let mut w = admin_ab();
    remove(&mut w, Scope::Admin, 0);
    assert!(sent(&mut w).is_empty());
    let asked = server(&w).admin.removal.unwrap();
    assert_eq!(asked.id, id(&w, Scope::Admin, 0));
    assert_eq!(asked.question.id, "settings-web-links-remove-question");
    assert_eq!(asked.confirm.id, "settings-web-links-remove");
    assert_eq!(footer(&w), FooterButton::Close);
    w.send(Ev::WebLinkRemoveCancelled {
        server: SRV.into(),
        scope: Scope::Admin,
    });
    assert!(server(&w).admin.removal.is_none());
    // nothing to confirm any more
    confirm(&mut w, Scope::Admin);
    assert!(sent(&mut w).is_empty());
    assert_eq!(server(&w).admin.rows.len(), 2);
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[B])]);
    assert_eq!(server(&w).admin.rows.len(), 1);
}

#[test]
fn a_removal_while_a_store_is_on_its_way_follows_it() {
    let mut w = admin_ab();
    w.send(add(Scope::Admin, "/c", "https://f.test/c"));
    w.drain_commands();
    // the row on its way, and one the Server has
    remove(&mut w, Scope::Admin, 2);
    confirm(&mut w, Scope::Admin);
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    assert!(sent(&mut w).is_empty());
    answer(&mut w, Scope::Admin, Ok(()));
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[B])]);
}

#[test]
fn a_removal_the_server_did_not_take_comes_back() {
    let mut w = admin_ab();
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    w.drain_commands();
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    let l = server(&w).admin;
    assert_eq!(
        rows(&l),
        [(A.0.into(), A.1.into()), (B.0.into(), B.1.into())]
    );
    assert_eq!(l.error.unwrap().id, "settings-web-links-error-store");
    assert!(sent(&mut w).is_empty());
    assert_eq!(footer(&w), FooterButton::Close);
}

#[test]
fn a_refused_new_row_keeps_its_text_and_stays_pending() {
    let mut w = admin_ab();
    w.send(add(Scope::Admin, "/c", "https://f.test/c"));
    assert_eq!(sent(&mut w).len(), 1);
    answer(
        &mut w,
        Scope::Admin,
        Err(refused(2, WebLinkField::Url, WebLinkProblem::InvalidUrl)),
    );
    // the refused new row is left out; nothing else differs, so nothing is sent
    assert!(sent(&mut w).is_empty());
    let s = server(&w);
    assert_eq!(s.admin.rows[2].url, "https://f.test/c");
    assert!(s.admin.rows[2].url_error.is_some());
    assert!(s.admin.error.is_none());
    assert_eq!(footer(&w), FooterButton::Save);
}

#[test]
fn a_refusal_of_one_row_sends_the_rest_again() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.drain_commands();
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    answer(
        &mut w,
        Scope::Admin,
        Err(refused(0, WebLinkField::Url, WebLinkProblem::InvalidUrl)),
    );
    // the refused row keeps what the Server has
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[A, ("/b", "https://f.test/b2")])]
    );
    answer(&mut w, Scope::Admin, Ok(()));
    let s = server(&w);
    assert_eq!(s.admin.rows[0].url, "https://f.test/a2");
    assert!(s.admin.rows[0].url_error.is_some());
    assert!(s.admin.rows[1].url_error.is_none());
    assert_eq!(footer(&w), FooterButton::Save);
    // the focus leaving the refused field does not ask again
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    assert!(sent(&mut w).is_empty());
    // editing clears the Server's complaint
    w.send(typed(&w, Scope::Admin, 0, "/a", "https://f.test/a3"));
    assert!(server(&w).admin.rows[0].url_error.is_none());
}

#[test]
fn a_row_edited_while_its_list_is_on_its_way_is_not_blamed_for_the_old_text() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.drain_commands();
    w.send(typed(&w, Scope::Admin, 0, "/a", "https://f.test/a3"));
    answer(
        &mut w,
        Scope::Admin,
        Err(refused(0, WebLinkField::Url, WebLinkProblem::InvalidUrl)),
    );
    assert!(server(&w).admin.rows[0].url_error.is_none());
    assert_eq!(server(&w).admin.rows[0].url, "https://f.test/a3");
    assert_eq!(footer(&w), FooterButton::Save);
}

#[test]
fn a_refusal_that_names_no_change_says_the_links_could_not_be_saved() {
    let mut w = admin_ab();
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    w.drain_commands();
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Rejected(vec![])));
    assert!(sent(&mut w).is_empty());
    assert_eq!(server(&w).admin.rows.len(), 2);
    assert!(server(&w).admin.error.is_some());
}

#[test]
fn a_user_sees_the_admins_list_read_only_and_edits_their_own() {
    let mut w = loaded(
        web(Viewer::User, false),
        &[("/media", "https://f.test/m")],
        &[("/home", "https://me.test/h")],
    );
    assert!(!server(&w).admin.editable);
    assert!(server(&w).own.editable);
    // edits of the Admin's list are ignored
    remove(&mut w, Scope::Admin, 0);
    assert!(server(&w).admin.removal.is_none());
    confirm(&mut w, Scope::Admin);
    w.send(commit(&w, Scope::Admin, 0, "/x", "https://x.test"));
    w.send(typed(&w, Scope::Admin, 0, "/x", "https://x.test"));
    w.send(new_typed(Scope::Admin, "/x", "https://x.test"));
    assert_eq!(rows(&server(&w).admin)[0].0, "/media");
    assert_eq!(footer(&w), FooterButton::Close);
    assert!(w.drain_commands().is_empty());
    // their own list is stored with the own command
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: Scope::Own,
        prefix: "/work".into(),
        url: "https://me.test/w".into(),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StoreOwnWebLinks {
            server: SRV.into(),
            storage: Default::default(),
            pin: None,
            links: vec![
                link("/home", "https://me.test/h"),
                link("/work", "https://me.test/w")
            ]
        }]
    );
}

#[test]
fn a_row_is_checked_and_only_the_good_ones_are_sent() {
    let mut w = loaded(web(Viewer::User, true), &[], &[]);
    for (prefix, url) in [
        ("media", "https://f.test"),
        ("/media", "ftp://f.test"),
        ("/media", "https://f.test/m?x=1"),
        ("/ok", "https://f.test"),
        ("/ok/", "https://f.test/2"),
    ] {
        w.send(add(Scope::Admin, prefix, url));
    }
    let r = server(&w).admin.rows;
    assert_eq!(
        r[0].prefix_error.as_ref().unwrap().id,
        "settings-web-links-error-invalid-prefix"
    );
    assert!(r[0].url_error.is_none());
    assert_eq!(
        r[1].url_error.as_ref().unwrap().id,
        "settings-web-links-error-invalid-url"
    );
    assert_eq!(
        r[2].url_error.as_ref().unwrap().id,
        "settings-web-links-error-invalid-url"
    );
    // rows 3 and 4 are both "/ok" once normalised
    assert_eq!(
        r[4].prefix_error.as_ref().unwrap().id,
        "settings-web-links-error-duplicate-prefix"
    );
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[("/ok", "https://f.test")])]
    );
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(sent(&mut w).is_empty());
}

#[test]
fn the_row_being_edited_onto_another_prefix_is_the_one_marked() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/b", A.1));
    let r = server(&w).admin.rows;
    assert!(r[0].prefix_error.is_some());
    assert!(r[1].prefix_error.is_none());
    assert!(sent(&mut w).is_empty());
}

#[test]
fn a_store_that_failed_for_another_reason_keeps_the_edits_and_says_so() {
    let mut w = loaded(web(Viewer::User, false), &[], &[]);
    w.send(add(Scope::Own, "/a", "https://f.test/a"));
    w.drain_commands();
    answer(&mut w, Scope::Own, Err(WebLinksFailure::Failed));
    assert!(!list_saving(&w, Scope::Own));
    let s = server(&w);
    assert_eq!(s.own.error.unwrap().id, "settings-web-links-error-store");
    assert_eq!(s.own.rows.len(), 1);
    assert!(sent(&mut w).is_empty(), "not asked again by itself");
    assert_eq!(footer(&w), FooterButton::Save);
    // Return in the row asks again
    w.send(commit(&w, Scope::Own, 0, "/a", "https://f.test/a"));
    assert_eq!(sent(&mut w).len(), 1);
}

#[test]
fn a_row_or_add_form_with_something_typed_is_pending() {
    let mut w = admin_ab();
    assert_eq!(footer(&w), FooterButton::Close);
    w.send(typed(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    assert_eq!(footer(&w), FooterButton::Save);
    w.send(typed(&w, Scope::Admin, 0, A.0, A.1));
    assert_eq!(footer(&w), FooterButton::Close);
    w.send(new_typed(Scope::Own, "/c", ""));
    assert_eq!(footer(&w), FooterButton::Save);
    assert_eq!(server(&w).own.new, link("/c", ""));
    w.send(new_typed(Scope::Own, " ", ""));
    assert_eq!(footer(&w), FooterButton::Close);
}

#[test]
fn a_row_added_for_a_folder_is_pending_once_something_is_typed_in_it() {
    let mut w = loaded(web(Viewer::User, false), &[], &[]);
    w.send(Ev::OwnWebLinkRequested {
        server: SRV.into(),
        prefix: "/media/tv".into(),
    });
    assert_eq!(footer(&w), FooterButton::Close);
    w.send(typed(&w, Scope::Own, 0, "/media/tv", "https://me"));
    assert_eq!(footer(&w), FooterButton::Save);
}

#[test]
fn the_footers_save_sends_the_new_row_and_closes_after_the_answer() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.send(new_typed(Scope::Admin, "/c", "https://f.test/c"));
    w.drain_commands();
    w.send(Ev::FooterPressed);
    assert_eq!(
        sent(&mut w),
        [list(
            Scope::Admin,
            &[A, ("/b", "https://f.test/b2"), ("/c", "https://f.test/c")]
        )]
    );
    assert!(w.view().footer.saving.is_some());
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(closed(&mut w));
}

#[test]
fn a_close_waits_for_the_stores_on_their_way() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.drain_commands();
    w.send(Ev::CloseRequested);
    assert!(!closed(&mut w));
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(!closed(&mut w), "the queued store is still to be answered");
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(closed(&mut w));
}

#[test]
fn a_save_that_is_refused_or_invalid_stays_open_and_keeps_what_succeeded() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 0, "/a", "ftp://nope"));
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.send(Ev::FooterPressed);
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[A, ("/b", "https://f.test/b2")])]
    );
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(!closed(&mut w));
    assert_eq!(footer(&w), FooterButton::Save);
    assert!(w.view().footer.saving.is_none());

    // a failed store keeps the window open too
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.send(Ev::FooterPressed);
    w.drain_commands();
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    assert!(!closed(&mut w));
    // and the next Save tries again
    w.send(Ev::FooterPressed);
    assert_eq!(sent(&mut w).len(), 1);
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(closed(&mut w));
}

#[test]
fn the_close_question_lists_the_links_and_discard_drops_them() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(new_typed(Scope::Own, "/c", ""));
    w.send(add(Scope::Own, "d", "x"));
    w.drain_commands();
    w.send(Ev::CloseRequested);
    let question = w.view().close_question.unwrap();
    let lines: Vec<&str> = question.pending.iter().map(|m| m.id).collect();
    assert_eq!(lines, ["settings-pending-web-link"]);
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    let commands = w.drain_commands();
    assert!(commands.contains(&Cmd::CloseWindow));
    assert!(sent(&mut w).is_empty());
    let s = server(&w);
    assert_eq!(rows(&s.admin)[0].1, A.1);
    assert!(s.own.rows.is_empty());
    assert_eq!(s.own.new, link("", ""));
}

#[test]
fn a_change_on_the_server_is_merged_under_what_is_not_saved() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/mine"));
    w.drain_commands();
    w.send(changed_on_the_server());
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::LoadWebLinks { .. }))
    );
    assert!(!server(&w).loading, "the rows stay on screen");
    // someone else changed /a and added /z
    let w = &mut loaded(
        w,
        &[("/a", "https://other.test"), ("/z", "https://z.test"), B],
        &[],
    );
    w.send(commit(w, Scope::Admin, 2, "/b", "https://f.test/mine"));
    assert_eq!(
        sent(w),
        [list(
            Scope::Admin,
            &[
                ("/a", "https://other.test"),
                ("/z", "https://z.test"),
                ("/b", "https://f.test/mine")
            ]
        )]
    );
}

#[test]
fn a_change_on_the_server_during_a_store_is_read_after_it() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.drain_commands();
    w.send(changed_on_the_server());
    assert!(w.drain_commands().is_empty());
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LoadWebLinks { .. }]
    ));
}

#[test]
fn a_refresh_that_fails_leaves_the_lists() {
    let mut w = admin_ab();
    w.send(changed_on_the_server());
    w.send(Ev::WebLinksLoadFailed { server: SRV.into() });
    let s = server(&w);
    assert!(s.load_error.is_none());
    assert_eq!(s.admin.rows.len(), 2);
}

#[test]
fn try_a_path_uses_core_resolution_and_names_the_rule_that_matched() {
    let mut w = loaded(
        web(Viewer::User, false),
        &[
            ("/media", "https://f.test/m"),
            ("/media/tv", "https://f.test/tv"),
        ],
        &[("/media/tv", "https://me.test/tv")],
    );
    assert!(server(&w).test.is_none());
    let test = |w: &mut SettingsWindow, path: &str| {
        w.send(Ev::WebLinkTestPathEdited {
            server: SRV.into(),
            path: path.into(),
        });
        server(w).test.unwrap()
    };
    let t = test(&mut w, "/media/tv/a b.mkv");
    assert_eq!(t.url.as_deref(), Some("https://me.test/tv/a%20b.mkv"));
    let m = t.matched.unwrap();
    assert_eq!((m.scope, m.index), (Scope::Own, 0));
    let t = test(&mut w, "/media/film.mkv");
    assert_eq!(t.url.as_deref(), Some("https://f.test/m/film.mkv"));
    let m = t.matched.unwrap();
    assert_eq!((m.scope, m.index), (Scope::Admin, 0));
    let t = test(&mut w, "/elsewhere");
    assert_eq!((t.url, t.matched), (None, None));
    // an emptied box shows nothing
    w.send(Ev::WebLinkTestPathEdited {
        server: SRV.into(),
        path: String::new(),
    });
    assert!(server(&w).test.is_none());
}

#[test]
fn try_a_path_follows_unsaved_edits_and_skips_invalid_rows() {
    let mut w = loaded(
        web(Viewer::User, true),
        &[("/media", "https://f.test/m")],
        &[],
    );
    w.send(typed(
        &w,
        Scope::Admin,
        0,
        "/media",
        "https://f.test/changed",
    ));
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: Scope::Admin,
        prefix: "/media/x".into(),
        url: "nonsense".into(),
    });
    w.send(Ev::WebLinkTestPathEdited {
        server: SRV.into(),
        path: "/media/x/y".into(),
    });
    assert_eq!(
        server(&w).test.unwrap().url.as_deref(),
        Some("https://f.test/changed/x/y")
    );
}

#[test]
fn add_a_web_link_for_me_opens_the_own_form_prefilled_with_the_folder() {
    let mut w = loaded(web(Viewer::User, false), &[], &[]);
    w.send(Ev::CategoryChosen(Cat::General));
    w.send(Ev::OwnWebLinkRequested {
        server: SRV.into(),
        prefix: "/media/tv".into(),
    });
    let v = w.view();
    assert_eq!(v.category, Cat::WebLinks);
    let s = &v.web_links.unwrap().servers[0];
    assert_eq!(rows(&s.own), [("/media/tv".into(), String::new())]);
    assert_eq!(s.focused_own_row, Some(s.own.rows[0].id));
}

#[test]
fn add_a_web_link_for_me_before_the_links_are_loaded_waits_for_them() {
    let mut w = web(Viewer::User, false);
    w.send(Ev::OwnWebLinkRequested {
        server: SRV.into(),
        prefix: "/media/tv".into(),
    });
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![],
        own: vec![link("/home", "https://me.test/h")],
    });
    let s = server(&w);
    assert_eq!(
        rows(&s.own),
        [
            ("/home".into(), "https://me.test/h".into()),
            ("/media/tv".into(), String::new())
        ]
    );
    assert_eq!(s.focused_own_row, Some(s.own.rows[1].id));
}

#[test]
fn add_a_web_link_for_me_is_ignored_for_the_guest_and_unknown_servers() {
    let mut g = web(Viewer::Guest, false);
    g.send(Ev::OwnWebLinkRequested {
        server: SRV.into(),
        prefix: "/x".into(),
    });
    assert!(g.view().web_links.is_none());
    let mut w = loaded(web(Viewer::User, false), &[], &[]);
    w.send(Ev::OwnWebLinkRequested {
        server: "https://other.test".into(),
        prefix: "/x".into(),
    });
    assert!(server(&w).own.rows.is_empty());
}

#[test]
fn native_servers_each_get_a_section_entry_and_signed_out_guest_servers_do_not() {
    let doc = "[servers.\"http://a.test\"]\nusername = \"ann\"\ntoken_id = 5\n[servers.\"http://g.test\"]\nguest = true\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    let urls: Vec<String> = w
        .view()
        .web_links
        .unwrap()
        .servers
        .into_iter()
        .map(|s| s.url)
        .collect();
    assert_eq!(urls, ["http://a.test"]);
    assert!(w.drain_commands().contains(&Cmd::LoadWebLinks {
        server: "http://a.test".into(),
        storage: Default::default(),
        pin: None,
    }));
}

#[test]
fn add_a_web_link_for_me_survives_the_lazy_load_while_another_category_is_open() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    assert_eq!(w.view().category, Cat::General);
    w.send(Ev::OwnWebLinkRequested {
        server: SRV.into(),
        prefix: "/media/tv".into(),
    });
    assert_eq!(w.view().category, Cat::WebLinks);
    assert!(w.drain_commands().contains(&Cmd::LoadWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None
    }));
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![],
        own: vec![],
    });
    let s = server(&w);
    assert_eq!(rows(&s.own), [("/media/tv".into(), String::new())]);
    assert_eq!(s.focused_own_row, Some(s.own.rows[0].id));
}

#[test]
fn the_commands_carry_the_servers_token_storage_and_pin() {
    use locate64_core::{Fingerprint, TokenStorage};
    let pin = "ab".repeat(32);
    let doc = format!(
        "[servers.\"http://n.test\"]\nusername = \"ann\"\ntoken_id = 1\ntoken_storage = \"keychain\"\ntls_fingerprint = \"{pin}\"\n"
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    let pin = Fingerprint::parse(&pin).unwrap();
    assert!(w.drain_commands().contains(&Cmd::LoadWebLinks {
        server: "http://n.test".into(),
        storage: TokenStorage::Keychain,
        pin: Some(pin.clone()),
    }));
    w.send(Ev::WebLinksLoaded {
        server: "http://n.test".into(),
        admin: vec![],
        own: vec![],
    });
    w.send(Ev::WebLinkAdded {
        server: "http://n.test".into(),
        scope: Scope::Own,
        prefix: "/a".into(),
        url: "https://a.test/".into(),
    });
    assert!(w.drain_commands().contains(&Cmd::StoreOwnWebLinks {
        server: "http://n.test".into(),
        storage: TokenStorage::Keychain,
        pin: Some(pin),
        links: vec![link("/a", "https://a.test/")],
    }));
}

#[test]
fn a_link_removed_on_the_server_goes_unless_it_is_being_edited() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/mine"));
    w.send(changed_on_the_server());
    let mut w = loaded(w, &[], &[]);
    assert_eq!(
        rows(&server(&w).admin),
        [("/b".into(), "https://f.test/mine".into())]
    );
    // committing it adds it again
    w.send(commit(&w, Scope::Admin, 0, "/b", "https://f.test/mine"));
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[("/b", "https://f.test/mine")])]
    );
}

#[test]
fn a_prefix_the_server_spells_otherwise_is_the_same_row() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a/", "https://f.test/a"));
    answer(&mut w, Scope::Admin, Ok(()));
    w.send(typed(&w, Scope::Admin, 0, "/a/", "https://f.test/mine"));
    w.send(changed_on_the_server());
    let w = loaded(w, &[A, B], &[]);
    let l = server(&w).admin;
    assert_eq!(l.rows.len(), 2);
    assert_eq!(l.rows[0].url, "https://f.test/mine");
}

// --- Review: nothing committed is lost ---

/// A desktop window signed in as the Server's Admin, its lists `A`, `B`.
fn native_ab() -> SettingsWindow {
    let doc = format!("[servers.\"{SRV}\"]\nusername = \"ann\"\ntoken_id = 1\n");
    let platform = Platform {
        admin_servers: vec![SRV.into()],
        ..Platform::default()
    };
    let mut w = SettingsWindow::new(&doc, platform).unwrap();
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    loaded(w, &[A, B], &[])
}

#[test]
fn a_second_close_waits_for_a_list_queued_behind_a_store() {
    let mut w = native_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.drain_commands();
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseRequested);
    assert!(!closed(&mut w), "the desktop drops answers once closed");
    answer(&mut w, Scope::Admin, Ok(()));
    assert_eq!(sent(&mut w).len(), 1);
    answer(&mut w, Scope::Admin, Ok(()));
    assert!(closed(&mut w));
}

#[test]
fn a_server_that_timed_out_does_not_keep_the_window() {
    // the call gives up and fails: what was not stored is asked about
    let mut w = native_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseRequested);
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    assert!(!closed(&mut w));
    w.send(Ev::CloseRequested);
    assert!(w.view().close_question.is_some());
    // a single store that is never answered holds nothing back
    let mut w = native_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseRequested);
    assert!(closed(&mut w));
}

#[test]
fn on_the_web_a_second_close_closes() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseRequested);
    assert!(closed(&mut w));
}

#[test]
fn an_edit_of_a_link_removed_elsewhere_keeps_its_place() {
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 0, "/a", "https://f.test/mine"));
    w.send(changed_on_the_server());
    let w = loaded(w, &[B], &[]);
    assert_eq!(
        rows(&server(&w).admin),
        [
            ("/a".into(), "https://f.test/mine".into()),
            (B.0.into(), B.1.into())
        ]
    );
}

#[test]
fn a_load_answered_after_a_later_store_is_asked_again() {
    let mut w = admin_ab();
    w.send(changed_on_the_server());
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    answer(&mut w, Scope::Admin, Ok(()));
    w.drain_commands();
    // the answer of the load: what the Server had before the store
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![link(A.0, A.1), link(B.0, B.1)],
        own: vec![],
    });
    assert_eq!(server(&w).admin.rows[0].url, "https://f.test/a2");
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LoadWebLinks { .. }]
    ));
    let w = loaded(w, &[("/a", "https://f.test/a2"), B], &[]);
    assert_eq!(footer(&w), FooterButton::Close);
}

#[test]
fn two_committed_rows_can_swap_their_prefixes() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/b", A.1));
    assert!(sent(&mut w).is_empty());
    w.send(commit(&w, Scope::Admin, 1, "/a", B.1));
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[("/b", A.1), ("/a", B.1)])]
    );
}

#[test]
fn a_committed_row_is_sent_once_its_prefix_is_free() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 1, "/a", B.1));
    assert!(sent(&mut w).is_empty());
    w.send(commit(&w, Scope::Admin, 0, "/c", A.1));
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[("/c", A.1), ("/a", B.1)])]
    );
    // freed by a removal
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 1, "/a", B.1));
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[("/a", B.1)])]);
    // a row only typed is not committed for the user
    let mut w = admin_ab();
    w.send(typed(&w, Scope::Admin, 1, "/a", B.1));
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[B])]);
}

#[test]
fn a_link_stored_without_an_answer_is_not_doubled() {
    let mut w = admin_ab();
    w.send(add(Scope::Admin, "/c", "https://f.test/c"));
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    w.send(changed_on_the_server());
    let w = loaded(w, &[A, B, ("/c", "https://f.test/c")], &[]);
    assert_eq!(server(&w).admin.rows.len(), 3);
    assert_eq!(footer(&w), FooterButton::Close);
}

#[test]
fn a_prefix_someone_else_took_leaves_mine_typed_and_marked() {
    let mut w = admin_ab();
    w.send(add(Scope::Admin, "/c", "https://f.test/mine"));
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    w.send(changed_on_the_server());
    let mut w = loaded(w, &[A, B, ("/c", "https://f.test/theirs")], &[]);
    let r = server(&w).admin.rows;
    let mine = r.iter().find(|r| r.url == "https://f.test/mine").unwrap();
    assert!(mine.prefix_error.is_some());
    assert_eq!(footer(&w), FooterButton::Save);
    // their link stays, and mine is not sent beside it
    w.send(commit(&w, Scope::Admin, 0, "/a", "https://f.test/a2"));
    assert_eq!(
        sent(&mut w),
        [list(
            Scope::Admin,
            &[
                ("/a", "https://f.test/a2"),
                B,
                ("/c", "https://f.test/theirs")
            ]
        )]
    );
}

#[test]
fn a_row_keeps_its_id_while_the_lists_are_read_anew() {
    let mut w = admin_ab();
    let (a, b) = (id(&w, Scope::Admin, 0), id(&w, Scope::Admin, 1));
    w.send(typed(&w, Scope::Admin, 1, "/b", "https://f.test/mine"));
    w.send(changed_on_the_server());
    let w = loaded(w, &[("/z", "https://z.test"), B, A], &[]);
    let r = server(&w).admin.rows;
    assert_eq!([r[1].id, r[2].id], [b, a]);
    assert!(r[0].id != a && r[0].id != b);
    assert_eq!(r[1].url, "https://f.test/mine");
}

#[test]
fn a_row_waiting_for_a_prefix_another_still_holds_says_so() {
    let mut w = admin_ab();
    // row 0 shows /b, refused as taken, and still holds /a
    w.send(commit(&w, Scope::Admin, 0, "/b", A.1));
    w.send(add(Scope::Admin, "/a", "https://f.test/c"));
    assert!(sent(&mut w).is_empty());
    let r = server(&w).admin.rows;
    assert!(r[0].prefix_error.is_some());
    assert!(r[2].prefix_error.is_some(), "{r:?}");
}

#[test]
fn a_removal_that_fails_does_not_double_a_prefix_taken_since() {
    let mut w = admin_ab();
    remove(&mut w, Scope::Admin, 0);
    confirm(&mut w, Scope::Admin);
    // /a looks free while the removal is on its way
    w.send(add(Scope::Admin, "/a", "https://f.test/c"));
    sent(&mut w);
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    let r = server(&w).admin.rows;
    assert_eq!(rows(&server(&w).admin)[0], (A.0.into(), A.1.into()));
    assert!(r[2].prefix_error.is_some(), "{r:?}");
    w.send(commit(&w, Scope::Admin, 1, "/b", "https://f.test/b2"));
    assert_eq!(
        sent(&mut w),
        [list(Scope::Admin, &[A, ("/b", "https://f.test/b2")])]
    );
}

#[test]
fn a_link_stored_without_an_answer_after_it_gave_way_is_not_doubled() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/b", A.1));
    remove(&mut w, Scope::Admin, 1);
    confirm(&mut w, Scope::Admin);
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[("/b", A.1)])]);
    // stored, and the answer lost: B comes back and the row gives way
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    w.send(changed_on_the_server());
    let w = loaded(w, &[("/b", A.1)], &[]);
    assert_eq!(rows(&server(&w).admin), [("/b".into(), A.1.into())]);
}

#[test]
fn a_row_changed_again_before_the_lost_store_is_read_back_is_not_doubled() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/c", A.1));
    sent(&mut w);
    w.send(commit(&w, Scope::Admin, 0, "/d", A.1));
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    w.send(changed_on_the_server());
    let mut w = loaded(w, &[("/c", A.1), B], &[]);
    let shown = [("/d".into(), A.1.into()), (B.0.into(), B.1.into())];
    assert_eq!(rows(&server(&w).admin), shown);
    w.send(Ev::FooterPressed);
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[("/d", A.1), B])]);
}

#[test]
fn after_a_lost_store_the_old_link_committed_again_is_sent() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/c", A.1));
    sent(&mut w);
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    // the Server may hold /c: going back is a change to send
    w.send(commit(&w, Scope::Admin, 0, A.0, A.1));
    assert_eq!(sent(&mut w), [list(Scope::Admin, &[A, B])]);
}

#[test]
fn every_unanswered_store_of_a_row_is_remembered() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/c", A.1));
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    w.send(commit(&w, Scope::Admin, 0, "/d", A.1));
    answer(&mut w, Scope::Admin, Err(WebLinksFailure::Failed));
    // only the first of the two arrived
    w.send(changed_on_the_server());
    let w = loaded(w, &[("/c", A.1), B], &[]);
    let shown = [("/d".into(), A.1.into()), (B.0.into(), B.1.into())];
    assert_eq!(rows(&server(&w).admin), shown);
}

#[test]
fn a_prefix_another_row_still_holds_is_marked_while_typing() {
    let mut w = admin_ab();
    w.send(commit(&w, Scope::Admin, 0, "/b", A.1));
    // no blur yet: the mark must not wait for it and push the page down then
    w.send(typed(&w, Scope::Admin, 1, "/a", B.1));
    assert!(server(&w).admin.rows[1].prefix_error.is_some());
}
