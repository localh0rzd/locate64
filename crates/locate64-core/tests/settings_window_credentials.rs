//! Server administration of the settings model, credentials part: an
//! Admin lists and revokes a User's API tokens and sessions and makes
//! one-time sign-in links, driven by scripted Server responses.

use locate64_core::settings_window::{
    AdminAction, AdminCall, AdminFailure, AdminOutcome, CredentialAction, CredentialsView,
    ListedSession, ListedToken, ListedUser, Platform, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, SignInLinkView,
};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn user(name: &str, is_admin: bool) -> ListedUser {
    ListedUser {
        name: name.into(),
        is_admin,
        disabled: false,
        managed: Default::default(),
    }
}

/// An Admin window whose Users are loaded, with the commands drained.
fn loaded() -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::ListUsers.call(),
        result: Ok(AdminOutcome::Users(vec![
            user("admin", true),
            user("ann", false),
        ])),
    });
    w.drain_commands();
    w
}

fn creds(w: &SettingsWindow) -> CredentialsView {
    w.view().admin.unwrap().servers[0].credentials.clone()
}

fn respond(
    w: &mut SettingsWindow,
    action: CredentialAction,
    result: Result<AdminOutcome, AdminFailure>,
) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::Credentials(action).call(),
        result,
    });
}

fn calls(w: &mut SettingsWindow) -> Vec<CredentialAction> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest {
                action: AdminAction::Credentials(a),
                ..
            } => Some(a),
            _ => None,
        })
        .collect()
}

fn ann() -> String {
    "ann".to_string()
}

fn token(id: i64) -> ListedToken {
    ListedToken {
        id,
        name: format!("phone{id}"),
        created: 1_800_000_000,
    }
}

fn session(id: i64) -> ListedSession {
    ListedSession {
        id,
        expires: 1_800_001_000,
    }
}

fn choose_ann(w: &mut SettingsWindow) {
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: ann(),
    });
}

#[test]
fn choosing_a_user_lists_their_tokens_and_sessions() {
    let mut w = loaded();
    choose_ann(&mut w);
    assert_eq!(
        calls(&mut w),
        vec![
            CredentialAction::ListTokens { user: ann() },
            CredentialAction::ListSessions { user: ann() },
        ]
    );
    assert!(creds(&w).loading);
    respond(
        &mut w,
        CredentialAction::ListTokens { user: ann() },
        Ok(AdminOutcome::Tokens(vec![token(1), token(2)])),
    );
    assert!(creds(&w).loading);
    respond(
        &mut w,
        CredentialAction::ListSessions { user: ann() },
        Ok(AdminOutcome::Sessions(vec![session(7)])),
    );
    let v = creds(&w);
    assert!(!v.loading);
    assert_eq!(v.user, Some(ann()));
    assert_eq!(v.tokens, vec![token(1), token(2)]);
    assert_eq!(v.sessions, vec![session(7)]);
    assert_eq!(v.error, None);
}

#[test]
fn a_non_admin_never_sees_or_emits_credentials() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    assert!(w.view().admin.is_none());
    w.drain_commands();
    choose_ann(&mut w);
    w.send(Ev::AdminTokenRevoked {
        server: SRV.into(),
        user: ann(),
        id: 1,
    });
    w.send(Ev::AdminSessionEnded {
        server: SRV.into(),
        user: ann(),
        id: 1,
    });
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: ann(),
    });
    assert!(calls(&mut w).is_empty());
    assert!(w.view().admin.is_none());
}

#[test]
fn revoking_a_token_calls_and_lists_the_tokens_again() {
    let mut w = loaded();
    choose_ann(&mut w);
    w.drain_commands();
    w.send(Ev::AdminTokenRevoked {
        server: SRV.into(),
        user: ann(),
        id: 2,
    });
    let revoke = CredentialAction::RevokeToken { user: ann(), id: 2 };
    assert_eq!(calls(&mut w), vec![revoke.clone()]);
    respond(&mut w, revoke, Ok(AdminOutcome::Done));
    assert_eq!(
        calls(&mut w),
        vec![CredentialAction::ListTokens { user: ann() }]
    );
}

