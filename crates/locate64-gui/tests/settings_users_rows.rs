//! The Admin → Users part of the Settings window as flat lines, and the model
//! events their controls stand for.

use locate64_core::settings_window::{
    AdminAction, AdminFailure, AdminOutcome, ListedUser, ManagedBy, ManagedUser, Platform, Secret,
    SettingsWindow, SettingsWindowEvent as Ev,
};
use locate64_gui::settings_users_rows::{UserAct, UserKind, UserLine, UserRef, UserRow, UsersUi};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn user(name: &str, is_admin: bool, disabled: bool) -> ListedUser {
    ListedUser {
        name: name.into(),
        is_admin,
        disabled,
        managed: ManagedUser::default(),
    }
}

fn respond(
    w: &mut SettingsWindow,
    action: AdminAction,
    result: Result<AdminOutcome, AdminFailure>,
) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: action.call(),
        result,
    });
}

/// admin, ann (seed-managed password), bob (disabled), listed.
fn window() -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    let mut ann = user("ann", false, false);
    ann.managed.password = Some(ManagedBy::Seed);
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![
            user("admin", true, false),
            ann,
            user("bob", false, true),
        ])),
    );
    w.drain_commands();
    w
}

fn target(row: UserRow) -> UserRef {
    UserRef {
        server: SRV.into(),
        row,
    }
}

fn line(lines: &[(UserRef, UserLine)], row: UserRow) -> &UserLine {
    &lines
        .iter()
        .find(|(r, _)| r.row == row)
        .unwrap_or_else(|| panic!("no line for {row:?}"))
        .1
}

fn act(ui: &mut UsersUi, w: &SettingsWindow, row: UserRow, act: UserAct) -> Option<Ev> {
    ui.act(&target(row), act, &w.view())
}

#[test]
fn there_are_no_lines_without_an_administered_server() {
    let w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    assert!(UsersUi::default().lines(&w.view()).is_empty());
}

#[test]
fn the_section_asks_each_server_for_its_users_once() {
    let w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    let mut ui = UsersUi::default();
    assert_eq!(
        ui.sections_to_open(&w.view()),
        vec![Ev::AdminUsersRequested { server: SRV.into() }]
    );
    assert!(ui.sections_to_open(&w.view()).is_empty());
}

#[test]
fn users_are_listed_with_their_role_and_state() {
    let w = window();
    let lines = UsersUi::default().lines(&w.view());
    let kinds: Vec<UserKind> = lines.iter().map(|(_, l)| l.kind).collect();
    assert_eq!(
        kinds,
        [
            UserKind::Server,
            UserKind::User,
            UserKind::User,
            UserKind::User,
            UserKind::AddName,
            UserKind::AddPassword
        ]
    );
    let admin = line(&lines, UserRow::User("admin".into()));
    assert_eq!(admin.text, "admin");
    assert!(admin.is_admin && !admin.disabled);
    assert!(!admin.can_disable && !admin.can_delete && admin.can_reset);
    let bob = line(&lines, UserRow::User("bob".into()));
    assert!(bob.disabled && !bob.is_admin);
    assert!(bob.disabled && bob.can_disable && bob.can_delete);
    let ann = line(&lines, UserRow::User("ann".into()));
    assert!(!ann.disabled && !ann.is_admin);
    assert!(!ann.can_reset);
    assert!(ann.reason.contains("seed file"), "{}", ann.reason);
}

#[test]
fn the_server_line_shows_loading_and_the_models_error() {
    let mut w = window();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    let lines = UsersUi::default().lines(&w.view());
    let server = line(&lines, UserRow::Server);
    assert_eq!(server.text, SRV);
    assert!(server.busy);
    respond(
        &mut w,
        AdminAction::ListUsers,
        Err(AdminFailure::NotAllowed),
    );
    let lines = UsersUi::default().lines(&w.view());
    let server = line(&lines, UserRow::Server);
    assert!(!server.busy);
    assert_eq!(server.error, "Only the Admin may do this.");
}

