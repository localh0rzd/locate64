//! The Web links section of the settings model (web-links/04): the Admin's
//! editable list, a User's read-only view of it plus their own list, "try a
//! path", the Server's field errors and the folder row's "Add a web link for
//! me…".
use locate64_core::settings_window::{
    Platform, SettingsCategory as Cat, SettingsSection as Section, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, Viewer, WebLinkField,
    WebLinkFieldError, WebLinkProblem, WebLinkScope as Scope, WebLinkText, WebLinksFailure,
    WebLinksServerView,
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
fn the_admin_edits_the_admins_list_and_saves_it_with_the_store_command() {
    let mut w = loaded(
        web(Viewer::User, true),
        &[("/media", "https://f.test/m")],
        &[],
    );
    assert!(server(&w).admin.editable);
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: Scope::Admin,
        prefix: "/docs".into(),
        url: "https://f.test/d".into(),
    });
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: Scope::Admin,
        index: 0,
        prefix: "/media".into(),
        url: "https://f.test/media".into(),
    });
    let s = server(&w);
    assert!(s.admin.dirty);
    assert_eq!(
        rows(&s.admin),
        [
            ("/media".into(), "https://f.test/media".into()),
            ("/docs".into(), "https://f.test/d".into())
        ]
    );
    w.send(Ev::WebLinkRemoved {
        server: SRV.into(),
        scope: Scope::Admin,
        index: 1,
    });
    w.send(Ev::WebLinksSaveRequested {
        server: SRV.into(),
        scope: Scope::Admin,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StoreAdminWebLinks {
            server: SRV.into(),
            storage: Default::default(),
            pin: None,
            links: vec![link("/media", "https://f.test/media")]
        }]
    );
    assert!(server(&w).admin.saving);
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: Scope::Admin,
        result: Ok(()),
    });
    let s = server(&w);
    assert!(!s.admin.saving && !s.admin.dirty);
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
    w.send(Ev::WebLinkRemoved {
        server: SRV.into(),
        scope: Scope::Admin,
        index: 0,
    });
    w.send(Ev::WebLinksSaveRequested {
        server: SRV.into(),
        scope: Scope::Admin,
    });
    assert_eq!(server(&w).admin.rows.len(), 1);
    assert!(w.drain_commands().is_empty());
    // their own list is stored with the own command
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: Scope::Own,
        prefix: "/work".into(),
        url: "https://me.test/w".into(),
    });
    w.send(Ev::WebLinksSaveRequested {
        server: SRV.into(),
        scope: Scope::Own,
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
fn a_row_is_checked_as_it_is_typed_and_a_bad_list_is_not_stored() {
    let mut w = loaded(web(Viewer::User, true), &[], &[]);
    for (prefix, url) in [
        ("media", "https://f.test"),
        ("/media", "ftp://f.test"),
        ("/media", "https://f.test/m?x=1"),
        ("/ok", "https://f.test"),
    ] {
        w.send(Ev::WebLinkAdded {
            server: SRV.into(),
            scope: Scope::Admin,
            prefix: prefix.into(),
            url: url.into(),
        });
    }
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: Scope::Admin,
        prefix: "/ok/".into(),
        url: "https://f.test/2".into(),
    });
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
    w.drain_commands();
    w.send(Ev::WebLinksSaveRequested {
        server: SRV.into(),
        scope: Scope::Admin,
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_servers_field_errors_show_beside_their_rows() {
    let mut w = loaded(
        web(Viewer::User, true),
        &[("/a", "https://f.test/a"), ("/b", "https://f.test/b")],
        &[],
    );
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: Scope::Admin,
        index: 1,
        prefix: "/b".into(),
        url: "https://f.test/b2".into(),
    });
    w.send(Ev::WebLinksSaveRequested {
        server: SRV.into(),
        scope: Scope::Admin,
    });
    w.drain_commands();
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: Scope::Admin,
        result: Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
            index: 1,
            field: WebLinkField::Url,
            problem: WebLinkProblem::InvalidUrl,
        }])),
    });
    let s = server(&w);
    assert!(!s.admin.saving && s.admin.dirty);
    assert!(s.admin.rows[0].url_error.is_none());
    assert_eq!(
        s.admin.rows[1].url_error.as_ref().unwrap().id,
        "settings-web-links-error-invalid-url"
    );
    // editing clears the Server's complaint
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: Scope::Admin,
        index: 1,
        prefix: "/b".into(),
        url: "https://f.test/b3".into(),
    });
    assert!(server(&w).admin.rows[1].url_error.is_none());
}

#[test]
fn a_store_that_failed_for_another_reason_keeps_the_edits_and_says_so() {
    let mut w = loaded(web(Viewer::User, false), &[], &[]);
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: Scope::Own,
        prefix: "/a".into(),
        url: "https://f.test/a".into(),
    });
    w.send(Ev::WebLinksSaveRequested {
        server: SRV.into(),
        scope: Scope::Own,
    });
    w.drain_commands();
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: Scope::Own,
        result: Err(WebLinksFailure::Failed),
    });
    let s = server(&w);
    assert!(s.own.dirty && !s.own.saving);
    assert_eq!(s.own.error.unwrap().id, "settings-web-links-error-store");
    assert_eq!(s.own.rows.len(), 1);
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
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: Scope::Admin,
        index: 0,
        prefix: "/media".into(),
        url: "https://f.test/changed".into(),
    });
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
    assert_eq!(s.focused_own_row, Some(0));
    assert!(s.own.dirty);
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
    assert_eq!(s.focused_own_row, Some(1));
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
    assert_eq!(s.focused_own_row, Some(0));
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
    w.send(Ev::WebLinksSaveRequested {
        server: "http://n.test".into(),
        scope: Scope::Own,
    });
    assert!(w.drain_commands().contains(&Cmd::StoreOwnWebLinks {
        server: "http://n.test".into(),
        storage: TokenStorage::Keychain,
        pin: Some(pin),
        links: vec![link("/a", "https://a.test/")],
    }));
}

#[test]
fn a_change_of_the_web_links_loads_them_again_unless_edits_wait() {
    let mut w = web(Viewer::User, false);
    w.drain_commands();
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![],
        own: vec![link("/a", "https://f.test/a")],
    });
    w.send(Ev::ServerConfigChanged {
        server: SRV.into(),
        part: locate64_core::settings_window::ServerConfigPart::WebLinks,
        database: None,
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::LoadWebLinks { server, .. } if server == SRV))
    );
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![],
        own: vec![link("/a", "https://f.test/a")],
    });
    // an unsaved edit is not thrown away
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: locate64_core::settings_window::WebLinkScope::Own,
        prefix: "/b".into(),
        url: "https://f.test/b".into(),
    });
    w.drain_commands();
    w.send(Ev::ServerConfigChanged {
        server: SRV.into(),
        part: locate64_core::settings_window::ServerConfigPart::WebLinks,
        database: None,
    });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::LoadWebLinks { .. }))
    );
}