#[test]
fn ending_a_session_calls_and_lists_the_sessions_again() {
    let mut w = loaded();
    choose_ann(&mut w);
    w.drain_commands();
    w.send(Ev::AdminSessionEnded {
        server: SRV.into(),
        user: ann(),
        id: 7,
    });
    let end = CredentialAction::EndSession { user: ann(), id: 7 };
    assert_eq!(calls(&mut w), vec![end.clone()]);
    respond(&mut w, end, Ok(AdminOutcome::Done));
    assert_eq!(
        calls(&mut w),
        vec![CredentialAction::ListSessions { user: ann() }]
    );
}

#[test]
fn failures_are_rendered_and_nothing_is_listed_again() {
    let cases = [
        (AdminFailure::NotFound, "settings-admin-error-not-found"),
        (AdminFailure::NotAllowed, "settings-admin-error-not-allowed"),
        (
            AdminFailure::Unreachable,
            "settings-admin-error-unreachable",
        ),
        (AdminFailure::ServerError, "settings-admin-error-server"),
    ];
    for (failure, id) in cases {
        let mut w = loaded();
        choose_ann(&mut w);
        w.drain_commands();
        respond(
            &mut w,
            CredentialAction::RevokeToken { user: ann(), id: 2 },
            Err(failure),
        );
        assert_eq!(creds(&w).error.unwrap().id, id);
        respond(
            &mut w,
            CredentialAction::EndSession { user: ann(), id: 2 },
            Err(failure),
        );
        assert_eq!(creds(&w).error.unwrap().id, id);
        respond(
            &mut w,
            CredentialAction::ListTokens { user: ann() },
            Err(failure),
        );
        assert_eq!(creds(&w).error.unwrap().id, id);
        assert!(calls(&mut w).is_empty());
    }
}

#[test]
fn a_failed_list_stops_the_progress_and_keeps_the_old_lists() {
    let mut w = loaded();
    choose_ann(&mut w);
    respond(
        &mut w,
        CredentialAction::ListTokens { user: ann() },
        Ok(AdminOutcome::Tokens(vec![token(1)])),
    );
    respond(
        &mut w,
        CredentialAction::ListSessions { user: ann() },
        Err(AdminFailure::Unreachable),
    );
    let v = creds(&w);
    assert!(!v.loading);
    assert_eq!(v.tokens, vec![token(1)]);
}

#[test]
fn an_answer_for_a_user_no_longer_chosen_is_ignored() {
    let mut w = loaded();
    choose_ann(&mut w);
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "bob".into(),
    });
    respond(
        &mut w,
        CredentialAction::ListTokens { user: ann() },
        Ok(AdminOutcome::Tokens(vec![token(1)])),
    );
    assert_eq!(creds(&w).tokens, vec![]);
    assert_eq!(creds(&w).user, Some("bob".to_string()));
}

#[test]
fn a_sign_in_link_is_shown_after_the_server_returned_it_joined_with_the_server_url() {
    let mut w = loaded();
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: ann(),
    });
    let make = CredentialAction::CreateSignInLink { user: ann() };
    assert_eq!(calls(&mut w), vec![make.clone()]);
    // not before the Server answered
    assert_eq!(creds(&w).sign_in_link, None);
    respond(
        &mut w,
        make,
        Ok(AdminOutcome::SignInLink {
            url: None,
            path: "/api/v1/sign-in/abc".into(),
            expires: 1_800_000_900,
        }),
    );
    assert_eq!(
        creds(&w).sign_in_link,
        Some(SignInLinkView {
            user: ann(),
            url: "http://srv.test/api/v1/sign-in/abc".into(),
            expires: 1_800_000_900,
        })
    );
    // shown once: dismissing forgets it, and nothing fetches it again
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    assert_eq!(creds(&w).sign_in_link, None);
    assert!(calls(&mut w).is_empty());
}

