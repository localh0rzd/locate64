//! Which question or small form the Settings window shows as a dialog, from
//! the model's and the rows' own state.

use locate64_core::Fingerprint;
use locate64_core::settings_window::{
    AdminAction, AdminOutcome, CloseAnswer, CredentialAction, FieldId, ListedSession, ListedToken,
    ListedUser, ManagedUser, Message, Platform, Secret, SettingsWindow, SettingsWindowEvent as Ev,
    ViewState,
};
use locate64_gui::settings_access_rows::{AccessAct, AccessKind, AccessLine, AccessRef, AccessRow};
use locate64_gui::settings_admin_rows::{Act, AdminKind, AdminLine, AdminRef, AdminRow};
use locate64_gui::settings_credentials_rows::{CredAct, CredRef, CredRow, CredentialsUi};
use locate64_gui::settings_prompt::{
    Answer, Outcome, Prompt, PromptKey, RowFocus, Sources, asked_by, outcome, pick,
};
use locate64_gui::settings_sync_rows::RemovalPrompt;
use locate64_gui::settings_users_rows::{UserAct, UserRef, UserRow, UsersUi};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n\n[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\n";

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
    let user = |name: &str, is_admin: bool| ListedUser {
        name: name.into(),
        is_admin,
        disabled: false,
        managed: ManagedUser::default(),
    };
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::ListUsers.call(),
        result: Ok(AdminOutcome::Users(vec![
            user("admin", true),
            user("bob", false),
        ])),
    });
    w.send(Ev::ServerCategoryChosen { server: SRV.into() });
    w.send(Ev::AdminCredentialsRequested {
        server: SRV.into(),
        user: "bob".into(),
    });
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::Credentials(CredentialAction::ListTokens { user: "bob".into() }).call(),
        result: Ok(AdminOutcome::Tokens(vec![ListedToken {
            id: 7,
            name: "phone".into(),
            created: 1_800_000_000,
        }])),
    });
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminAction::Credentials(CredentialAction::ListSessions { user: "bob".into() })
            .call(),
        result: Ok(AdminOutcome::Sessions(vec![ListedSession {
            id: 3,
            expires: 1_800_001_000,
        }])),
    });
    w.drain_commands();
    w
}

/// What the window would show, from the model and the rows' states.
fn shown(w: &SettingsWindow, users: &mut UsersUi, creds: &mut CredentialsUi) -> Option<Prompt> {
    let view: ViewState = w.view();
    let users = users.lines(&view);
    let creds = creds.lines(&view);
    pick(&Sources {
        view: &view,
        stop: None,
        root: None,
        sync: None,
        admin: &[],
        access: &[],
        users: &users,
        creds: &creds,
    })
}

/// Nothing but the view: a base for `Sources { stop: .., ..bare(&view) }`.
fn bare(view: &ViewState) -> Sources<'_> {
    Sources {
        view,
        stop: None,
        root: None,
        sync: None,
        admin: &[],
        access: &[],
        users: &[],
        creds: &[],
    }
}

fn nothing_pending() -> (UsersUi, CredentialsUi) {
    (UsersUi::default(), CredentialsUi::default())
}

#[test]
fn nothing_is_asked_while_nothing_is_pending() {
    let w = window();
    let (mut u, mut c) = nothing_pending();
    assert_eq!(shown(&w, &mut u, &mut c), None);
}

#[test]
fn removing_a_server_asks_with_a_named_action_and_a_second_way() {
    let mut w = window();
    w.send(Ev::RemoveServerRequested { url: SRV.into() });
    let (mut u, mut c) = nothing_pending();
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert_eq!(p.key, PromptKey::ServerRemoval);
    assert_eq!(p.action, "Remove Server");
    assert_eq!(
        p.alt.as_deref(),
        Some("Remove Server and Delete Synced Indexes")
    );
    assert_eq!(p.cancel, "Cancel");
    assert!(p.text.contains(SRV));
    // answered: gone
    w.send(Ev::RemoveServerCancelled);
    assert_eq!(shown(&w, &mut u, &mut c), None);
}

#[test]
fn removing_a_database_names_the_database_and_offers_its_index() {
    let mut w = window();
    let id = w.view().databases[0].id;
    w.send(Ev::RemoveDatabaseRequested { database: id });
    let (mut u, mut c) = nothing_pending();
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert_eq!(p.key, PromptKey::DatabaseRemoval);
    assert_eq!(p.action, "Remove Database");
    assert_eq!(
        p.alt.as_deref(),
        Some("Remove Database and Delete its Index")
    );
    assert!(p.text.contains("media"));
}