#[test]
fn refresh_asks_for_the_users_again() {
    let w = window();
    let mut ui = UsersUi::default();
    assert_eq!(
        act(&mut ui, &w, UserRow::Server, UserAct::Refresh),
        Some(Ev::AdminUsersRequested { server: SRV.into() })
    );
}

#[test]
fn the_add_form_keeps_what_was_typed_and_sends_the_user_with_the_password() {
    let w = window();
    let mut ui = UsersUi::default();
    assert_eq!(
        act(&mut ui, &w, UserRow::AddName, UserAct::Edited("cy".into())),
        None
    );
    act(
        &mut ui,
        &w,
        UserRow::AddPassword,
        UserAct::Edited("pw1".into()),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(line(&lines, UserRow::AddName).text, "cy");
    assert_eq!(line(&lines, UserRow::AddPassword).text, "pw1");
    assert_eq!(
        act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit),
        Some(Ev::AdminUserCreateRequested {
            server: SRV.into(),
            name: "cy".into(),
            password: Secret::new("pw1"),
        })
    );
}

#[test]
fn a_created_user_clears_the_add_form_once_listed() {
    let mut w = window();
    let mut ui = UsersUi::default();
    act(&mut ui, &w, UserRow::AddName, UserAct::Edited("cy".into()));
    act(
        &mut ui,
        &w,
        UserRow::AddPassword,
        UserAct::Edited("pw".into()),
    );
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    // not listed yet: the name stays
    assert_eq!(line(&ui.lines(&w.view()), UserRow::AddName).text, "cy");
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![
            user("admin", true, false),
            user("cy", false, false),
        ])),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(line(&lines, UserRow::AddName).text, "");
    assert_eq!(line(&lines, UserRow::AddPassword).text, "");
}

#[test]
fn an_empty_name_or_password_is_refused_by_the_model_and_shown() {
    let mut w = window();
    let mut ui = UsersUi::default();
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    let lines = ui.lines(&w.view());
    assert_eq!(
        line(&lines, UserRow::Server).error,
        "Give the new User a name."
    );
}

#[test]
fn the_models_failures_have_text() {
    for (failure, text) in [
        (AdminFailure::UserExists, "A User with that name exists."),
        (
            AdminFailure::AdminProtected,
            "The Admin cannot be changed this way.",
        ),
        (
            AdminFailure::NotFound,
            "The Server does not know that User.",
        ),
        (AdminFailure::Invalid, "The Server did not accept that."),
    ] {
        let mut w = window();
        respond(
            &mut w,
            AdminAction::CreateUser {
                name: "cy".into(),
                password: Secret::new("x"),
            },
            Err(failure),
        );
        let lines = UsersUi::default().lines(&w.view());
        assert_eq!(line(&lines, UserRow::Server).error, text);
    }
}

#[test]
fn the_switch_disables_and_enables() {
    let w = window();
    let mut ui = UsersUi::default();
    assert_eq!(
        act(
            &mut ui,
            &w,
            UserRow::User("ann".into()),
            UserAct::SetDisabled(true)
        ),
        Some(Ev::AdminUserDisabledSet {
            server: SRV.into(),
            name: "ann".into(),
            disabled: true
        })
    );
    assert_eq!(
        act(
            &mut ui,
            &w,
            UserRow::User("bob".into()),
            UserAct::SetDisabled(false)
        ),
        Some(Ev::AdminUserDisabledSet {
            server: SRV.into(),
            name: "bob".into(),
            disabled: false
        })
    );
}

