//! Server administration of the settings model: the Admin-only Users
//! section (list, create, disable, delete, reset a password), driven by
//! scripted Server responses.

use locate64_core::TokenStorage;
use locate64_core::settings_window::{
    AdminAction, AdminFailure, AdminOutcome, AdminServerView, ConnectionFailure, ConnectionInfo,
    ConnectionStatus, ListedUser, Platform, Secret, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev,
};

const SRV: &str = "http://srv.test";

const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn admin_window() -> SettingsWindow {
    SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap()
}

/// A native window with the Server signed in (token id 5), without admin status.
fn native() -> SettingsWindow {
    SettingsWindow::new(
        "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_id = 5\ntoken_storage = \"file\"\n",
        Platform::default(),
    )
    .unwrap()
}

fn tested(w: &mut SettingsWindow, is_admin: bool) {
    w.send(Ev::ConnectionTested {
        url: SRV.into(),
        result: Ok(ConnectionInfo {
            version: None,
            username: "admin".into(),
            is_admin,
        }),
    });
}

fn user(name: &str, is_admin: bool, disabled: bool) -> ListedUser {
    ListedUser {
        name: name.into(),
        is_admin,
        disabled,
        managed: Default::default(),
    }
}

fn users() -> Vec<ListedUser> {
    vec![
        user("admin", true, false),
        user("ann", false, false),
        user("bob", false, true),
    ]
}

fn view(w: &SettingsWindow) -> AdminServerView {
    w.view().admin.unwrap().servers.into_iter().next().unwrap()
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

/// A window whose Users list is loaded, with the commands drained.
fn loaded() -> SettingsWindow {
    let mut w = admin_window();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    w.drain_commands();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(users())),
    );
    w.drain_commands();
    w
}

fn requests(cmds: &[Cmd]) -> Vec<AdminAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_section_is_absent_for_a_non_admin() {
    let w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    assert!(w.view().admin.is_none());
}

#[test]
fn the_section_is_present_for_an_admin() {
    let w = admin_window();
    let admin = w.view().admin.unwrap();
    assert_eq!(admin.servers.len(), 1);
    assert_eq!(admin.servers[0].server, SRV);
}

#[test]
fn a_non_admin_never_emits_admin_requests() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    w.send(Ev::AdminUserCreateRequested {
        server: SRV.into(),
        name: "cy".into(),
        password: Secret::new("pw"),
    });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn opening_the_section_lists_users_with_the_servers_token_storage() {
    let mut w = admin_window();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::AdminRequest {
        server: SRV.into(),
        storage: TokenStorage::File,
        pin: None,
        action: AdminAction::ListUsers,
    }));
    assert!(view(&w).loading);
}

#[test]
fn listed_users_are_rendered_and_admins_cannot_be_disabled_or_deleted() {
    let w = loaded();
    let v = view(&w);
    assert!(!v.loading);
    let rows: Vec<_> = v
        .users
        .iter()
        .map(|u| (u.name.as_str(), u.disabled, u.can_disable, u.can_delete))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("admin", false, false, false),
            ("ann", false, true, true),
            ("bob", true, true, true),
        ]
    );
}

#[test]
fn an_unreachable_server_shows_an_error_and_keeps_the_list() {
    let mut w = loaded();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    w.drain_commands();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Err(AdminFailure::Unreachable),
    );
    let v = view(&w);
    assert_eq!(v.error.unwrap().id, "settings-admin-error-unreachable");
    assert_eq!(v.users.len(), 3);
    assert!(!v.loading);
}

#[test]
fn a_refused_list_says_the_user_is_not_an_admin() {
    let mut w = admin_window();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    w.drain_commands();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Err(AdminFailure::NotAllowed),
    );
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-not-allowed"
    );
}

#[test]
fn creating_a_user_emits_the_call_and_refreshes_the_list_on_success() {
    let mut w = loaded();
    w.send(Ev::AdminUserCreateRequested {
        server: SRV.into(),
        name: "cy".into(),
        password: Secret::new("pw"),
    });
    let create = AdminAction::CreateUser {
        name: "cy".into(),
        password: Secret::new("pw"),
    };
    assert_eq!(requests(&w.drain_commands()), vec![create.clone()]);
    respond(&mut w, create, Ok(AdminOutcome::Done));
    assert_eq!(requests(&w.drain_commands()), vec![AdminAction::ListUsers]);
    assert!(view(&w).error.is_none());
}

