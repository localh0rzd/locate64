//! The Admin → tokens, sessions and sign-in links part of the Settings window
//! as flat lines, and the model events their controls stand for.

use locate64_core::settings_window::{
    AdminAction, AdminFailure, AdminOutcome, CredentialAction, ListedSession, ListedToken,
    ListedUser, Platform, SettingsWindow, SettingsWindowEvent as Ev,
};
use locate64_gui::settings_credentials_rows::{
    CredAct, CredKind, CredLine, CredRef, CredRow, CredentialsUi, nearest_action,
};
use locate64_gui::settings_users_rows::{UserAct, UserRef, UserRow, UsersUi};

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

/// admin and ann listed, the Server's page open.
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
    w.send(Ev::ServerCategoryChosen { server: SRV.into() });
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
fn no_dialog_and_no_lines_until_a_user_is_chosen() {
    let w = window();
    let mut ui = CredentialsUi::default();
    assert!(ui.lines(&w.view()).is_empty());
    assert!(ui.dialog(&w.view()).is_none());
}

#[test]
fn the_users_menu_item_asks_the_model_and_the_dialog_is_about_that_user() {
    let w = window();
    let mut users = UsersUi::default();
    let ann = UserRef {
        server: SRV.into(),
        row: UserRow::User("ann".into()),
    };
    assert_eq!(
        users.act(&ann, UserAct::OpenCredentials, &w.view()),
        Some(Ev::AdminCredentialsRequested {
            server: SRV.into(),
            user: "ann".into()
        })
    );
    let w = listed();
    let mut ui = CredentialsUi::default();
    let (at, d) = ui.dialog(&w.view()).expect("a dialog");
    assert_eq!(at.server, SRV);
    assert_eq!(d.title, "Sessions and tokens: ann");
    assert_eq!(d.server, SRV);
    assert!(!d.busy);
    assert!(d.can_link);
    assert_eq!(d.error, "");
    // the dialog's Refresh asks again
    assert_eq!(
        ui.act(&at, CredAct::Open, &w.view()),
        Some(Ev::AdminCredentialsRequested {
            server: SRV.into(),
            user: "ann".into()
        })
    );
}

#[test]
fn the_admins_dialog_offers_no_sign_in_link() {
    let mut w = window();
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "admin".into(),
    });
    let (_, d) = CredentialsUi::default().dialog(&w.view()).unwrap();
    assert_eq!(d.title, "Sessions and tokens: admin");
    assert!(!d.can_link);
}

#[test]
fn closing_the_dialog_tells_the_model_and_the_dialog_is_gone() {
    let mut w = listed();
    let mut ui = CredentialsUi::default();
    let (at, _) = ui.dialog(&w.view()).unwrap();
    assert_eq!(
        ui.act(&at, CredAct::Close, &w.view()),
        Some(Ev::AdminCredentialsClosed { server: SRV.into() })
    );
    w.send(Ev::AdminCredentialsClosed { server: SRV.into() });
    assert!(ui.dialog(&w.view()).is_none());
    assert!(ui.lines(&w.view()).is_empty());
}

#[test]
fn the_chosen_users_tokens_and_sessions_are_listed_with_dates() {
    let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
    let w = listed();
    let lines = CredentialsUi::default().lines(&w.view());
    assert_eq!(
        kinds(&lines),
        [
            CredKind::Heading,
            CredKind::Token,
            CredKind::Token,
            CredKind::Heading,
            CredKind::Session
        ]
    );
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
    assert!(ui.dialog(&w.view()).unwrap().1.busy);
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
    assert!(!ui.dialog(&w.view()).unwrap().1.busy);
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
        ui.dialog(&w.view()).unwrap().1.error,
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
fn the_sign_in_link_button_asks_for_a_link_for_the_dialogs_user() {
    let w = listed();
    let mut ui = CredentialsUi::default();
    assert_eq!(
        act(&mut ui, &w, CredRow::Dialog, CredAct::SignInLink),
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
    // the link is no row of the dialog of tokens and sessions: only its own dialog shows it
    assert!(ui.lines(&w.view()).is_empty());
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

fn choose(w: &mut SettingsWindow, server: &str, user: &str) {
    w.send(Ev::AdminCredentialsRequested {
        server: server.into(),
        user: user.into(),
    });
}

#[test]
fn a_user_chosen_on_a_server_whose_page_is_not_open_has_no_dialog_and_is_to_be_closed() {
    let mut w = two_servers();
    choose(&mut w, SRV, "ann");
    choose(&mut w, SRV2, "bob");
    w.send(Ev::ServerCategoryChosen {
        server: SRV2.into(),
    });
    let mut ui = CredentialsUi::default();
    let (at, d) = ui.dialog(&w.view()).unwrap();
    assert_eq!(at.server, SRV2);
    assert_eq!(d.title, "Sessions and tokens: bob");
    assert!(ui.lines(&w.view()).iter().all(|(r, _)| r.server == SRV2));
    assert_eq!(ui.unseen(&w.view()), vec![SRV.to_string()]);
    // another page: neither is in view
    w.send(Ev::CategoryChosen(
        locate64_core::settings_window::SettingsCategory::Account,
    ));
    assert!(ui.dialog(&w.view()).is_none());
    assert!(ui.lines(&w.view()).is_empty());
    assert_eq!(ui.unseen(&w.view()).len(), 2);
}

#[test]
fn the_keyboard_goes_to_the_nearest_line_with_a_button_else_to_close() {
    let mut w = listed();
    let mut ui = CredentialsUi::default();
    // Tokens, Token 7, Token 9, Sessions, Session: lines 1, 2 and 4 have a button
    let lines = ui.lines(&w.view());
    assert_eq!(nearest_action(&lines, 2), Some(2));
    assert_eq!(nearest_action(&lines, 3), Some(2));
    assert_eq!(nearest_action(&lines, 0), Some(1));
    assert_eq!(nearest_action(&lines, 40), Some(4));
    // no tokens and no sessions: only headings and notes
    for (action, outcome) in [
        (
            CredentialAction::ListTokens { user: "ann".into() },
            AdminOutcome::Tokens(vec![]),
        ),
        (
            CredentialAction::ListSessions { user: "ann".into() },
            AdminOutcome::Sessions(vec![]),
        ),
    ] {
        creds(&mut w, action, Ok(outcome));
    }
    let lines = ui.lines(&w.view());
    assert!(!lines.is_empty());
    assert_eq!(nearest_action(&lines, 1), None);
    assert_eq!(nearest_action(&[], 0), None);
}
