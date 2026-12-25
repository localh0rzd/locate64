//! The Settings window's category list and which section each category
//! shows: the model's `categories` and open `category`, as plain rows.

use locate64_core::settings_window::{
    Platform, SettingsCategory as Cat, SettingsSection as Sec, SettingsWindow,
    SettingsWindowEvent as Ev,
};
use locate64_gui::settings_page::{category_event, category_rows, shows};

const SRV: &str = "http://srv.test";
const OTHER: &str = "http://other.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n\n[servers.\"http://other.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn window(admin: &[&str]) -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: admin.iter().map(|s| s.to_string()).collect(),
            native_thumbnails: true,
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::Opened);
    w.drain_commands();
    w
}

#[test]
fn the_list_is_the_models_categories_with_the_open_one_selected() {
    let mut w = window(&[]);
    let rows = category_rows(&w.view());
    let labels: Vec<_> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels,
        ["General", "Indexed folders", "Opening files", "Account"]
    );
    assert_eq!(
        rows.iter().filter(|r| r.selected).count(),
        1,
        "exactly one is open"
    );
    assert!(rows[0].selected);
    assert_eq!(rows[1].note, "The folders and Databases that are searched.");
    w.send(Ev::CategoryChosen(Cat::Account));
    let rows = category_rows(&w.view());
    assert!(rows[3].selected && !rows[0].selected);
}

#[test]
fn choosing_a_row_is_the_models_event() {
    let w = window(&[SRV, OTHER]);
    let view = w.view();
    assert_eq!(
        category_event(&view, 2),
        Some(Ev::CategoryChosen(Cat::WebLinks))
    );
    // a Server category is told apart by its Server
    let rows = category_rows(&view);
    let servers: Vec<_> = rows
        .iter()
        .filter(|r| r.server.is_some())
        .map(|r| (r.label.as_str(), r.note.as_str()))
        .collect();
    assert_eq!(servers.len(), 2);
    assert!(servers.contains(&("Server", SRV)) && servers.contains(&("Server", OTHER)));
    let at = rows.iter().position(|r| r.server.as_deref() == Some(OTHER));
    assert_eq!(
        category_event(&view, at.unwrap()),
        Some(Ev::ServerCategoryChosen {
            server: OTHER.into()
        })
    );
    assert_eq!(category_event(&view, 99), None);
}

#[test]
fn every_section_is_shown_by_exactly_one_category() {
    let mut w = window(&[SRV]);
    let drawn = [
        Sec::Appearance,
        Sec::History,
        Sec::Thumbnails,
        Sec::Databases,
        Sec::Schedule,
        Sec::ServerDatabases,
        Sec::WebLinks,
        Sec::Servers,
        Sec::Admin,
    ];
    let count = w.view().categories.len();
    let mut seen: Vec<(Sec, usize)> = Vec::new();
    for at in 0..count {
        let event = category_event(&w.view(), at).unwrap();
        w.send(event);
        let view = w.view();
        for s in drawn {
            if shows(&view, s) {
                seen.push((s, at));
            }
        }
    }
    for s in drawn {
        assert_eq!(
            seen.iter().filter(|(x, _)| *x == s).count(),
            1,
            "{s:?} is on one page: {seen:?}"
        );
    }
}

mod lines {
    use super::*;
    use locate64_core::settings_window::{
        AdminCall, AdminOutcome, ServerDatabase, ServerDatabaseAction as Action,
        ServerDatabaseSpec, ServerRootSpec,
    };
    use locate64_gui::settings_admin_rows::{AdminKind, AdminUi};
    use locate64_gui::settings_page::{admin_line_shown, server_section_shown};

