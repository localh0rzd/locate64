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
    let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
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
    assert_eq!(phone.note, "created 01/15/2027 08:00 AM");
    assert_eq!(
        line(&lines, CredRow::Token(9)).note,
        "created 01/16/2027 08:00 AM"
    );
    let session = line(&lines, CredRow::Session(3));
    assert_eq!(session.text, "Session 3");
    assert_eq!(session.note, "expires 01/15/2027 08:16 AM");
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
fn revoke_and_end_ask_first_then_name_the_user_and_the_id() {
    let w = listed();
    let mut ui = CredentialsUi::default();
    ui.lines(&w.view());
    // pressing Revoke only asks
    assert_eq!(act(&mut ui, &w, CredRow::Token(9), CredAct::Remove), None);
    let lines = ui.lines(&w.view());
    assert!(line(&lines, CredRow::Token(9)).asking);
    assert!(!line(&lines, CredRow::Token(7)).asking);
    assert_eq!(
        act(&mut ui, &w, CredRow::Token(9), CredAct::Confirm),
        Some(Ev::AdminTokenRevoked {
            server: SRV.into(),
            user: "ann".into(),
            id: 9
        })
    );
    assert!(!line(&ui.lines(&w.view()), CredRow::Token(9)).asking);
    assert_eq!(act(&mut ui, &w, CredRow::Session(3), CredAct::Remove), None);
    assert!(line(&ui.lines(&w.view()), CredRow::Session(3)).asking);
    assert_eq!(
        act(&mut ui, &w, CredRow::Session(3), CredAct::Confirm),
        Some(Ev::AdminSessionEnded {
            server: SRV.into(),
            user: "ann".into(),
            id: 3
        })
    );
}

#[test]
fn keeping_a_token_ends_the_question_and_sends_nothing() {
    let w = listed();
    let mut ui = CredentialsUi::default();
    ui.lines(&w.view());
    act(&mut ui, &w, CredRow::Token(7), CredAct::Remove);
    assert_eq!(act(&mut ui, &w, CredRow::Token(7), CredAct::Keep), None);
    assert!(!line(&ui.lines(&w.view()), CredRow::Token(7)).asking);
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
            url: None,
            path: "/sign-in?t=abc".into(),
            expires: 1_800_000_600,
        }),
    );
    w
}

#[test]
fn a_sign_in_link_opens_a_dialog_with_its_url_and_expiry_until_dismissed() {
    let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
    let mut w = with_link();
    let mut ui = CredentialsUi::default();
    // the link is no row of the Settings page: only the dialog shows it
    let lines = ui.lines(&w.view());
    assert_eq!(lines.len(), 3); // the Server and its two Users, nothing else
    assert_eq!(lines[1].0.row, CredRow::User("admin".into()));
    let (at, link) = ui.link_dialog(&w.view()).expect("a dialog");
    assert_eq!(at.server, SRV);
    assert_eq!(link.url, "http://srv.test/sign-in?t=abc");
    assert_eq!(link.prompt, "Sign-in link for ann");
    assert_eq!(
        link.note,
        "Works once, until 01/15/2027 08:10 AM. It is not shown again."
    );
    assert_eq!(
        ui.act(&at, CredAct::Dismiss, &w.view()),
        Some(Ev::AdminSignInLinkDismissed { server: SRV.into() })
    );
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    assert!(ui.link_dialog(&w.view()).is_none());
}

#[test]
fn no_dialog_while_no_link_was_made() {
    let w = listed();
    assert!(CredentialsUi::default().link_dialog(&w.view()).is_none());
}