#[test]
fn creating_a_user_needs_a_name_and_a_password() {
    let mut w = loaded();
    w.send(Ev::AdminUserCreateRequested {
        server: SRV.into(),
        name: " ".into(),
        password: Secret::new("pw"),
    });
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-name-empty"
    );
    w.send(Ev::AdminUserCreateRequested {
        server: SRV.into(),
        name: "cy".into(),
        password: Secret::new(""),
    });
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-password-empty"
    );
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_taken_name_is_reported_and_nothing_is_refreshed() {
    let mut w = loaded();
    let create = AdminAction::CreateUser {
        name: "ann".into(),
        password: Secret::new("pw"),
    };
    w.send(Ev::AdminUserCreateRequested {
        server: SRV.into(),
        name: "ann".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    respond(&mut w, create, Err(AdminFailure::UserExists));
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-user-exists"
    );
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn disabling_and_enabling_a_user_emit_the_call() {
    let mut w = loaded();
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "ann".into(),
        disabled: true,
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![AdminAction::SetDisabled {
            name: "ann".into(),
            disabled: true
        }]
    );
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "bob".into(),
        disabled: false,
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![AdminAction::SetDisabled {
            name: "bob".into(),
            disabled: false
        }]
    );
}

#[test]
fn the_admin_can_be_enabled_though_not_disabled() {
    let mut w = loaded();
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "admin".into(),
        disabled: false,
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![AdminAction::SetDisabled {
            name: "admin".into(),
            disabled: false
        }]
    );
}

#[test]
fn the_admin_cannot_be_disabled_from_the_window() {
    let mut w = loaded();
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "admin".into(),
        disabled: true,
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-admin-protected"
    );
}

#[test]
fn a_server_that_protects_the_admin_is_reported() {
    let mut w = loaded();
    let action = AdminAction::SetDisabled {
        name: "ann".into(),
        disabled: true,
    };
    respond(&mut w, action, Err(AdminFailure::AdminProtected));
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-admin-protected"
    );
}

#[test]
fn resetting_a_password_emits_the_call_and_never_prints_it() {
    let mut w = loaded();
    w.send(Ev::AdminPasswordResetRequested {
        server: SRV.into(),
        name: "ann".into(),
        password: Secret::new("hunter2"),
    });
    let cmds = w.drain_commands();
    assert_eq!(
        requests(&cmds),
        vec![AdminAction::ResetPassword {
            name: "ann".into(),
            password: Secret::new("hunter2")
        }]
    );
    assert!(!format!("{cmds:?}").contains("hunter2"));
}