#[test]
fn the_link_path_joins_the_servers_origin_so_a_base_path_is_not_doubled() {
    let doc = "[servers.\"https://h.test:8443/locate\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";
    let server = "https://h.test:8443/locate";
    let mut w = SettingsWindow::new(
        doc,
        Platform {
            admin_servers: vec![server.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::AdminSignInLinkRequested {
        server: server.into(),
        user: ann(),
    });
    w.send(Ev::AdminResponded {
        server: server.into(),
        call: create_link_call(),
        result: Ok(AdminOutcome::SignInLink {
            url: None,
            path: "/locate/api/v1/sign-in/abc".into(),
            expires: 1,
        }),
    });
    let url = w.view().admin.unwrap().servers[0]
        .credentials
        .sign_in_link
        .clone()
        .unwrap()
        .url;
    assert_eq!(url, "https://h.test:8443/locate/api/v1/sign-in/abc");
}

#[test]
fn a_complete_link_on_the_public_url_is_shown_as_it_is() {
    let mut w = loaded();
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: ann(),
    });
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: create_link_call(),
        result: Ok(AdminOutcome::SignInLink {
            path: "/files/api/v1/sign-in/abc".into(),
            url: Some("https://example.com/files/api/v1/sign-in/abc".into()),
            expires: 1,
        }),
    });
    let url = creds(&w).sign_in_link.unwrap().url;
    assert_eq!(url, "https://example.com/files/api/v1/sign-in/abc");
}

fn create_link_call() -> AdminCall {
    AdminAction::Credentials(CredentialAction::CreateSignInLink { user: ann() }).call()
}

#[test]
fn a_failed_link_request_shows_no_link_and_the_error() {
    let mut w = loaded();
    respond(
        &mut w,
        CredentialAction::CreateSignInLink { user: ann() },
        Err(AdminFailure::Unreachable),
    );
    assert_eq!(creds(&w).sign_in_link, None);
    assert_eq!(
        creds(&w).error.unwrap().id,
        "settings-admin-error-unreachable"
    );
}

#[test]
fn the_admin_gets_no_link_and_no_call() {
    let mut w = loaded();
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: "admin".into(),
    });
    assert!(calls(&mut w).is_empty());
    assert_eq!(
        creds(&w).error.unwrap().id,
        "settings-admin-error-admin-protected"
    );
}

#[test]
fn a_server_that_protects_the_admin_is_reported() {
    let mut w = loaded();
    respond(
        &mut w,
        CredentialAction::CreateSignInLink {
            user: "admin".into(),
        },
        Err(AdminFailure::AdminProtected),
    );
    assert_eq!(
        creds(&w).error.unwrap().id,
        "settings-admin-error-admin-protected"
    );
}

#[test]
fn choosing_another_user_forgets_the_link_and_a_new_request_replaces_it() {
    let mut w = loaded();
    let make = CredentialAction::CreateSignInLink { user: ann() };
    let link = |path: &str| {
        Ok(AdminOutcome::SignInLink {
            url: None,
            path: path.into(),
            expires: 1,
        })
    };
    respond(&mut w, make.clone(), link("/a"));
    assert!(creds(&w).sign_in_link.is_some());
    // a new request drops the old link until the Server answers
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: ann(),
    });
    assert_eq!(creds(&w).sign_in_link, None);
    respond(&mut w, make.clone(), link("/b"));
    assert!(creds(&w).sign_in_link.unwrap().url.ends_with("/b"));
    choose_ann(&mut w);
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "bob".into(),
    });
    assert_eq!(creds(&w).sign_in_link, None);
}

#[test]
fn a_rejected_token_drops_the_section() {
    let mut w = loaded();
    respond(
        &mut w,
        CredentialAction::ListTokens { user: ann() },
        Err(AdminFailure::NotSignedIn),
    );
    assert!(w.view().admin.is_none());
}