#[test]
fn copying_the_link_puts_its_url_on_the_clipboard_and_says_how_it_went() {
    let mut w = with_link();
    let mut ui = CredentialsUi::default();
    let mut put = Vec::new();
    ui.copy(&target(CredRow::Link), &w.view(), |t| {
        put.push(t.to_string());
        true
    });
    assert_eq!(put, ["http://srv.test/sign-in?t=abc"]);
    assert_eq!(ui.link_dialog(&w.view()).unwrap().1.copy_note, "Copied.");
    ui.copy(&target(CredRow::Link), &w.view(), |_| false);
    assert_eq!(
        ui.link_dialog(&w.view()).unwrap().1.copy_note,
        "The clipboard is not available."
    );
    // the note goes with the link
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    assert!(ui.link_dialog(&w.view()).is_none());
    make_link(&mut w, SRV, "ann", "another", 1_800_000_600);
    assert_eq!(ui.link_dialog(&w.view()).unwrap().1.copy_note, "");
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

const SRV2: &str = "http://two.test";

/// Two administered Servers, each listing admin, ann and bob.
fn two_servers() -> SettingsWindow {
    let doc =
        format!("{DOC}[servers.\"{SRV2}\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n");
    let mut w = SettingsWindow::new(
        &doc,
        Platform {
            admin_servers: vec![SRV.into(), SRV2.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    for server in [SRV, SRV2] {
        w.send(Ev::AdminResponded {
            server: server.into(),
            call: AdminAction::ListUsers.call(),
            result: Ok(AdminOutcome::Users(vec![
                user("admin", true),
                user("ann", false),
                user("bob", false),
            ])),
        });
    }
    w.drain_commands();
    w
}

/// A link for `who` on `server`, as the Server answers it.
fn make_link(w: &mut SettingsWindow, server: &str, who: &str, token: &str, expires: u64) {
    w.send(Ev::AdminSignInLinkRequested {
        server: server.into(),
        user: who.into(),
    });
    let action = AdminAction::Credentials(CredentialAction::CreateSignInLink { user: who.into() });
    w.send(Ev::AdminResponded {
        server: server.into(),
        call: action.call(),
        result: Ok(AdminOutcome::SignInLink {
            url: None,
            path: format!("/sign-in?t={token}"),
            expires,
        }),
    });
}

#[test]
fn with_two_servers_the_first_links_dialog_shows_and_then_the_second() {
    let mut w = two_servers();
    make_link(&mut w, SRV2, "bob", "two", 1_800_000_900);
    make_link(&mut w, SRV, "ann", "one", 1_800_000_600);
    let ui = CredentialsUi::default();
    let (at, d) = ui.link_dialog(&w.view()).unwrap();
    assert_eq!(at.server, SRV);
    assert_eq!(d.url, "http://srv.test/sign-in?t=one");
    // Close on the dialog's own ref ends that Server's link, not the other
    let mut ui = ui;
    assert_eq!(
        ui.act(&at, CredAct::Dismiss, &w.view()),
        Some(Ev::AdminSignInLinkDismissed { server: SRV.into() })
    );
    w.send(Ev::AdminSignInLinkDismissed { server: SRV.into() });
    let (at, d) = ui.link_dialog(&w.view()).unwrap();
    assert_eq!(at.server, SRV2);
    assert_eq!(d.url, "http://two.test/sign-in?t=two");
    assert_eq!(d.prompt, "Sign-in link for bob");
    assert_eq!(
        ui.act(&at, CredAct::Dismiss, &w.view()),
        Some(Ev::AdminSignInLinkDismissed {
            server: SRV2.into()
        })
    );
    w.send(Ev::AdminSignInLinkDismissed {
        server: SRV2.into(),
    });
    assert!(ui.link_dialog(&w.view()).is_none());
}

#[test]
fn a_replaced_link_shows_with_no_copy_note_of_the_old_one() {
    let mut w = two_servers();
    let mut ui = CredentialsUi::default();
    make_link(&mut w, SRV, "ann", "old", 1_800_000_600);
    ui.copy(&target(CredRow::Link), &w.view(), |_| true);
    assert_eq!(ui.link_dialog(&w.view()).unwrap().1.copy_note, "Copied.");
    make_link(&mut w, SRV, "bob", "new", 1_800_000_700);
    let (_, d) = ui.link_dialog(&w.view()).unwrap();
    assert_eq!(d.url, "http://srv.test/sign-in?t=new");
    assert_eq!(d.prompt, "Sign-in link for bob");
    assert_eq!(d.copy_note, "");
}

#[test]
fn choosing_another_user_closes_the_dialog() {
    let mut w = two_servers();
    make_link(&mut w, SRV, "ann", "one", 1_800_000_600);
    let ui = CredentialsUi::default();
    assert!(ui.link_dialog(&w.view()).is_some());
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "bob".into(),
    });
    assert!(ui.link_dialog(&w.view()).is_none());
}