#[test]
fn deleting_asks_for_confirmation_first() {
    let mut w = window();
    let mut ui = UsersUi::default();
    let event = act(&mut ui, &w, UserRow::User("bob".into()), UserAct::Delete).unwrap();
    assert_eq!(
        event,
        Ev::AdminUserDeleteRequested {
            server: SRV.into(),
            name: "bob".into()
        }
    );
    w.send(event);
    let lines = ui.lines(&w.view());
    let confirm = line(&lines, UserRow::DeleteConfirm("bob".into()));
    assert!(confirm.prompt.contains("bob"));
    assert_eq!(
        act(
            &mut ui,
            &w,
            UserRow::DeleteConfirm("bob".into()),
            UserAct::Confirm
        ),
        Some(Ev::AdminUserDeleteConfirmed { server: SRV.into() })
    );
    assert_eq!(
        act(
            &mut ui,
            &w,
            UserRow::DeleteConfirm("bob".into()),
            UserAct::Keep
        ),
        Some(Ev::AdminUserDeleteCancelled { server: SRV.into() })
    );
}

#[test]
fn a_seeded_user_says_why_it_cannot_be_deleted() {
    let mut w = window();
    let mut seeded = user("sue", false, false);
    seeded.managed.exists = Some(ManagedBy::Env);
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![seeded])),
    );
    let lines = UsersUi::default().lines(&w.view());
    let sue = line(&lines, UserRow::User("sue".into()));
    assert!(!sue.can_delete);
    assert!(
        sue.reason.contains("environment variable"),
        "{}",
        sue.reason
    );
}

#[test]
fn the_reset_form_opens_sends_the_password_and_closes() {
    let w = window();
    let mut ui = UsersUi::default();
    assert_eq!(
        act(&mut ui, &w, UserRow::User("bob".into()), UserAct::OpenReset),
        None
    );
    let lines = ui.lines(&w.view());
    assert_eq!(
        line(&lines, UserRow::Reset("bob".into())).kind,
        UserKind::Reset
    );
    act(
        &mut ui,
        &w,
        UserRow::Reset("bob".into()),
        UserAct::Edited("new".into()),
    );
    let event = act(&mut ui, &w, UserRow::Reset("bob".into()), UserAct::Submit);
    assert_eq!(
        event,
        Some(Ev::AdminPasswordResetRequested {
            server: SRV.into(),
            name: "bob".into(),
            password: Secret::new("new"),
        })
    );
    let mut w = w;
    w.send(event.unwrap());
    // sent, not answered: still open
    assert!(has_reset(&mut ui, &w, "bob"));
    // the call went through and the list reloads
    let answer = Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::ResetPassword {
            name: "bob".into(),
            password: Secret::new("new"),
        }
        .call(),
        result: Ok(AdminOutcome::Done),
    };
    ui.observe(&answer);
    w.send(answer);
    assert!(!has_reset(&mut ui, &w, "bob"));
}

fn has_reset(ui: &mut UsersUi, w: &SettingsWindow, name: &str) -> bool {
    ui.lines(&w.view())
        .iter()
        .any(|(r, _)| r.row == UserRow::Reset(name.into()))
}

#[test]
fn a_refused_reset_stays_open_with_what_was_typed() {
    let mut w = window();
    let mut ui = UsersUi::default();
    act(&mut ui, &w, UserRow::User("bob".into()), UserAct::OpenReset);
    let event = act(&mut ui, &w, UserRow::Reset("bob".into()), UserAct::Submit).unwrap();
    w.send(event);
    let lines = ui.lines(&w.view());
    assert_eq!(line(&lines, UserRow::Server).error, "Give the password.");
    assert!(has_reset(&mut ui, &w, "bob"));
    // a Server failure keeps it open too
    act(
        &mut ui,
        &w,
        UserRow::Reset("bob".into()),
        UserAct::Edited("x".into()),
    );
    let event = act(&mut ui, &w, UserRow::Reset("bob".into()), UserAct::Submit).unwrap();
    w.send(event);
    let answer = Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::ResetPassword {
            name: "bob".into(),
            password: Secret::new("x"),
        }
        .call(),
        result: Err(AdminFailure::Invalid),
    };
    ui.observe(&answer);
    w.send(answer);
    let lines = ui.lines(&w.view());
    assert_eq!(line(&lines, UserRow::Reset("bob".into())).text, "x");
}