#[test]
fn deleting_a_user_asks_with_the_users_name_on_the_button() {
    let mut w = window();
    w.send(Ev::AdminUserDeleteRequested {
        server: SRV.into(),
        name: "bob".into(),
    });
    let (mut u, mut c) = nothing_pending();
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert!(matches!(p.key, PromptKey::UserDelete(_)));
    assert_eq!(p.action, "Delete User");
    assert!(p.text.contains("bob"));
}

#[test]
fn the_add_user_form_is_a_dialog_with_a_name_and_a_password_field() {
    let w = window();
    let (mut u, mut c) = nothing_pending();
    u.lines(&w.view());
    let server = UserRef {
        server: SRV.into(),
        row: UserRow::Server,
    };
    u.act(&server, UserAct::OpenAdd, &w.view());
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert!(matches!(p.key, PromptKey::UserAdd(_)));
    assert_eq!(p.action, "Add User");
    let labels: Vec<_> = p
        .fields
        .iter()
        .map(|f| (f.label.as_str(), f.secret))
        .collect();
    assert_eq!(labels, [("Name", false), ("Password", true)]);
    // what is typed shows again, and the edits go to the field's line
    let add_name = UserRef {
        server: SRV.into(),
        row: UserRow::AddName,
    };
    u.act(&add_name, UserAct::Edited("cy".into()), &w.view());
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert_eq!(p.fields[0].value, "cy");
    // Cancel closes it
    u.act(&add_name, UserAct::Cancel, &w.view());
    assert_eq!(shown(&w, &mut u, &mut c), None);
}

#[test]
fn a_password_reset_is_a_dialog_with_one_secret_field_naming_the_user() {
    let w = window();
    let (mut u, mut c) = nothing_pending();
    u.lines(&w.view());
    let bob = UserRef {
        server: SRV.into(),
        row: UserRow::User("bob".into()),
    };
    u.act(&bob, UserAct::OpenReset, &w.view());
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert!(matches!(p.key, PromptKey::UserReset(_)));
    assert_eq!(p.action, "Set Password");
    assert!(p.text.contains("bob"));
    assert_eq!(p.fields.len(), 1);
    assert!(p.fields[0].secret);
}

#[test]
fn revoking_a_token_and_ending_a_session_name_their_action() {
    let w = window();
    let (mut u, mut c) = nothing_pending();
    c.lines(&w.view());
    let token = CredRef {
        server: SRV.into(),
        row: CredRow::Token(7),
    };
    c.act(&token, CredAct::Remove, &w.view());
    let p = shown(&w, &mut u, &mut c).unwrap();
    assert_eq!(p.action, "Revoke Token");
    assert!(p.text.contains("phone"));
    c.act(&token, CredAct::Keep, &w.view());
    assert_eq!(shown(&w, &mut u, &mut c), None);
    let session = CredRef {
        server: SRV.into(),
        row: CredRow::Session(3),
    };
    c.act(&session, CredAct::Remove, &w.view());
    assert_eq!(shown(&w, &mut u, &mut c).unwrap().action, "End Session");
}

#[test]
fn an_untrusted_certificate_shows_its_fingerprint_beside_trust_certificate() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::SignInSubmitted {
        url: SRV.into(),
        username: "alice".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    let fingerprint = Fingerprint::parse(&"ab".repeat(32)).unwrap();
    w.send(Ev::CertificateUntrusted {
        url: SRV.into(),
        fingerprint: fingerprint.clone(),
    });
    let p = pick(&bare(&w.view())).unwrap();
    assert_eq!(p.key, PromptKey::Certificate);
    assert_eq!(p.action, "Trust Certificate");
    assert_eq!(p.detail, fingerprint.to_string());
    assert!(p.text.contains(SRV));
}

#[test]
fn a_failed_revoke_while_removing_a_server_names_what_proceeding_does() {
    let w = window();
    let mut view = w.view();
    view.server_revoke_error = Some(Message::plain("settings-servers-error-revoke-failed"));
    let p = pick(&bare(&view)).unwrap();
    assert_eq!(p.key, PromptKey::RevokeFailed);
    assert_eq!(p.action, "Remove Server Anyway");
    assert_eq!(p.cancel, "Cancel");
}

