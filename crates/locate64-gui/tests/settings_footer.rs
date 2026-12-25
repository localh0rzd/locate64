//! The Settings window's footer, the commits that must not happen behind the close question, and
//! the reports of the inline forms the window holds for the model.

use locate64_core::settings_window::{
    AccessAction, AccessRuleForm, AdminAction, AdminCall, AdminOutcome, CloseAnswer, FieldId,
    ListedUser, Platform, ServerDatabaseAction, ServerDatabaseForm, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_gui::settings_access_rows::{AccessAct, AccessRow, AccessUi};
use locate64_gui::settings_admin_rows::{Act, AdminKind, AdminRow, AdminUi};
use locate64_gui::settings_footer::{footer, held_back, sync_forms};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n\n[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\n";

/// The window as the app drives it: an event, then the forms, then the view.
struct App {
    model: SettingsWindow,
    admin: AdminUi,
    access: AccessUi,
}

impl App {
    fn new() -> App {
        let model = SettingsWindow::new(
            DOC,
            Platform {
                admin_servers: vec![SRV.into()],
                ..Platform::default()
            },
        )
        .unwrap();
        let mut app = App {
            model,
            admin: AdminUi::default(),
            access: AccessUi::default(),
        };
        app.send(Ev::Opened);
        app.send(Ev::ServerDatabasesRequested { server: SRV.into() });
        app.respond(
            AdminCall::Databases(ServerDatabaseAction::List),
            AdminOutcome::ServerDatabases(vec![]),
        );
        app.send(Ev::AdminUsersRequested { server: SRV.into() });
        app.respond(
            AdminAction::ListUsers.call(),
            AdminOutcome::Users(vec![ListedUser {
                name: "ann".into(),
                is_admin: false,
                disabled: false,
                managed: Default::default(),
            }]),
        );
        app.send(Ev::AccessUserSelected {
            server: SRV.into(),
            user: "ann".into(),
        });
        app.respond(
            AdminCall::Access(AccessAction::ListDatabases),
            AdminOutcome::Databases(vec!["main".into()]),
        );
        app.model.drain_commands();
        app
    }

    fn respond(&mut self, call: AdminCall, outcome: AdminOutcome) {
        self.send(Ev::AdminResponded {
            server: SRV.into(),
            call,
            result: Ok(outcome),
        });
    }

    fn send(&mut self, event: Ev) {
        self.admin.observe(&event);
        self.access.observe(&event);
        self.model.send(event);
        self.sync();
    }

    fn sync(&mut self) {
        sync_forms(&mut self.model, &mut self.admin, &mut self.access);
        let view = self.model.view();
        self.admin.lines(&view);
        self.access.lines(&view);
    }

    /// A control of the Database form, or of the list around it.
    fn database(&mut self, row: AdminRow, act: Act) {
        let view = self.model.view();
        let lines = self.admin.lines(&view);
        let at = lines.iter().find(|(r, _)| r.row == row).unwrap().0.clone();
        if let Some(event) = self.admin.act(&at, act, &view) {
            self.send(event);
        } else {
            self.sync();
        }
    }

    fn access(&mut self, row: AccessRow, act: AccessAct) {
        let view = self.model.view();
        let lines = self.access.lines(&view);
        let at = lines.iter().find(|(r, _)| r.row == row).unwrap().0.clone();
        if let Some(event) = self.access.act(&at, act, &view) {
            self.send(event);
        } else {
            self.sync();
        }
    }

    fn database_form(&self) -> Option<ServerDatabaseForm> {
        self.model.view().admin.unwrap().servers[0]
            .databases
            .form
            .clone()
    }

    fn access_form(&self) -> Option<AccessRuleForm> {
        self.model.view().admin.unwrap().servers[0]
            .access
            .form
            .clone()
    }

    fn database_form_open(&mut self) -> bool {
        let view = self.model.view();
        self.admin
            .lines(&view)
            .iter()
            .any(|(_, l)| l.kind == AdminKind::FormTools)
    }

    fn typed_path(&mut self) -> String {
        let view = self.model.view();
        let lines = self.access.lines(&view);
        lines
            .iter()
            .find(|(r, _)| r.row == AccessRow::FormPath)
            .unwrap()
            .1
            .text
            .clone()
    }

    fn save_label(&self) -> String {
        footer(&self.model.view()).label
    }
}

#[test]
fn the_footer_reads_close_until_something_is_pending() {
    let mut app = App::new();
    let shown = footer(&app.model.view());
    assert_eq!((shown.label.as_str(), shown.save), ("Close", false));
    assert_eq!(shown.status, "");
    let database = app.model.view().databases[0].id;
    app.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(database),
        value: "music".into(),
    });
    let shown = footer(&app.model.view());
    assert_eq!((shown.label.as_str(), shown.save), ("Save", true));
}