#[test]
fn the_reset_form_can_be_cancelled_and_not_opened_for_a_managed_password() {
    let w = window();
    let mut ui = UsersUi::default();
    act(&mut ui, &w, UserRow::User("ann".into()), UserAct::OpenReset);
    assert!(
        !ui.lines(&w.view())
            .iter()
            .any(|(r, _)| r.row == UserRow::Reset("ann".into()))
    );
    act(&mut ui, &w, UserRow::User("bob".into()), UserAct::OpenReset);
    act(&mut ui, &w, UserRow::Reset("bob".into()), UserAct::Cancel);
    assert!(
        !ui.lines(&w.view())
            .iter()
            .any(|(r, _)| r.row == UserRow::Reset("bob".into()))
    );
}

#[test]
fn a_reset_form_of_a_user_that_is_gone_closes() {
    let mut w = window();
    let mut ui = UsersUi::default();
    act(&mut ui, &w, UserRow::User("bob".into()), UserAct::OpenReset);
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![user("admin", true, false)])),
    );
    assert!(
        !ui.lines(&w.view())
            .iter()
            .any(|(r, _)| matches!(r.row, UserRow::Reset(_)))
    );
}

#[test]
fn a_not_signed_in_answer_drops_the_server_s_lines() {
    let mut w = window();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Err(AdminFailure::NotSignedIn),
    );
    assert!(UsersUi::default().lines(&w.view()).is_empty());
}

#[test]
fn a_failed_add_of_an_existing_name_keeps_the_form() {
    let mut w = window();
    let mut ui = UsersUi::default();
    act(&mut ui, &w, UserRow::AddName, UserAct::Edited("bob".into()));
    act(
        &mut ui,
        &w,
        UserRow::AddPassword,
        UserAct::Edited("pw".into()),
    );
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    respond(
        &mut w,
        AdminAction::CreateUser {
            name: "bob".into(),
            password: Secret::new("pw"),
        },
        Err(AdminFailure::UserExists),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(line(&lines, UserRow::AddName).text, "bob");
    assert_eq!(line(&lines, UserRow::AddPassword).text, "pw");
    assert_eq!(
        line(&lines, UserRow::Server).error,
        "A User with that name exists."
    );
}

#[test]
fn a_refused_add_keeps_the_typed_password() {
    let mut w = window();
    let mut ui = UsersUi::default();
    act(
        &mut ui,
        &w,
        UserRow::AddPassword,
        UserAct::Edited("pw".into()),
    );
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    let lines = ui.lines(&w.view());
    assert_eq!(
        line(&lines, UserRow::Server).error,
        "Give the new User a name."
    );
    assert_eq!(line(&lines, UserRow::AddPassword).text, "pw");
}

#[test]
fn each_server_has_its_own_add_form() {
    const OTHER: &str = "http://other.test";
    let w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into(), OTHER.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    let mut ui = UsersUi::default();
    let on = |server: &str, row| UserRef {
        server: server.into(),
        row,
    };
    ui.act(
        &on(SRV, UserRow::AddName),
        UserAct::Edited("ann".into()),
        &w.view(),
    );
    ui.act(
        &on(OTHER, UserRow::AddName),
        UserAct::Edited("cy".into()),
        &w.view(),
    );
    let lines = ui.lines(&w.view());
    let name_of = |server: &str| {
        lines
            .iter()
            .find(|(r, _)| r.server == server && r.row == UserRow::AddName)
            .unwrap()
            .1
            .text
            .clone()
    };
    assert_eq!(name_of(SRV), "ann");
    assert_eq!(name_of(OTHER), "cy");
}

#[test]
fn the_admin_has_no_switch_or_delete_and_a_managed_user_has_them_read_only() {
    let mut w = window();
    let mut managed = user("meg", false, true);
    managed.managed.disabled = Some(ManagedBy::Seed);
    managed.managed.exists = Some(ManagedBy::Seed);
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![
            user("admin", true, false),
            managed,
        ])),
    );
    let lines = UsersUi::default().lines(&w.view());
    let admin = line(&lines, UserRow::User("admin".into()));
    assert!(!admin.show_disable && !admin.show_delete);
    let meg = line(&lines, UserRow::User("meg".into()));
    assert!(meg.show_disable && meg.show_delete);
    assert!(!meg.can_disable && !meg.can_delete);
    assert!(meg.disabled);
}