#[test]
fn stopping_a_long_update_asks_with_the_stop_wording_and_keeps_running_on_cancel() {
    let w = window();
    let view = w.view();
    let p = pick(&Sources {
        stop: Some("media"),
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(p.key, PromptKey::StopUpdate);
    assert_eq!(p.cancel, "Keep running");
    assert!(p.text.contains("media"));
}

#[test]
fn removing_a_root_names_the_path_or_leaves_it_out_when_there_is_none() {
    let w = window();
    let view = w.view();
    let named = pick(&Sources {
        root: Some("/data/media"),
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(named.key, PromptKey::RootRemoval);
    assert_eq!(named.action, "Remove Root");
    assert!(named.text.contains("/data/media"));
    let unnamed = pick(&Sources {
        root: Some(""),
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(unnamed.key, PromptKey::RootRemoval);
    assert_eq!(unnamed.text, "Remove this Root from its Database?");
}

#[test]
fn turning_keep_off_asks_with_its_own_text_and_a_way_to_delete_too() {
    let w = window();
    let view = w.view();
    let offer = RemovalPrompt {
        server: SRV.into(),
        database: "media".into(),
        text: "Stop keeping a Synced index of media?".into(),
    };
    let p = pick(&Sources {
        sync: Some(&offer),
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(p.key, PromptKey::SyncRemoval);
    assert_eq!(p.action, "Stop Keeping");
    assert_eq!(p.alt.as_deref(), Some("Stop Keeping and Delete It"));
    assert_eq!(p.cancel, "Cancel");
    assert_eq!(p.text, offer.text);
}

#[test]
fn clearing_the_history_asks_with_a_named_action() {
    let mut w = window();
    w.send(Ev::HistoryClearRequested);
    let p = pick(&bare(&w.view())).unwrap();
    assert_eq!(p.key, PromptKey::ClearHistory);
    assert_eq!(p.action, "Clear History");
}

fn admin_line(row: AdminRow, kind: AdminKind, asking: bool, prompt: &str) -> (AdminRef, AdminLine) {
    (
        AdminRef {
            server: SRV.into(),
            row,
        },
        AdminLine {
            kind,
            text: "notes".into(),
            error: String::new(),
            note: String::new(),
            reason: String::new(),
            checked: false,
            busy: false,
            asking,
            prompt: prompt.into(),
            choice: 0,
            choices: Vec::new(),
            custom_id_shown: false,
            enabled: true,
            enabled_extra: false,
            update: None,
            history: Vec::new(),
        },
    )
}

#[test]
fn a_servers_database_delete_and_update_stop_ask_by_their_line() {
    let w = window();
    let view = w.view();
    let admin = [
        admin_line(
            AdminRow::Database("notes".into()),
            AdminKind::Database,
            false,
            "",
        ),
        admin_line(
            AdminRow::DeleteConfirm("notes".into()),
            AdminKind::DeleteConfirm,
            false,
            "Delete notes?",
        ),
    ];
    let p = pick(&Sources {
        admin: &admin,
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(p.key, PromptKey::AdminDelete(1));
    assert_eq!(p.action, "Delete Database");
    assert_eq!(p.text, "Delete notes?");
    // the keyboard goes back to the Database's line, not the confirmation
    assert_eq!(
        asked_by(
            &p.key,
            &Sources {
                admin: &admin,
                ..bare(&view)
            }
        ),
        Some(RowFocus {
            list: "admin",
            line: 0
        })
    );
    let admin = [admin_line(
        AdminRow::Update("notes".into()),
        AdminKind::Update,
        true,
        "Stop notes?",
    )];
    let p = pick(&Sources {
        admin: &admin,
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(p.key, PromptKey::AdminStop(0));
    assert_eq!(p.text, "Stop notes?");
}

#[test]
fn deleting_an_access_rule_asks_first_and_names_the_rule() {
    let w = window();
    let view = w.view();
    let rule = (
        AccessRef {
            server: SRV.into(),
            row: AccessRow::Rule(3),
        },
        asking_rule("allow /data/media (read)"),
    );
    let access = [rule];
    let p = pick(&Sources {
        access: &access,
        ..bare(&view)
    })
    .unwrap();
    assert_eq!(p.key, PromptKey::AccessDelete(0));
    assert_eq!(p.action, "Delete Access Rule");
    assert!(p.text.contains("allow /data/media (read)"));
}

fn asking_rule(text: &str) -> AccessLine {
    AccessLine {
        kind: AccessKind::Rule,
        text: text.into(),
        note: String::new(),
        database: String::new(),
        status: String::new(),
        error: String::new(),
        choices: Vec::new(),
        choice: 0,
        enabled: true,
        loading: false,
        picker_open: false,
        can_browse: false,
        can_go_up: false,
        denied: false,
        editing: false,
        asking: true,
        saves: false,
        depth: 0,
    }
}

#[test]
fn every_key_maps_its_answers_to_the_old_event_or_row_action() {
    use PromptKey as K;
    // The destructive button acts, Cancel keeps.
    assert_eq!(
        outcome(&K::Certificate, Answer::Action),
        Outcome::Certificate { trust: true }
    );
    assert_eq!(
        outcome(&K::Certificate, Answer::Cancel),
        Outcome::Certificate { trust: false }
    );
    assert_eq!(
        outcome(&K::ServerRemoval, Answer::Alt),
        Outcome::Event(Ev::RemoveServerConfirmed {
            delete_synced_indexes: true
        })
    );
    assert_eq!(
        outcome(&K::ServerRemoval, Answer::Action),
        Outcome::Event(Ev::RemoveServerConfirmed {
            delete_synced_indexes: false
        })
    );
    assert_eq!(
        outcome(&K::ServerRemoval, Answer::Cancel),
        Outcome::Event(Ev::RemoveServerCancelled)
    );
    assert_eq!(
        outcome(&K::RevokeFailed, Answer::Action),
        Outcome::Event(Ev::ProceedWithoutRevoking)
    );
    assert_eq!(
        outcome(&K::RevokeFailed, Answer::Cancel),
        Outcome::Event(Ev::RemoveServerCancelled)
    );
    assert_eq!(
        outcome(&K::DatabaseRemoval, Answer::Alt),
        Outcome::Event(Ev::RemoveDatabaseConfirmed { delete_index: true })
    );
    assert_eq!(
        outcome(&K::DatabaseRemoval, Answer::Cancel),
        Outcome::Event(Ev::RemoveDatabaseCancelled)
    );
    assert_eq!(
        outcome(&K::StopUpdate, Answer::Action),
        Outcome::StopUpdate { stop: true }
    );
    assert_eq!(
        outcome(&K::StopUpdate, Answer::Cancel),
        Outcome::StopUpdate { stop: false }
    );
    assert_eq!(
        outcome(&K::RootRemoval, Answer::Action),
        Outcome::RootRemoval { remove: true }
    );
    assert_eq!(
        outcome(&K::RootRemoval, Answer::Cancel),
        Outcome::RootRemoval { remove: false }
    );
    for answer in [Answer::Action, Answer::Alt, Answer::Cancel] {
        assert_eq!(
            outcome(&K::SyncRemoval, answer),
            Outcome::SyncRemoval(answer)
        );
    }
    assert_eq!(
        outcome(&K::ClearHistory, Answer::Action),
        Outcome::Event(Ev::HistoryClearConfirmed)
    );
    assert_eq!(
        outcome(&K::ClearHistory, Answer::Cancel),
        Outcome::Event(Ev::HistoryClearCancelled)
    );
    assert_eq!(
        outcome(&K::AdminDelete(4), Answer::Action),
        Outcome::Admin(4, Act::Confirm)
    );
    assert_eq!(
        outcome(&K::AdminStop(4), Answer::Cancel),
        Outcome::Admin(4, Act::Keep)
    );
    assert_eq!(
        outcome(&K::AccessDelete(2), Answer::Action),
        Outcome::Access(2, AccessAct::Confirm)
    );
    assert_eq!(
        outcome(&K::AccessDelete(2), Answer::Cancel),
        Outcome::Access(2, AccessAct::Keep)
    );
    assert_eq!(
        outcome(&K::UserDelete(1), Answer::Action),
        Outcome::User(1, UserAct::Confirm)
    );
    assert_eq!(
        outcome(&K::UserDelete(1), Answer::Cancel),
        Outcome::User(1, UserAct::Keep)
    );
    assert_eq!(
        outcome(&K::UserReset(5), Answer::Action),
        Outcome::User(5, UserAct::Submit)
    );
    assert_eq!(
        outcome(&K::UserReset(5), Answer::Cancel),
        Outcome::User(5, UserAct::Cancel)
    );
    // the add form submits on its password line, the one after the name line
    assert_eq!(
        outcome(&K::UserAdd(6), Answer::Action),
        Outcome::User(7, UserAct::Submit)
    );
    assert_eq!(
        outcome(&K::UserAdd(6), Answer::Cancel),
        Outcome::User(6, UserAct::Cancel)
    );
    assert_eq!(
        outcome(&K::Credential(0), Answer::Action),
        Outcome::Cred(0, CredAct::Confirm)
    );
    assert_eq!(
        outcome(&K::Credential(0), Answer::Cancel),
        Outcome::Cred(0, CredAct::Keep)
    );
}

/// The row that asked, from the same sources `pick` reads.
fn asker(w: &SettingsWindow, users: &mut UsersUi, creds: &mut CredentialsUi) -> Option<RowFocus> {
    let view = w.view();
    let users = users.lines(&view);
    let creds = creds.lines(&view);
    let src = Sources {
        users: &users,
        creds: &creds,
        ..bare(&view)
    };
    asked_by(&pick(&src)?.key, &src)
}

#[test]
fn deleting_a_user_gives_the_keyboard_back_to_that_users_line_not_the_confirmation() {
    let mut w = window();
    w.send(Ev::AdminUserDeleteRequested {
        server: SRV.into(),
        name: "bob".into(),
    });
    let (mut u, mut c) = nothing_pending();
    let lines = u.lines(&w.view());
    let bob = lines
        .iter()
        .position(|(r, _)| r.row == UserRow::User("bob".into()))
        .unwrap();
    assert_eq!(
        asker(&w, &mut u, &mut c),
        Some(RowFocus {
            list: "users",
            line: bob
        })
    );
}

#[test]
fn a_password_reset_and_the_add_form_come_back_to_their_lines() {
    let w = window();
    let (mut u, mut c) = nothing_pending();
    let lines = u.lines(&w.view());
    let at = |row: UserRow| lines.iter().position(|(r, _)| r.row == row).unwrap();
    let bob = UserRef {
        server: SRV.into(),
        row: UserRow::User("bob".into()),
    };
    u.act(&bob, UserAct::OpenReset, &w.view());
    assert_eq!(
        asker(&w, &mut u, &mut c),
        Some(RowFocus {
            list: "users",
            line: at(UserRow::User("bob".into()))
        })
    );
    u.act(
        &UserRef {
            server: SRV.into(),
            row: UserRow::Reset("bob".into()),
        },
        UserAct::Cancel,
        &w.view(),
    );
    let server = UserRef {
        server: SRV.into(),
        row: UserRow::Server,
    };
    u.act(&server, UserAct::OpenAdd, &w.view());
    assert_eq!(
        asker(&w, &mut u, &mut c),
        Some(RowFocus {
            list: "users",
            line: at(UserRow::Server)
        })
    );
}

#[test]
fn a_credential_question_comes_back_to_its_own_line() {
    let w = window();
    let (mut u, mut c) = nothing_pending();
    let lines = c.lines(&w.view());
    let token = CredRef {
        server: SRV.into(),
        row: CredRow::Token(7),
    };
    let at = lines.iter().position(|(r, _)| *r == token).unwrap();
    c.act(&token, CredAct::Remove, &w.view());
    assert_eq!(
        asker(&w, &mut u, &mut c),
        Some(RowFocus {
            list: "creds",
            line: at
        })
    );
}

#[test]
fn questions_of_no_row_give_the_keyboard_to_nobody_in_particular() {
    let (mut u, mut c) = nothing_pending();
    // the History's button is the one control of its question
    let mut w = window();
    w.send(Ev::HistoryClearRequested);
    assert_eq!(
        asker(&w, &mut u, &mut c),
        Some(RowFocus {
            list: "history",
            line: 0
        })
    );
    // a Server's removal names the Server's row
    let mut w = window();
    w.send(Ev::RemoveServerRequested { url: SRV.into() });
    assert_eq!(
        asker(&w, &mut u, &mut c),
        Some(RowFocus {
            list: "servers",
            line: 0
        })
    );
}

#[test]
fn a_row_that_is_gone_hands_the_keyboard_to_its_neighbour() {
    let at = RowFocus {
        list: "users",
        line: 4,
    };
    assert_eq!(at.within(9), Some(at.clone()));
    // the last lines went away: the one before the end
    assert_eq!(
        at.within(3),
        Some(RowFocus {
            list: "users",
            line: 2
        })
    );
    assert_eq!(at.within(0), None);
    assert_eq!(at.key(), "users:4");
}

#[test]
fn a_stopped_update_of_a_server_gives_the_keyboard_back_to_its_line() {
    let w = window();
    let view = w.view();
    let admin = [
        admin_line(
            AdminRow::Database("media".into()),
            AdminKind::Database,
            false,
            "",
        ),
        admin_line(
            AdminRow::Update("media".into()),
            AdminKind::Update,
            true,
            "Stop?",
        ),
    ];
    let src = Sources {
        admin: &admin,
        ..bare(&view)
    };
    let p = pick(&src).unwrap();
    assert_eq!(p.key, PromptKey::AdminStop(1));
    assert_eq!(
        asked_by(&p.key, &src),
        Some(RowFocus {
            list: "admin",
            line: 1
        })
    );
}

#[test]
fn removing_a_web_link_is_asked_with_its_action_on_the_button() {
    use locate64_core::settings_window::{SettingsCategory, WebLinkScope, WebLinkText};
    let server = "http://srv.test";
    let doc = "[servers.\"http://srv.test\"]\nusername = \"ann\"\ntoken_id = 7\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    w.send(Ev::WebLinksLoaded {
        server: server.into(),
        admin: vec![],
        own: vec![WebLinkText::new("/srv/me", "https://me.example/")],
    });
    let id = w.view().web_links.unwrap().servers[0].own.rows[0].id;
    w.send(Ev::WebLinkRemoved {
        server: server.into(),
        scope: WebLinkScope::Own,
        id,
    });
    let view = w.view();
    let p = pick(&bare(&view)).unwrap();
    assert_eq!(
        p.key,
        PromptKey::WebLinkRemoval(server.into(), WebLinkScope::Own)
    );
    assert_eq!(p.action, "Remove web link");
    assert!(p.text.contains("/srv/me"), "{}", p.text);
    assert_eq!(
        outcome(&p.key, Answer::Action),
        Outcome::Event(Ev::WebLinkRemoveConfirmed {
            server: server.into(),
            scope: WebLinkScope::Own,
        })
    );
    assert_eq!(
        outcome(&p.key, Answer::Cancel),
        Outcome::Event(Ev::WebLinkRemoveCancelled {
            server: server.into(),
            scope: WebLinkScope::Own,
        })
    );
}

/// A window with a half-typed Database name and the close question asked.
fn asked_to_close() -> SettingsWindow {
    let mut w = window();
    let database = w.view().databases[0].id;
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(database),
        value: "music".into(),
    });
    w.send(Ev::CloseRequested);
    w
}

#[test]
fn closing_with_something_pending_asks_and_lists_what_is_pending() {
    let w = asked_to_close();
    let (mut users, mut creds) = nothing_pending();
    let p = shown(&w, &mut users, &mut creds).unwrap();
    assert_eq!(p.key, PromptKey::CloseQuestion);
    assert_eq!(p.text, "Save your changes before closing?");
    assert_eq!(p.items, "• Database media");
    assert_eq!(p.action, "Save");
    assert_eq!(p.alt.as_deref(), Some("Discard"));
    assert_eq!(p.cancel, "Keep editing");
    assert!(!p.destructive);
}

#[test]
fn the_close_question_comes_before_any_other_question() {
    let mut w = asked_to_close();
    w.send(Ev::RemoveServerRequested { url: SRV.into() });
    let (mut users, mut creds) = nothing_pending();
    let p = shown(&w, &mut users, &mut creds).unwrap();
    assert_eq!(p.key, PromptKey::CloseQuestion);
}

#[test]
fn the_close_questions_buttons_are_its_three_answers() {
    for (answer, expected) in [
        (Answer::Action, CloseAnswer::Save),
        (Answer::Alt, CloseAnswer::Discard),
        (Answer::Cancel, CloseAnswer::KeepEditing),
    ] {
        assert_eq!(
            outcome(&PromptKey::CloseQuestion, answer),
            Outcome::Event(Ev::CloseQuestionAnswered { answer: expected })
        );
    }
}

#[test]
fn only_a_question_that_destroys_something_has_a_destructive_button() {
    let (mut users, mut creds) = nothing_pending();
    let mut w = window();
    w.send(Ev::RemoveServerRequested { url: SRV.into() });
    assert!(shown(&w, &mut users, &mut creds).unwrap().destructive);

    let mut w = window();
    let database = w.view().databases[0].id;
    w.send(Ev::RemoveDatabaseRequested { database });
    assert!(shown(&w, &mut users, &mut creds).unwrap().destructive);

    let view = window().view();
    let p = pick(&Sources {
        stop: Some("media"),
        ..bare(&view)
    })
    .unwrap();
    assert!(!p.destructive, "stopping an Update destroys nothing");
    let p = pick(&Sources {
        root: Some("/data/media"),
        ..bare(&view)
    })
    .unwrap();
    assert!(p.destructive);
}
