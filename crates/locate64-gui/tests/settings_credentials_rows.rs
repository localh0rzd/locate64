//! The Admin → tokens, sessions and sign-in links part of the Settings window
//! as flat lines, and the model events their controls stand for.

use locate64_core::settings_window::{
    AdminAction, AdminFailure, AdminOutcome, CredentialAction, ListedSession, ListedToken,
    ListedUser, Platform, SettingsWindow, SettingsWindowEvent as Ev,
};
use locate64_gui::settings_credentials_rows::{
    CredAct, CredKind, CredLine, CredRef, CredRow, CredentialsUi,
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

/// admin and ann listed.
fn window() -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    respond(
        &mut w,
        AdminAction::ListUsers,
        Ok(AdminOutcome::Users(vec![
            user("admin", true),
            user("ann", false),
        ])),
    );
    w.drain_commands();
    w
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

fn creds(w: &mut SettingsWindow, action: CredentialAction, r: Result<AdminOutcome, AdminFailure>) {
    respond(w, AdminAction::Credentials(action), r);
}

/// ann chosen, with two tokens and one session listed.
fn listed() -> SettingsWindow {
    let mut w = window();
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "ann".into(),
    });
    creds(
        &mut w,
        CredentialAction::ListTokens { user: "ann".into() },
        Ok(AdminOutcome::Tokens(vec![
            ListedToken {
                id: 7,
                name: "phone".into(),
                created: 1_800_000_000,
            },
            ListedToken {
                id: 9,
                name: "laptop".into(),
                created: 1_800_086_400,
            },
        ])),
    );
    creds(
        &mut w,
        CredentialAction::ListSessions { user: "ann".into() },
        Ok(AdminOutcome::Sessions(vec![ListedSession {
            id: 3,
            expires: 1_800_001_000,
        }])),
    );
    w.drain_commands();
    w
}

fn target(row: CredRow) -> CredRef {
    CredRef {
        server: SRV.into(),
        row,
    }
}

fn line(lines: &[(CredRef, CredLine)], row: CredRow) -> &CredLine {
    &lines
        .iter()
        .find(|(r, _)| r.row == row)
        .unwrap_or_else(|| panic!("no line for {row:?}"))
        .1
}

fn kinds(lines: &[(CredRef, CredLine)]) -> Vec<CredKind> {
    lines.iter().map(|(_, l)| l.kind).collect()
}

fn act(ui: &mut CredentialsUi, w: &SettingsWindow, row: CredRow, act: CredAct) -> Option<Ev> {
    ui.act(&target(row), act, &w.view())
}

#[test]
fn there_are_no_lines_without_an_administered_server() {
    let w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    assert!(CredentialsUi::default().lines(&w.view()).is_empty());
}

#[test]
fn each_user_has_a_tokens_and_sessions_control_and_a_sign_in_link_button() {
    let w = window();
    let lines = CredentialsUi::default().lines(&w.view());
    assert_eq!(
        kinds(&lines),
        [CredKind::Server, CredKind::User, CredKind::User]
    );
    let ann = line(&lines, CredRow::User("ann".into()));
    assert_eq!(ann.text, "ann");
    assert!(!ann.selected);
    assert!(ann.can_link);
    // the Admin gets no link: the model refuses it
    assert!(!line(&lines, CredRow::User("admin".into())).can_link);
}

#[test]
fn the_tokens_and_sessions_control_asks_the_model_and_is_the_refresh() {
    let w = window();
    let mut ui = CredentialsUi::default();
    assert_eq!(
        act(&mut ui, &w, CredRow::User("ann".into()), CredAct::Open),
        Some(Ev::AdminCredentialsRequested {
            server: SRV.into(),
            user: "ann".into()
        })
    );
    let w = listed();
    let lines = ui.lines(&w.view());
    assert!(line(&lines, CredRow::User("ann".into())).selected);
    assert_eq!(
        act(&mut ui, &w, CredRow::User("ann".into()), CredAct::Open),
        Some(Ev::AdminCredentialsRequested {
            server: SRV.into(),
            user: "ann".into()
        })
    );
}

#[test]
fn the_chosen_users_tokens_and_sessions_are_listed_with_dates() {
    let w = listed();
    let lines = CredentialsUi::default().lines(&w.view());
    assert_eq!(
        kinds(&lines),
        [
            CredKind::Server,
            CredKind::User,
            CredKind::User,
            CredKind::Heading,
            CredKind::Token,
            CredKind::Token,
            CredKind::Heading,
            CredKind::Session
        ]
    );
    // the chosen User's lists sit under that User's row
    assert_eq!(lines[2].0.row, CredRow::User("ann".into()));
    let phone = line(&lines, CredRow::Token(7));
    assert_eq!(phone.text, "phone");
    assert_eq!(phone.note, "created 2027-01-15 08:00");
    assert_eq!(
        line(&lines, CredRow::Token(9)).note,
        "created 2027-01-16 08:00"
    );
    let session = line(&lines, CredRow::Session(3));
    assert_eq!(session.text, "Session 3");
    assert_eq!(session.note, "expires 2027-01-15 08:16");
}