#[test]
fn the_add_form_is_asked_for_by_the_server_line_and_closes_on_cancel() {
    let w = window();
    let mut ui = UsersUi::default();
    let lines = ui.lines(&w.view());
    assert!(!line(&lines, UserRow::AddName).open);
    assert_eq!(act(&mut ui, &w, UserRow::Server, UserAct::OpenAdd), None);
    act(&mut ui, &w, UserRow::AddName, UserAct::Edited("cy".into()));
    let lines = ui.lines(&w.view());
    assert!(line(&lines, UserRow::AddName).open);
    // Cancel closes it and forgets what was typed
    act(&mut ui, &w, UserRow::AddName, UserAct::Cancel);
    let lines = ui.lines(&w.view());
    assert!(!line(&lines, UserRow::AddName).open);
    assert_eq!(line(&lines, UserRow::AddName).text, "");
}

#[test]
fn a_created_user_closes_the_add_form_once_listed() {
    let mut w = window();
    let mut ui = UsersUi::default();
    act(&mut ui, &w, UserRow::Server, UserAct::OpenAdd);
    act(&mut ui, &w, UserRow::AddName, UserAct::Edited("cy".into()));
    act(
        &mut ui,
        &w,
        UserRow::AddPassword,
        UserAct::Edited("pw".into()),
    );
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    // sent, not answered: still open
    assert!(line(&ui.lines(&w.view()), UserRow::AddName).open);
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![
            user("admin", true, false),
            user("cy", false, false),
        ])),
    );
    assert!(!line(&ui.lines(&w.view()), UserRow::AddName).open);
}

#[test]
fn a_form_opened_later_does_not_show_an_old_error_but_its_own() {
    let mut w = window();
    let mut ui = UsersUi::default();
    // a refused add leaves the Server line's error
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    let lines = ui.lines(&w.view());
    assert_eq!(
        line(&lines, UserRow::AddName).error,
        "Give the new User a name."
    );
    act(&mut ui, &w, UserRow::AddName, UserAct::Cancel);
    // the form opened again is free of it, though the Server line still has it
    act(&mut ui, &w, UserRow::Server, UserAct::OpenAdd);
    let lines = ui.lines(&w.view());
    assert_eq!(line(&lines, UserRow::AddName).error, "");
    assert_eq!(
        line(&lines, UserRow::Server).error,
        "Give the new User a name."
    );
    // its own refusal, even the same one, shows
    let event = act(&mut ui, &w, UserRow::AddPassword, UserAct::Submit).unwrap();
    w.send(event);
    let lines = ui.lines(&w.view());
    assert_eq!(
        line(&lines, UserRow::AddName).error,
        "Give the new User a name."
    );
}

#[test]
fn a_failed_revoke_after_the_dialog_was_closed_shows_at_the_server_line() {
    use locate64_core::settings_window::CredentialAction;
    let mut w = window();
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.send(Ev::AdminCredentialsClosed { server: SRV.into() });
    respond(
        &mut w,
        AdminAction::Credentials(CredentialAction::RevokeToken {
            user: "ann".into(),
            id: 1,
        }),
        Err(AdminFailure::NotAllowed),
    );
    let lines = UsersUi::default().lines(&w.view());
    assert_eq!(
        line(&lines, UserRow::Server).error,
        "Only the Admin may do this."
    );
}
