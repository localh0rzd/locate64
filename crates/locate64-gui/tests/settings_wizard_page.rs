//! The add-folder wizard of the Settings window: the model's
//! `folder_wizard` view as plain page data, and the events its controls send.

use locate64_core::settings_window::{
    AdminCall, AdminOutcome, BrowseFailure, FolderEntry, FolderListing, FolderWizardTarget,
    Platform, ServerDatabase, ServerDatabaseAction as Action, ServerDatabaseSpec, ServerRootSpec,
    SettingsWindow, SettingsWindowEvent as Ev, SkipPreset, SourceChoice,
};
use locate64_gui::settings_wizard_page::{page, preset_event, source_event};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn window() -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::Opened);
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(Action::List),
        result: Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: ServerDatabaseSpec {
                name: "notes".into(),
                transform: None,
                one_filesystem: true,
                schedule: None,
                roots: vec![ServerRootSpec {
                    scan_path: "/srv/notes".into(),
                    published_path: "/notes".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
            },
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }])),
    });
    w.drain_commands();
    w
}

fn browsed(w: &mut SettingsWindow, path: &str, parent: Option<&str>, entries: Vec<FolderEntry>) {
    w.send(Ev::FolderWizardBrowsed {
        path: path.into(),
        result: Ok(FolderListing {
            path: path.into(),
            parent: parent.map(str::to_string),
            entries,
            truncated: true,
        }),
    });
}

fn dir(name: &str, symlink: bool, hidden: bool) -> FolderEntry {
    FolderEntry {
        name: name.into(),
        symlink,
        hidden,
    }
}

fn open() -> SettingsWindow {
    let mut w = window();
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: None,
    });
    w.drain_commands();
    w
}

#[test]
fn there_is_no_page_while_the_wizard_is_closed() {
    assert_eq!(page(&window().view()), None);
}

/// The wizard with `/data` chosen (listed under `/`).
fn chosen(w: &mut SettingsWindow) {
    browsed(w, "/", None, vec![dir("data", false, false)]);
    w.send(Ev::FolderWizardEntered {
        name: "data".into(),
    });
    browsed(w, "/data", Some("/"), vec![]);
}

#[test]
fn the_folder_step_lists_the_folder_shown_with_what_is_wrong() {
    let mut w = open();
    let p = page(&w.view()).unwrap();
    assert_eq!(p.title, "Add a folder");
    assert_eq!(p.server, SRV);
    assert_eq!(p.step, 0);
    assert_eq!(
        p.steps,
        ["Folder", "Where it shows", "What to skip", "Web link"]
    );
    assert!(p.folder.loading);
    assert_eq!(p.reason, "The folder is being listed.");
    assert!(!p.can_next && !p.can_back);

    browsed(
        &mut w,
        "/",
        None,
        vec![dir("docs", false, false), dir(".git", true, true)],
    );
    let p = page(&w.view()).unwrap();
    assert!(!p.folder.loading);
    assert!(!p.folder.can_up);
    let rows: Vec<_> = p
        .folder
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.note.as_str()))
        .collect();
    assert_eq!(rows, [("docs", ""), (".git", "symlink, hidden")]);
    assert_eq!(
        p.folder.truncated,
        "The list is cut off. Type the path to go further."
    );
    assert!(!p.can_next);
    assert_eq!(p.reason, "Choose a folder first.");

    w.send(Ev::FolderWizardEntered {
        name: "docs".into(),
    });
    browsed(&mut w, "/docs", Some("/"), vec![]);
    let p = page(&w.view()).unwrap();
    assert_eq!(p.folder.path, "/docs");
    assert!(p.folder.can_up);
    let crumbs: Vec<_> = p.folder.crumbs.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(crumbs, ["/", "/docs"]);
    assert!(p.can_next);
    assert_eq!(p.reason, "");
}

#[test]
fn a_refused_folder_is_said_on_the_step() {
    let mut w = open();
    browsed(&mut w, "/", None, vec![]);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/nope".into(),
    });
    w.send(Ev::FolderWizardBrowsed {
        path: "/nope".into(),
        result: Err(BrowseFailure::NotFound),
    });
    let p = page(&w.view()).unwrap();
    assert_eq!(p.folder.error, "That folder does not exist on the Server.");
    assert!(!p.can_next);
}

#[test]
fn where_it_shows_offers_the_servers_databases_and_a_new_one() {
    let mut w = open();
    chosen(&mut w);
    w.send(Ev::FolderWizardNext);
    let view = w.view();
    let p = page(&view).unwrap();
    assert_eq!(p.step, 1);
    assert!(p.can_back);
    assert_eq!(p.where_it_shows.choices, ["notes", "New Database"]);
    assert!(!p.where_it_shows.locked);
    // choosing the entry past the Databases is the new Database
    assert_eq!(
        source_event(&view, 1),
        Some(Ev::FolderWizardSourceChosen {
            source: SourceChoice::New
        })
    );
    assert_eq!(
        source_event(&view, 0),
        Some(Ev::FolderWizardSourceChosen {
            source: SourceChoice::Existing("notes".into())
        })
    );
    assert_eq!(source_event(&view, 5), None);
}

#[test]
fn what_to_skip_names_the_presets_and_a_preset_toggles_by_index() {
    let mut w = open();
    chosen(&mut w);
    w.send(Ev::FolderWizardNext);
    w.send(Ev::FolderWizardNext);
    let view = w.view();
    let p = page(&view).unwrap();
    assert_eq!(p.step, 2);
    let names: Vec<_> = p.skip.presets.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, [".git", "node_modules", "caches", "thumbnails"]);
    assert_eq!(
        preset_event(&view, 1),
        Some(Ev::FolderWizardPresetToggled {
            preset: SkipPreset::NodeModules
        })
    );
    assert_eq!(preset_event(&view, 9), None);
}

#[test]
fn editing_a_root_titles_the_wizard_and_locks_the_source() {
    let mut w = window();
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: Some(FolderWizardTarget {
            database: "notes".into(),
            root: 0,
        }),
    });
    w.drain_commands();
    browsed(&mut w, "/srv/notes", Some("/srv"), vec![]);
    let p = page(&w.view()).unwrap();
    assert_eq!(p.title, "Edit a folder");
    w.send(Ev::FolderWizardNext);
    assert!(page(&w.view()).unwrap().where_it_shows.locked);
}