#[test]
fn an_empty_list_says_so_and_loading_and_errors_are_shown() {
    let mut w = window();
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "ann".into(),
    });
    let mut ui = CredentialsUi::default();
    let lines = ui.lines(&w.view());
    assert!(line(&lines, CredRow::User("ann".into())).busy);
    // nothing to say about the lists before they arrive
    assert!(!kinds(&lines).contains(&CredKind::Note));
    creds(
        &mut w,
        CredentialAction::ListTokens { user: "ann".into() },
        Ok(AdminOutcome::Tokens(vec![])),
    );
    creds(
        &mut w,
        CredentialAction::ListSessions { user: "ann".into() },
        Ok(AdminOutcome::Sessions(vec![])),
    );
    let lines = ui.lines(&w.view());
    assert!(!line(&lines, CredRow::User("ann".into())).busy);
    let notes: Vec<&str> = lines
        .iter()
        .filter(|(_, l)| l.kind == CredKind::Note)
        .map(|(_, l)| l.text.as_str())
        .collect();
    assert_eq!(notes, ["No API tokens.", "No sessions."]);

    creds(
        &mut w,
        CredentialAction::ListTokens { user: "ann".into() },
        Err(AdminFailure::Unreachable),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(
        line(&lines, CredRow::Error).error,
        "The Server could not be reached."
    );
    // an error shows no "none" lines
    assert!(!kinds(&lines).contains(&CredKind::Note));
}

#[test]
fn revoke_and_end_name_the_user_and_the_id() {
    let w = listed();
    let mut ui = CredentialsUi::default();
    ui.lines(&w.view());
    assert_eq!(
        act(&mut ui, &w, CredRow::Token(9), CredAct::Remove),
        Some(Ev::AdminTokenRevoked {
            server: SRV.into(),
            user: "ann".into(),
            id: 9
        })
    );
    assert_eq!(
        act(&mut ui, &w, CredRow::Session(3), CredAct::Remove),
        Some(Ev::AdminSessionEnded {
            server: SRV.into(),
            user: "ann".into(),
            id: 3
        })
    );
}

#[test]
fn the_sign_in_link_button_asks_for_a_link() {
    let w = window();
    let mut ui = CredentialsUi::default();
    assert_eq!(
        act(
            &mut ui,
            &w,
            CredRow::User("ann".into()),
            CredAct::SignInLink
        ),
        Some(Ev::AdminSignInLinkRequested {
            server: SRV.into(),
            user: "ann".into()
        })
    );
}

fn with_link() -> SettingsWindow {
    let mut w = window();
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: "ann".into(),
    });
    creds(
        &mut w,
        CredentialAction::CreateSignInLink { user: "ann".into() },
        Ok(AdminOutcome::SignInLink {
            path: "/sign-in?t=abc".into(),
            expires: 1_800_000_600,
        }),
    );
    w
}

#[test]
fn a_sign_in_link_is_shown_with_its_url_and_expiry_until_dismissed() {
    let mut w = with_link();
    let mut ui = CredentialsUi::default();
    let lines = ui.lines(&w.view());
    // the dialog comes right after the Server's title
    assert_eq!(lines[1].0.row, CredRow::Link);
    let link = line(&lines, CredRow::Link);
    assert_eq!(link.kind, CredKind::Link);
    assert_eq!(link.text, "http://srv.test/sign-in?t=abc");
    assert_eq!(link.prompt, "Sign-in link for ann");
    assert_eq!(
        link.note,
        "Works once, until 2027-01-15 08:10. It is not shown again."
    );
    assert_eq!(
        act(&mut ui, &w, CredRow::Link, CredAct::Dismiss),
        Some(Ev::AdminSignInLinkDismissed { server: SRV.into() })
    );
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    assert!(!kinds(&ui.lines(&w.view())).contains(&CredKind::Link));
}

#[test]
fn copying_the_link_puts_its_url_on_the_clipboard_and_says_how_it_went() {
    let mut w = with_link();
    let mut ui = CredentialsUi::default();
    ui.lines(&w.view());
    let mut put = Vec::new();
    ui.copy(&target(CredRow::Link), &w.view(), |t| {
        put.push(t.to_string());
        true
    });
    assert_eq!(put, ["http://srv.test/sign-in?t=abc"]);
    assert_eq!(
        line(&ui.lines(&w.view()), CredRow::Link).copy_note,
        "Copied."
    );
    ui.copy(&target(CredRow::Link), &w.view(), |_| false);
    assert_eq!(
        line(&ui.lines(&w.view()), CredRow::Link).copy_note,
        "The clipboard is not available."
    );
    // the note goes with the link
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    ui.lines(&w.view());
    w = with_link();
    assert_eq!(line(&ui.lines(&w.view()), CredRow::Link).copy_note, "");
}

fn headings(lines: &[(CredRef, CredLine)]) -> Vec<&str> {
    lines
        .iter()
        .filter(|(_, l)| l.kind == CredKind::Heading)
        .map(|(_, l)| l.text.as_str())
        .collect()
}

#[test]
fn both_headings_stay_while_refreshing_and_after_a_failed_refresh() {
    let mut w = listed();
    let mut ui = CredentialsUi::default();
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "ann".into(),
    });
    assert_eq!(headings(&ui.lines(&w.view())), ["API tokens", "Sessions"]);
    creds(
        &mut w,
        CredentialAction::ListSessions { user: "ann".into() },
        Err(AdminFailure::Unreachable),
    );
    let lines = ui.lines(&w.view());
    assert_eq!(headings(&lines), ["API tokens", "Sessions"]);
    assert!(!kinds(&lines).contains(&CredKind::Note));
}

#[test]
fn an_error_with_no_user_chosen_is_shown_after_the_server_line() {
    let mut w = window();
    w.send(Ev::AdminSignInLinkRequested {
        server: SRV.into(),
        user: "ann".into(),
    });
    creds(
        &mut w,
        CredentialAction::CreateSignInLink { user: "ann".into() },
        Err(AdminFailure::Unreachable),
    );
    let lines = CredentialsUi::default().lines(&w.view());
    assert_eq!(lines[1].0.row, CredRow::Error);
    assert_eq!(lines[1].1.error, "The Server could not be reached.");
}