#[test]
fn the_footer_says_that_a_save_is_waiting() {
    let mut app = App::new();
    app.database(AdminRow::NewDatabase, Act::New);
    app.database(AdminRow::FormName, Act::Edited("photos".into()));
    app.send(Ev::FooterPressed);
    assert_eq!(
        footer(&app.model.view()).status,
        "Saving, then closing\u{2026}"
    );
}

#[test]
fn a_field_left_behind_the_close_question_is_not_committed() {
    let mut app = App::new();
    let database = app.model.view().databases[0].id;
    let field = FieldId::DatabaseName(database);
    app.send(Ev::FieldEdited {
        field: field.clone(),
        value: "music".into(),
    });
    let commit = Ev::FieldCommitted { field };
    assert!(!held_back(&app.model.view(), &commit));
    app.send(Ev::CloseRequested);
    for commit in [
        commit,
        Ev::HistoryLimitCommitted,
        Ev::ThumbnailNetworkLimitCommitted,
        Ev::ThumbnailMountLimitSet {
            mount: "/mnt/a".into(),
            limit: "5".into(),
        },
        Ev::AdminPublicUrlSet {
            server: SRV.into(),
            url: "https://a.test".into(),
        },
    ] {
        assert!(held_back(&app.model.view(), &commit), "{commit:?}");
    }
    // what is typed is still heard, and the answer is
    for heard in [
        Ev::HistoryLimitEdited("4".into()),
        Ev::CloseQuestionAnswered {
            answer: CloseAnswer::Discard,
        },
        Ev::CloseRequested,
    ] {
        assert!(!held_back(&app.model.view(), &heard), "{heard:?}");
    }
    app.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    let commands = app.model.drain_commands();
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. })),
        "{commands:?}"
    );
}

#[test]
fn every_change_of_a_new_database_form_is_reported() {
    let mut app = App::new();
    app.database(AdminRow::NewDatabase, Act::New);
    assert_eq!(app.database_form(), None, "untouched");
    assert_eq!(app.save_label(), "Close");
    app.database(AdminRow::FormName, Act::Edited("photos".into()));
    let form = app.database_form().unwrap();
    assert!(!form.replaces);
    assert_eq!(form.spec.name, "photos");
    assert_eq!(app.save_label(), "Save");
    app.database(AdminRow::FormName, Act::Edited(String::new()));
    assert_eq!(app.database_form(), None);
    assert!(
        app.database_form_open(),
        "typed back to nothing, it stays open"
    );
}

#[test]
fn a_pattern_still_in_a_roots_add_field_is_part_of_the_form() {
    let mut app = App::new();
    app.database(AdminRow::NewDatabase, Act::New);
    app.database(AdminRow::FormRootTools(0), Act::Edited("build/".into()));
    assert_eq!(
        app.database_form().unwrap().spec.roots[0].exclude,
        ["build/"]
    );
    assert_eq!(app.save_label(), "Save");
}

#[test]
fn cancel_takes_the_database_form_from_the_model() {
    let mut app = App::new();
    app.database(AdminRow::NewDatabase, Act::New);
    app.database(AdminRow::FormName, Act::Edited("photos".into()));
    app.database(AdminRow::FormTools, Act::Cancel);
    assert_eq!(app.database_form(), None);
    assert_eq!(app.save_label(), "Close");
}

#[test]
fn a_database_form_the_model_drops_closes() {
    let mut app = App::new();
    app.database(AdminRow::NewDatabase, Act::New);
    app.database(AdminRow::FormName, Act::Edited("photos".into()));
    app.send(Ev::CloseRequested);
    app.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert!(!app.database_form_open());
}

#[test]
fn every_change_of_an_access_rule_form_is_reported_and_discard_empties_it() {
    let mut app = App::new();
    assert_eq!(app.access_form(), None, "untouched");
    app.access(AccessRow::FormPath, AccessAct::Edited("/r".into()));
    let form = app.access_form().unwrap();
    assert_eq!(
        (form.id, form.database.as_str(), form.path.as_str()),
        (None, "main", "/r")
    );
    assert_eq!(app.save_label(), "Save");
    app.send(Ev::CloseRequested);
    app.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert_eq!(app.access_form(), None);
    assert_eq!(app.typed_path(), "");
}