    fn database(name: &str) -> ServerDatabase {
        ServerDatabase {
            spec: ServerDatabaseSpec {
                name: name.into(),
                transform: None,
                one_filesystem: true,
                schedule: None,
                roots: vec![ServerRootSpec {
                    scan_path: "/scan".into(),
                    published_path: "/pub".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
            },
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }
    }

    fn listed(w: &mut SettingsWindow, server: &str, name: &str) {
        w.send(Ev::ServerDatabasesRequested {
            server: server.into(),
        });
        w.drain_commands();
        w.send(Ev::AdminResponded {
            server: server.into(),
            call: AdminCall::Databases(Action::List),
            result: Ok(AdminOutcome::ServerDatabases(vec![database(name)])),
        });
        w.drain_commands();
    }

    /// The kinds of the lines the open category shows, with their Server.
    fn page(w: &SettingsWindow) -> Vec<(AdminKind, String)> {
        let view = w.view();
        AdminUi::default()
            .lines(&view)
            .into_iter()
            .filter(|(r, l)| admin_line_shown(&view, r, l))
            .map(|(r, l)| (l.kind, r.server))
            .collect()
    }

    fn two_servers() -> SettingsWindow {
        let mut w = window(&[SRV, OTHER]);
        listed(&mut w, SRV, "main");
        listed(&mut w, OTHER, "notes");
        w
    }

    #[test]
    fn a_servers_databases_are_in_indexed_folders_for_every_server() {
        let mut w = two_servers();
        w.send(Ev::CategoryChosen(Cat::IndexedFolders));
        let shown = page(&w);
        for server in [SRV, OTHER] {
            assert!(
                shown.contains(&(AdminKind::Database, server.into())),
                "{server}"
            );
            assert!(shown.contains(&(AdminKind::GlobalHeader, server.into())));
        }
        assert!(shown.iter().all(|(k, _)| *k != AdminKind::History));
        // the Server-wide Public URL is of Server administration, as on the web
        assert!(shown.iter().all(|(k, _)| *k != AdminKind::PublicUrl));
    }

    #[test]
    fn the_public_url_and_update_history_are_in_the_category_of_their_server() {
        let mut w = two_servers();
        w.send(Ev::ServerCategoryChosen {
            server: OTHER.into(),
        });
        let shown = page(&w);
        assert_eq!(
            shown,
            [
                (AdminKind::PublicUrl, OTHER.to_string()),
                (AdminKind::History, OTHER.to_string())
            ]
        );
        w.send(Ev::CategoryChosen(Cat::General));
        assert!(page(&w).is_empty());
        assert!(server_section_shown_for(&w, OTHER).is_empty());
    }

    fn server_section_shown_for(w: &SettingsWindow, server: &str) -> Vec<Sec> {
        let view = w.view();
        [Sec::Admin]
            .into_iter()
            .filter(|s| server_section_shown(&view, *s, server))
            .collect()
    }

    #[test]
    fn users_tokens_and_access_follow_the_open_server_category() {
        let mut w = two_servers();
        w.send(Ev::ServerCategoryChosen { server: SRV.into() });
        assert_eq!(server_section_shown_for(&w, SRV), [Sec::Admin]);
        assert!(server_section_shown_for(&w, OTHER).is_empty());
    }
}

#[test]
fn the_wizard_moving_the_category_keeps_the_web_links_edits() {
    use locate64_core::settings_window::{WebLinkScope, WebLinkText};
    use locate64_gui::settings_web_links_rows::lines;
    const SIGNED_IN: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_id = 7\ntoken_storage = \"file\"\n";
    let mut w = SettingsWindow::new(
        SIGNED_IN,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::Opened);
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![WebLinkText::new("/srv", "https://files.example/")],
        own: vec![],
    });
    let id = w.view().web_links.unwrap().servers[0].admin.rows[0].id;
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        id,
        prefix: "/srv".into(),
        url: "https://edited.example/".into(),
    });
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: None,
    });
    assert_eq!(w.view().category, Cat::IndexedFolders);
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    let view = w.view();
    assert!(shows(&view, Sec::WebLinks));
    assert!(view.folder_wizard.is_some(), "the wizard stays open");
    assert!(
        lines(&view)
            .iter()
            .any(|(_, l)| l.url == "https://edited.example/"),
        "the edited row is still listed"
    );
}