#[test]
fn an_empty_reset_password_is_refused_locally() {
    let mut w = loaded();
    w.send(Ev::AdminPasswordResetRequested {
        server: SRV.into(),
        name: "ann".into(),
        password: Secret::new(""),
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(
        view(&w).error.unwrap().id,
        "settings-admin-error-password-empty"
    );
}

#[test]
fn deleting_a_user_asks_first_and_then_calls_and_refreshes() {
    let mut w = loaded();
    w.send(Ev::AdminUserDeleteRequested {
        server: SRV.into(),
        name: "ann".into(),
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert_eq!(view(&w).pending_delete.as_deref(), Some("ann"));

    w.send(Ev::AdminUserDeleteConfirmed { server: SRV.into() });
    let delete = AdminAction::DeleteUser { name: "ann".into() };
    assert_eq!(requests(&w.drain_commands()), vec![delete.clone()]);
    assert_eq!(view(&w).pending_delete, None);

    respond(&mut w, delete, Ok(AdminOutcome::Done));
    assert_eq!(requests(&w.drain_commands()), vec![AdminAction::ListUsers]);
}

#[test]
fn cancelling_a_delete_emits_nothing() {
    let mut w = loaded();
    w.send(Ev::AdminUserDeleteRequested {
        server: SRV.into(),
        name: "ann".into(),
    });
    w.send(Ev::AdminUserDeleteCancelled { server: SRV.into() });
    assert_eq!(view(&w).pending_delete, None);
    w.send(Ev::AdminUserDeleteConfirmed { server: SRV.into() });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn the_admin_cannot_be_asked_to_be_deleted() {
    let mut w = loaded();
    w.send(Ev::AdminUserDeleteRequested {
        server: SRV.into(),
        name: "admin".into(),
    });
    assert_eq!(view(&w).pending_delete, None);
}

#[test]
fn a_failed_mutation_shows_the_error_and_does_not_refresh() {
    let mut w = loaded();
    let action = AdminAction::DeleteUser { name: "ann".into() };
    respond(&mut w, action, Err(AdminFailure::NotFound));
    assert_eq!(view(&w).error.unwrap().id, "settings-admin-error-not-found");
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_server_error_and_an_invalid_request_have_their_own_messages() {
    let mut w = loaded();
    let action = AdminAction::DeleteUser { name: "ann".into() };
    respond(&mut w, action.clone(), Err(AdminFailure::ServerError));
    assert_eq!(view(&w).error.unwrap().id, "settings-admin-error-server");
    respond(&mut w, action, Err(AdminFailure::Invalid));
    assert_eq!(view(&w).error.unwrap().id, "settings-admin-error-invalid");
}

#[test]
fn the_next_successful_call_clears_the_error() {
    let mut w = loaded();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Err(AdminFailure::Unreachable),
    );
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(users())),
    );
    assert!(view(&w).error.is_none());
}

#[test]
fn a_connection_test_decides_whether_the_section_shows() {
    let mut w = native();
    assert!(w.view().admin.is_none());
    w.send(Ev::TestConnectionRequested { url: SRV.into() });
    assert!(w.drain_commands().contains(&Cmd::TestConnection {
        url: SRV.into(),
        storage: TokenStorage::File,
        pin: None,
    }));
    tested(&mut w, true);
    assert_eq!(w.view().admin.unwrap().servers[0].server, SRV);
    tested(&mut w, false);
    assert!(w.view().admin.is_none());
}

#[test]
fn signing_in_probes_the_server_and_the_answer_leaves_the_connection_line_alone() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::SignInSubmitted {
        url: SRV.into(),
        username: "admin".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    w.send(Ev::SignInSucceeded {
        url: SRV.into(),
        username: "admin".into(),
        token_id: 5,
        token: Secret::new("l64_x"),
    });
    let cmds = w.drain_commands();
    let position = |f: fn(&Cmd) -> bool| cmds.iter().position(f).unwrap();
    let store = position(|c| matches!(c, Cmd::StoreSecret { .. }));
    let write = position(|c| matches!(c, Cmd::WriteConfig { .. }));
    let probe = position(|c| matches!(c, Cmd::TestConnection { .. }));
    assert!(
        store < write && write < probe,
        "stored, written, then asked"
    );

    tested(&mut w, true);
    assert_eq!(w.view().admin.unwrap().servers[0].server, SRV);
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Untested);
}

#[test]
fn opening_the_window_probes_each_signed_in_native_server() {
    let mut w = native();
    w.drain_commands();
    w.send(Ev::Opened);
    let mut commands = w.drain_commands();
    // its Databases are asked for too (the sync options)
    commands.retain(|c| !matches!(c, Cmd::FetchSyncDatabases { .. }));
    assert_eq!(
        commands,
        vec![Cmd::TestConnection {
            url: SRV.into(),
            storage: TokenStorage::File,
            pin: None,
        }]
    );
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Untested);
    tested(&mut w, true);
    assert!(w.view().admin.is_some());
}

#[test]
fn opening_probes_nothing_on_the_web_or_without_servers() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.drain_commands();
    w.send(Ev::Opened);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_rejected_token_drops_the_section_but_an_unreachable_server_keeps_it() {
    let mut w = native();
    tested(&mut w, true);
    w.send(Ev::TestConnectionRequested { url: SRV.into() });
    w.send(Ev::ConnectionTested {
        url: SRV.into(),
        result: Err(ConnectionFailure::Unreachable),
    });
    assert!(w.view().admin.is_some());
    w.send(Ev::TestConnectionRequested { url: SRV.into() });
    w.send(Ev::ConnectionTested {
        url: SRV.into(),
        result: Err(ConnectionFailure::Unauthorized),
    });
    assert!(w.view().admin.is_none());
}

#[test]
fn a_rejected_admin_call_drops_the_section() {
    let mut w = loaded();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Err(AdminFailure::NotSignedIn),
    );
    assert!(w.view().admin.is_none());
}

#[test]
fn signing_out_or_removing_the_server_drops_the_section() {
    let mut w = native();
    tested(&mut w, true);
    w.send(Ev::SignOutRequested { url: SRV.into() });
    w.send(Ev::TokenRevoked {
        url: SRV.into(),
        token_id: 5,
        result: Ok(()),
    });
    assert!(w.view().admin.is_none());

    let mut w = native();
    tested(&mut w, true);
    w.send(Ev::RemoveServerRequested { url: SRV.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    w.send(Ev::TokenRevoked {
        url: SRV.into(),
        token_id: 5,
        result: Ok(()),
    });
    assert!(w.view().admin.is_none());
}

#[test]
fn on_the_web_a_server_without_a_config_entry_uses_default_storage() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    assert!(w.drain_commands().contains(&Cmd::AdminRequest {
        server: SRV.into(),
        storage: TokenStorage::Keychain,
        pin: None,
        action: AdminAction::ListUsers,
    }));
}