#[test]
fn a_successful_list_keeps_the_error_of_the_other_list() {
    let mut w = loaded();
    choose_ann(&mut w);
    respond(
        &mut w,
        CredentialAction::ListSessions { user: ann() },
        Err(AdminFailure::Unreachable),
    );
    respond(
        &mut w,
        CredentialAction::ListTokens { user: ann() },
        Ok(AdminOutcome::Tokens(vec![token(1)])),
    );
    let v = creds(&w);
    assert_eq!(v.tokens, vec![token(1)]);
    assert_eq!(v.error.unwrap().id, "settings-admin-error-unreachable");
}

#[test]
fn a_late_link_answer_is_still_shown() {
    let mut w = loaded();
    let make = CredentialAction::CreateSignInLink { user: ann() };
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: ann(),
    });
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    choose_ann(&mut w);
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "bob".into(),
    });
    respond(
        &mut w,
        make,
        Ok(AdminOutcome::SignInLink {
            url: None,
            path: "/late".into(),
            expires: 5,
        }),
    );
    let link = creds(&w).sign_in_link.unwrap();
    assert_eq!(link.user, ann());
    assert_eq!(link.url, "http://srv.test/late");
}

#[test]
fn closing_the_credentials_forgets_the_user_and_their_lists_but_not_a_link() {
    let mut w = loaded();
    choose_ann(&mut w);
    respond(
        &mut w,
        CredentialAction::ListTokens { user: ann() },
        Ok(AdminOutcome::Tokens(vec![token(1)])),
    );
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: ann(),
    });
    respond(
        &mut w,
        CredentialAction::CreateSignInLink { user: ann() },
        Ok(AdminOutcome::SignInLink {
            url: None,
            path: "/sign-in?t=abc".into(),
            expires: 1_800_000_600,
        }),
    );
    w.drain_commands();
    w.send(Ev::AdminCredentialsClosed { server: SRV.into() });
    let v = creds(&w);
    assert_eq!(v.user, None);
    assert!(v.tokens.is_empty() && v.sessions.is_empty());
    assert!(!v.loading);
    assert_eq!(v.error, None);
    // an answer that comes late is for nobody
    respond(
        &mut w,
        CredentialAction::ListSessions { user: ann() },
        Ok(AdminOutcome::Sessions(vec![session(7)])),
    );
    assert!(creds(&w).sessions.is_empty());
    // the link was made for a window of its own: it stays until dismissed
    assert!(v.sign_in_link.is_some());
    assert!(calls(&mut w).is_empty());
}

#[test]
fn a_failure_for_another_user_than_the_chosen_one_is_not_shown() {
    let mut w = loaded();
    choose_ann(&mut w);
    let bob = || "bob".to_string();
    respond(
        &mut w,
        CredentialAction::RevokeToken { user: bob(), id: 1 },
        Err(AdminFailure::Unreachable),
    );
    respond(
        &mut w,
        CredentialAction::EndSession { user: bob(), id: 1 },
        Err(AdminFailure::Unreachable),
    );
    respond(
        &mut w,
        CredentialAction::CreateSignInLink { user: bob() },
        Err(AdminFailure::Unreachable),
    );
    assert_eq!(creds(&w).error, None);
}

#[test]
fn a_failure_after_the_dialog_was_closed_is_kept_for_the_server_line() {
    let mut w = loaded();
    choose_ann(&mut w);
    w.send(Ev::AdminCredentialsClosed { server: SRV.into() });
    respond(
        &mut w,
        CredentialAction::RevokeToken { user: ann(), id: 1 },
        Err(AdminFailure::Unreachable),
    );
    assert!(creds(&w).error.is_some());
}

#[test]
fn a_chosen_user_who_is_no_longer_listed_closes_the_credentials() {
    let mut w = loaded();
    choose_ann(&mut w);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::ListUsers.call(),
        result: Ok(AdminOutcome::Users(vec![user("admin", true)])),
    });
    assert_eq!(creds(&w).user, None);
    // still listed: stays chosen
    let mut w = loaded();
    choose_ann(&mut w);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::ListUsers.call(),
        result: Ok(AdminOutcome::Users(vec![
            user("admin", true),
            user("ann", false),
        ])),
    });
    assert_eq!(creds(&w).user, Some(ann()));
}
