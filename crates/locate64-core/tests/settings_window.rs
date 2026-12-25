use crate::common;
use locate64_core::search_window::Language;
use locate64_core::settings_window::{
    CloseAnswer, ConnectionFailure, ConnectionInfo, ConnectionStatus, DatabaseRowId, ExcludePreset,
    FieldId, MessageArg, PickTarget, Platform, RevokeFailure, Secret, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, SignInFailure, Theme,
};
use locate64_core::{Config, ConfigError, TokenStorage};

const DOC: &str = r#"# my locate64 config
future_key = "kept"

# the media disk
[databases.media]
one_filesystem = false # keep going

[[databases.media.roots]]
scan_path = "/data/media"

[databases.docs]

[[databases.docs.roots]]
scan_path = "/home/me/docs"
"#;

/// DOC with its scan paths absolute on this platform.
fn pdoc() -> String {
    common::portable_roots(DOC)
}

fn window(doc: &str) -> SettingsWindow {
    SettingsWindow::new(&common::portable_roots(doc), Platform::default()).unwrap()
}

/// The row id of the Database that is called `name` right now.
fn row(w: &SettingsWindow, name: &str) -> DatabaseRowId {
    w.view()
        .databases
        .iter()
        .find(|d| d.name == name)
        .unwrap()
        .id
}

/// Types a name into the field, without leaving it.
fn type_name(w: &mut SettingsWindow, id: DatabaseRowId, to: &str) {
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(id),
        value: to.into(),
    });
}

/// Types a name and leaves the field (focus loss or Return).
fn rename(w: &mut SettingsWindow, id: DatabaseRowId, to: &str) {
    type_name(w, id, to);
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
}

fn written(w: &mut SettingsWindow) -> String {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { text, .. }] => text.clone(),
        other => panic!("expected one write, got {other:?}"),
    }
}

fn names(w: &SettingsWindow) -> Vec<String> {
    w.view().databases.iter().map(|d| d.name.clone()).collect()
}

#[test]
fn a_committed_rename_is_written_once_keeping_comments_order_and_unknown_keys() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    type_name(&mut w, id, "movies");
    assert!(w.drain_commands().is_empty(), "typing writes nothing");
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    let text = written(&mut w);

    let expected = pdoc().replace("databases.media", "databases.movies");
    assert_eq!(text, expected);
    assert!(Config::parse(&text).unwrap().database("movies").is_some());
    // leaving the field again changes nothing
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_duplicate_name_is_a_field_error_and_is_not_written() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "docs");
    let view = w.view();
    let media = &view.databases[0];
    assert_eq!(media.name, "docs", "the typed name stays");
    let error = media.error.as_ref().expect("field error");
    assert_eq!(error.id, "settings-error-duplicate-database-name");
    assert_eq!(error.args, [("name", MessageArg::Text("docs".into()))]);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn an_invalid_name_does_not_hold_back_a_valid_one_elsewhere() {
    let mut w = window(DOC);
    let (media, docs) = (row(&w, "media"), row(&w, "docs"));
    rename(&mut w, media, "bad name");
    assert!(w.drain_commands().is_empty());
    rename(&mut w, docs, "notes");
    let text = written(&mut w);
    assert!(text.contains("[databases.notes]"));
    assert!(
        text.contains("[databases.media]"),
        "the invalid one is not written"
    );
    assert!(!text.contains("bad name"));
    let view = w.view();
    assert_eq!(view.databases[0].name, "bad name");
    assert!(view.databases[0].error.is_some());
    assert!(view.databases[1].error.is_none());
}

#[test]
fn text_still_being_typed_is_not_written_by_another_commit() {
    let mut w = window(DOC);
    let (media, docs) = (row(&w, "media"), row(&w, "docs"));
    type_name(&mut w, media, "movies");
    rename(&mut w, docs, "notes");
    let text = written(&mut w);
    assert!(text.contains("[databases.media]") && text.contains("[databases.notes]"));
    assert_eq!(w.view().databases[0].name, "movies");
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(media),
    });
    assert!(written(&mut w).contains("[databases.movies]"));
}

#[test]
fn validation_reports_what_the_config_module_reports() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "bad name");
    let view = w.view();
    let error = view.databases[0].error.as_ref().expect("field error");
    let Err(ConfigError::Invalid { problem, .. }) = Config::parse(
        &pdoc()
            .replace("databases.media", "databases.\"bad name\"")
            .replace("future_key = \"kept\"", ""),
    ) else {
        panic!("Config accepts the name");
    };
    assert_eq!(error.id, "settings-error-database-name-invalid");
    assert_eq!(error.args, [("problem", MessageArg::Text(problem))]);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn renames_can_swap_names() {
    let mut w = window(DOC);
    let (media, docs) = (row(&w, "media"), row(&w, "docs"));
    rename(&mut w, media, "docs");
    rename(&mut w, docs, "media");
    let text = written(&mut w);
    let c = Config::parse(&text).unwrap();
    assert_eq!(
        c.database("docs").unwrap().roots()[0].scan_path().to_str(),
        Some(common::root("/data/media").as_str())
    );
}

#[test]
fn another_databases_config_error_still_shows_while_a_duplicate_exists() {
    let doc = r#"
[databases.a]
[[databases.a.roots]]
scan_path = "/a"
[databases.b]
[[databases.b.roots]]
scan_path = "relative"
[databases.c]
[[databases.c.roots]]
scan_path = "/c"
"#;
    let mut w = window(doc);
    let c = row(&w, "c");
    rename(&mut w, c, "a");
    let view = w.view();
    assert_eq!(
        view.databases[0].error.as_ref().unwrap().id,
        "settings-error-duplicate-database-name"
    );
    // a Root-level problem is flagged on the Root's field, not on the row
    assert_eq!(
        view.databases[1].roots[0]
            .scan_path_error
            .as_ref()
            .unwrap()
            .id,
        "settings-error-scan-path-relative"
    );
    assert_eq!(
        view.databases[2].error.as_ref().unwrap().id,
        "settings-error-duplicate-database-name"
    );
}

#[test]
fn renaming_works_when_databases_is_an_inline_table() {
    let doc = "databases = { media = { roots = [{ scan_path = \"/m\" }] }, docs = { roots = [{ scan_path = \"/d\" }] } }\n";
    let mut w = window(doc);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let text = written(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("movies").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some(common::root("/m").as_str())
    );
    assert!(config.database("media").is_none());
}

// ---- Servers: add, sign in, sign out, connection test, remove ----

const URL: &str = "https://nas.example:8443";

fn platform(keychain: bool) -> Platform {
    Platform {
        keychain,
        ..Platform::default()
    }
}

fn with_keychain(keychain: bool) -> SettingsWindow {
    SettingsWindow::new(&common::portable_roots(DOC), platform(keychain)).unwrap()
}

fn sign_in_to(w: &mut SettingsWindow, url: &str, password: &str) {
    w.send(Ev::SignInSubmitted {
        url: url.into(),
        username: "alice".into(),
        password: Secret::new(password),
    });
}

fn sign_in(w: &mut SettingsWindow, password: &str) {
    sign_in_to(w, URL, password);
}

fn signed_in_with(w: &mut SettingsWindow, token_id: i64, token: &str) {
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "alice".into(),
        token_id,
        token: Secret::new(token),
    });
}

fn signed_in(w: &mut SettingsWindow) {
    signed_in_with(w, 7, "l64_secret");
}

/// A model with Server `URL` signed in (token 7) and no commands pending.
fn connected(keychain: bool) -> SettingsWindow {
    let mut w = with_keychain(keychain);
    sign_in(&mut w, "pw");
    signed_in(&mut w);
    w.drain_commands();
    w
}

fn storage(keychain: bool) -> TokenStorage {
    if keychain {
        TokenStorage::Keychain
    } else {
        TokenStorage::File
    }
}

fn config_text(cmds: &[Cmd]) -> String {
    cmds.iter()
        .rev()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("a config write")
}

#[test]
fn only_the_sign_in_command_carries_the_password() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "hunter2");
    let cmds = w.drain_commands();
    assert_eq!(
        cmds,
        [Cmd::SignIn {
            url: URL.into(),
            username: "alice".into(),
            password: Secret::new("hunter2"),
            token_name: "locate64".into(),
            pin: None,
        }]
    );
    assert!(w.view().server_sign_in_pending);

    signed_in(&mut w);
    let cmds = w.drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [
            Cmd::StoreSecret { .. },
            Cmd::WriteConfig { .. },
            Cmd::TestConnection { .. },
            // and its Databases for the sync options
            Cmd::FetchSyncDatabases { .. }
        ]
    ));
    assert!(!config_text(&cmds).contains("hunter2"));
    assert!(!w.view().server_sign_in_pending);
}

#[test]
fn secrets_do_not_show_in_debug_output() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "hunter2");
    let cmds = w.drain_commands();
    assert!(!format!("{cmds:?}").contains("hunter2"));
    assert!(format!("{cmds:?}").contains("***"));
    signed_in(&mut w);
    assert!(!format!("{:?}", w.drain_commands()).contains("l64_secret"));
}

#[test]
fn the_token_name_includes_the_device_name_when_given() {
    let mut w = SettingsWindow::new(
        &pdoc(),
        Platform {
            device_name: Some("laptop".into()),
            ..platform(true)
        },
    )
    .unwrap();
    sign_in(&mut w, "p");
    let cmds = w.drain_commands();
    let [Cmd::SignIn { token_name, .. }] = cmds.as_slice() else {
        panic!("expected sign-in");
    };
    assert_eq!(token_name, "locate64 (laptop)");
}

#[test]
fn successful_sign_in_stores_the_token_in_the_keychain_and_writes_the_server_entry() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "hunter2");
    w.drain_commands();
    signed_in(&mut w);
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 4);
    assert_eq!(
        cmds[0],
        Cmd::StoreSecret {
            url: URL.into(),
            token_id: 7,
            secret: Secret::new("l64_secret"),
            storage: TokenStorage::Keychain,
        }
    );
    // the new token is asked who it belongs to (the Admin section), after it is
    // stored and the entry written
    assert!(matches!(cmds[1], Cmd::WriteConfig { .. }));
    assert_eq!(
        cmds[2],
        Cmd::TestConnection {
            url: URL.into(),
            storage: TokenStorage::Keychain,
            pin: None,
        }
    );
    let text = config_text(&cmds);
    assert!(
        text.starts_with(pdoc().trim_end()),
        "existing text preserved"
    );
    assert!(text.contains(&format!("[servers.\"{URL}\"]")));
    assert!(text.contains("username = \"alice\""));
    assert!(text.contains("token_id = 7"));
    assert!(text.contains("token_storage = \"keychain\""));
    assert!(!text.contains("l64_secret") && !text.contains("hunter2"));
    let servers = Config::parse(&text).unwrap().servers().to_vec();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].token_id, Some(7));
    let view = w.view();
    assert_eq!(view.servers.len(), 1);
    assert_eq!(view.servers[0].url, URL);
    assert_eq!(view.servers[0].username, "alice");
    assert!(view.servers[0].signed_in);
    assert_eq!(view.token_storage_note, None);
}

#[test]
fn without_a_keychain_the_token_goes_to_the_file_and_the_form_says_so_from_the_start() {
    let mut w = with_keychain(false);
    assert_eq!(
        w.view().token_storage_note.map(|m| m.id),
        Some("settings-servers-token-in-file")
    );
    sign_in(&mut w, "hunter2");
    w.drain_commands();
    signed_in(&mut w);
    let cmds = w.drain_commands();
    assert_eq!(
        cmds[0],
        Cmd::StoreSecret {
            url: URL.into(),
            token_id: 7,
            secret: Secret::new("l64_secret"),
            storage: TokenStorage::File,
        }
    );
    let text = config_text(&cmds);
    assert!(text.contains("token_storage = \"file\""));
    assert!(!text.contains("l64_secret"));
}

#[test]
fn a_failed_sign_in_shows_the_reason_and_writes_nothing() {
    for (reason, id) in [
        (
            SignInFailure::InvalidCredentials,
            "settings-servers-error-invalid-credentials",
        ),
        (
            SignInFailure::TooManyAttempts { retry_after: 30 },
            "settings-servers-error-too-many-attempts",
        ),
        (
            SignInFailure::Unreachable,
            "settings-servers-error-unreachable",
        ),
        (SignInFailure::ServerError, "settings-servers-error-server"),
    ] {
        let mut w = with_keychain(true);
        sign_in(&mut w, "wrong");
        w.drain_commands();
        w.send(Ev::SignInFailed { reason });
        assert!(w.drain_commands().is_empty());
        let view = w.view();
        assert!(!view.server_sign_in_pending);
        assert_eq!(view.server_sign_in_error.map(|m| m.id), Some(id));
        assert!(view.servers.is_empty());
    }
}

#[test]
fn the_url_is_validated_and_normalised_on_submit() {
    for bad in [
        "",
        "nas.example",
        "ftp://nas.example",
        "https://",
        "https:// x",
        "http:///path",
    ] {
        let mut w = with_keychain(true);
        sign_in_to(&mut w, bad, "pw");
        assert!(w.drain_commands().is_empty(), "{bad:?}");
        let view = w.view();
        assert_eq!(
            view.server_url_error.map(|m| m.id),
            Some("settings-servers-error-invalid-url"),
            "{bad:?}"
        );
        assert!(!view.server_sign_in_pending);
    }
    let mut w = with_keychain(true);
    sign_in_to(&mut w, "HTTPS://NAS.Example:8443/", "pw");
    let cmds = w.drain_commands();
    let [Cmd::SignIn { url, .. }] = cmds.as_slice() else {
        panic!("expected sign-in");
    };
    assert_eq!(url, URL);
    assert_eq!(w.view().server_url_error, None);
}

#[test]
fn unexpected_events_are_ignored() {
    let mut w = with_keychain(true);
    // a result with nothing pending: nothing is stored, and the token it
    // brings is thrown away
    signed_in(&mut w);
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| matches!(c, Cmd::DiscardToken { .. }))
    );
    assert!(w.view().servers.is_empty());
    // a second submit while one is pending
    sign_in(&mut w, "first");
    assert_eq!(w.drain_commands().len(), 1);
    sign_in(&mut w, "second");
    assert!(w.drain_commands().is_empty());
    // a result for a different URL
    w.send(Ev::SignInSucceeded {
        url: "https://other.example".into(),
        username: "alice".into(),
        token_id: 1,
        token: Secret::new("t"),
    });
    // nothing is stored, and the token it brings is thrown away
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::DiscardToken { .. }]
    ));
    assert!(w.view().server_sign_in_pending);
    // unknown URLs for test and result
    w.send(Ev::TestConnectionRequested {
        url: "https://other.example".into(),
    });
    w.send(Ev::ConnectionTested {
        url: "https://other.example".into(),
        result: Err(ConnectionFailure::Unreachable),
    });
    assert!(w.drain_commands().is_empty());
    // a revoke result with nothing pending
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn connection_test_shows_reachability_version_and_user() {
    let mut w = connected(true);

    w.send(Ev::TestConnectionRequested { url: URL.into() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::TestConnection {
            url: URL.into(),
            storage: TokenStorage::Keychain,
            pin: None,
        }]
    );
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Testing);

    let info = ConnectionInfo {
        version: Some("0.3.1".into()),
        username: "alice".into(),
        is_admin: false,
    };
    w.send(Ev::ConnectionTested {
        url: URL.into(),
        result: Ok(info.clone()),
    });
    assert_eq!(
        w.view().servers[0].connection,
        ConnectionStatus::Reachable(info)
    );

    w.send(Ev::TestConnectionRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::ConnectionTested {
        url: URL.into(),
        result: Err(ConnectionFailure::Unreachable),
    });
    assert_eq!(
        w.view().servers[0].connection,
        ConnectionStatus::Failed(ConnectionFailure::Unreachable)
    );
}

#[test]
fn removing_a_server_asks_revokes_then_cleans_up_once_the_revoke_is_answered() {
    for keychain in [true, false] {
        for delete_synced in [false, true] {
            let mut w = connected(keychain);
            w.send(Ev::RemoveServerRequested { url: URL.into() });
            assert!(w.drain_commands().is_empty(), "nothing before confirmation");
            assert_eq!(w.view().pending_server_removal.as_deref(), Some(URL));

            w.send(Ev::RemoveServerConfirmed {
                delete_synced_indexes: delete_synced,
            });
            assert_eq!(
                w.drain_commands(),
                [Cmd::RevokeToken {
                    url: URL.into(),
                    token_id: 7,
                    storage: storage(keychain),
                    pin: None,
                }]
            );
            assert_eq!(w.view().pending_server_removal, None);
            assert_eq!(w.view().server_leaving.as_deref(), Some(URL));
            assert_eq!(w.view().servers.len(), 1, "still there until revoked");

            w.send(Ev::TokenRevoked {
                url: URL.into(),
                token_id: 7,
                result: Ok(()),
            });
            let cmds = w.drain_commands();
            let mut expected = vec![Cmd::DeleteSecret {
                url: URL.into(),
                storage: storage(keychain),
            }];
            if delete_synced {
                expected.push(Cmd::DeleteSyncedIndexes {
                    url: URL.into(),
                    username: "alice".into(),
                    pin: None,
                });
            }
            assert_eq!(&cmds[..expected.len()], expected.as_slice());
            assert_eq!(cmds.len(), expected.len() + 1);
            assert_eq!(config_text(&cmds), pdoc());
            let view = w.view();
            assert!(view.servers.is_empty());
            assert_eq!(view.server_leaving, None);
        }
    }
}

#[test]
fn the_removal_confirmation_can_be_cancelled() {
    let mut w = connected(true);
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    w.send(Ev::RemoveServerCancelled);
    assert_eq!(w.view().pending_server_removal, None);
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: true,
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().servers.len(), 1);
}

#[test]
fn signing_out_revokes_and_deletes_the_secret_but_keeps_the_entry_and_synced_indexes() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RevokeToken {
            url: URL.into(),
            token_id: 7,
            storage: TokenStorage::Keychain,
            pin: None,
        }]
    );
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let cmds = w.drain_commands();
    assert_eq!(
        cmds[0],
        Cmd::DeleteSecret {
            url: URL.into(),
            storage: TokenStorage::Keychain
        }
    );
    assert_eq!(cmds.len(), 2, "no synced-index deletion");
    let text = config_text(&cmds);
    let servers = Config::parse(&text).unwrap().servers().to_vec();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].username, "alice");
    assert_eq!(servers[0].token_id, None);
    assert!(!text.contains("token_id"));
    let view = w.view();
    assert_eq!(view.servers.len(), 1);
    assert!(!view.servers[0].signed_in);
}

#[test]
fn a_failed_revoke_is_shown_and_can_be_skipped() {
    for remove in [false, true] {
        let mut w = connected(true);
        if remove {
            w.send(Ev::RemoveServerRequested { url: URL.into() });
            w.send(Ev::RemoveServerConfirmed {
                delete_synced_indexes: true,
            });
        } else {
            w.send(Ev::SignOutRequested { url: URL.into() });
        }
        w.drain_commands();
        w.send(Ev::TokenRevoked {
            url: URL.into(),
            token_id: 7,
            result: Err(RevokeFailure::Unreachable),
        });
        assert!(w.drain_commands().is_empty(), "nothing is cleaned up yet");
        let view = w.view();
        assert_eq!(
            view.server_revoke_error.map(|m| m.id),
            Some("settings-servers-error-revoke-failed")
        );
        assert_eq!(view.servers.len(), 1);

        w.send(Ev::ProceedWithoutRevoking);
        let cmds = w.drain_commands();
        assert!(!cmds.iter().any(|c| matches!(c, Cmd::RevokeToken { .. })));
        assert!(matches!(cmds[0], Cmd::DeleteSecret { .. }));
        assert_eq!(
            cmds.iter()
                .any(|c| matches!(c, Cmd::DeleteSyncedIndexes { .. })),
            remove
        );
        let view = w.view();
        assert_eq!(view.server_revoke_error, None);
        assert_eq!(view.server_leaving, None);
        assert_eq!(view.servers.len(), usize::from(!remove));
    }
}

#[test]
fn cancelling_after_a_failed_revoke_abandons_the_sign_out() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Err(RevokeFailure::ServerError),
    });
    w.send(Ev::RemoveServerCancelled);
    let view = w.view();
    assert_eq!(view.server_leaving, None);
    assert_eq!(view.server_revoke_error, None);
    assert!(view.servers[0].signed_in);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn signing_in_again_revokes_the_old_token_before_replacing_it() {
    let mut w = connected(true);
    sign_in(&mut w, "pw");
    w.drain_commands();
    signed_in_with(&mut w, 8, "l64_new");
    let cmds = w.drain_commands();
    assert_eq!(
        cmds[0],
        Cmd::RevokeToken {
            url: URL.into(),
            token_id: 7,
            storage: TokenStorage::Keychain,
            pin: None,
        }
    );
    assert!(matches!(cmds[1], Cmd::StoreSecret { .. }));
    let text = config_text(&cmds);
    assert!(text.contains("token_id = 8") && !text.contains("token_id = 7"));
    assert_eq!(Config::parse(&text).unwrap().servers().len(), 1);
}

#[test]
fn signing_in_to_a_signed_out_server_sends_no_revoke() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    w.drain_commands();
    sign_in(&mut w, "pw");
    w.drain_commands();
    signed_in_with(&mut w, 9, "l64_again");
    let cmds = w.drain_commands();
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::RevokeToken { .. })));
    assert!(config_text(&cmds).contains("token_id = 9"));
}

#[test]
fn servers_can_be_added_to_an_inline_servers_table() {
    let doc = format!("servers = {{ \"http://old\" = {{ username = \"bob\" }} }}\n{DOC}");
    let mut w = SettingsWindow::new(&common::portable_roots(&doc), platform(true)).unwrap();
    sign_in(&mut w, "pw");
    w.drain_commands();
    signed_in(&mut w);
    let text = config_text(&w.drain_commands());
    let servers = Config::parse(&text).unwrap().servers().to_vec();
    assert_eq!(servers.len(), 2);
    assert!(
        servers
            .iter()
            .any(|s| s.url == URL && s.token_id == Some(7))
    );
    assert!(servers.iter().any(|s| s.url == "http://old"));
}

#[test]
fn signing_in_leaves_a_name_still_being_typed_unwritten() {
    let mut w = connected(true);
    let id = row(&w, "media");
    type_name(&mut w, id, "movies");
    sign_in_to(&mut w, "https://other.example", "pw");
    w.drain_commands();
    w.send(Ev::SignInSucceeded {
        url: "https://other.example".into(),
        username: "alice".into(),
        token_id: 3,
        token: Secret::new("t"),
    });
    let text = config_text(&w.drain_commands());
    assert!(text.contains("databases.media") && !text.contains("movies"));
    let view = w.view();
    assert_eq!(view.databases[0].name, "movies");

    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    let text = config_text(&w.drain_commands());
    assert!(text.contains("databases.movies"));
    assert_eq!(Config::parse(&text).unwrap().servers().len(), 2);
}

const OTHER: &str = "https://other.example";

fn sign_in_other(w: &mut SettingsWindow) {
    sign_in_to(w, OTHER, "pw");
    w.send(Ev::SignInSucceeded {
        url: OTHER.into(),
        username: "alice".into(),
        token_id: 3,
        token: Secret::new("t"),
    });
    w.drain_commands();
}

fn servers_of(w: &SettingsWindow) -> Vec<(String, bool)> {
    w.view()
        .servers
        .iter()
        .map(|s| (s.url.clone(), s.signed_in))
        .collect()
}

#[test]
fn one_server_operation_runs_at_a_time() {
    // a removal confirmation cannot overwrite a sign-out in progress
    let mut w = connected(true);
    sign_in_other(&mut w);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::RemoveServerRequested { url: OTHER.into() });
    assert_eq!(w.view().pending_server_removal, None);
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: true,
    });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    w.drain_commands();
    assert_eq!(
        servers_of(&w),
        [(URL.to_string(), false), (OTHER.to_string(), true)]
    );

    // and a sign-out cannot start while a removal awaits confirmation
    let mut w = connected(true);
    sign_in_other(&mut w);
    w.send(Ev::RemoveServerRequested { url: OTHER.into() });
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().pending_server_removal.as_deref(), Some(OTHER));
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RevokeToken {
            url: OTHER.into(),
            token_id: 3,
            storage: TokenStorage::Keychain,
            pin: None,
        }]
    );
}

#[test]
fn signing_in_is_refused_while_the_same_server_is_being_left() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    sign_in(&mut w, "pw");
    assert!(w.drain_commands().is_empty());
    assert!(!w.view().server_sign_in_pending);
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    w.drain_commands();
    sign_in(&mut w, "pw");
    assert_eq!(w.drain_commands().len(), 1, "allowed once idle");
}

#[test]
fn sign_out_is_refused_while_a_sign_in_is_pending() {
    let mut w = connected(true);
    sign_in_to(&mut w, OTHER, "pw");
    w.drain_commands();
    w.send(Ev::SignOutRequested { url: URL.into() });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn cancel_does_not_abandon_a_revoke_that_is_still_running() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::RemoveServerCancelled);
    assert_eq!(w.view().server_leaving.as_deref(), Some(URL));
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    assert!(matches!(w.drain_commands()[0], Cmd::DeleteSecret { .. }));
    assert!(!w.view().servers[0].signed_in);
}

#[test]
fn a_revoke_answer_for_another_token_is_ignored() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 99,
        result: Ok(()),
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().server_leaving.as_deref(), Some(URL));
}

#[test]
fn signing_in_again_with_another_storage_deletes_the_old_secret() {
    let doc = format!(
        "{DOC}\n[servers.\"{URL}\"]\nusername = \"alice\"\ntoken_id = 7\ntoken_storage = \"file\"\n"
    );
    let mut w = SettingsWindow::new(&common::portable_roots(&doc), platform(true)).unwrap();
    sign_in(&mut w, "pw");
    w.drain_commands();
    signed_in_with(&mut w, 8, "new");
    let cmds = w.drain_commands();
    assert_eq!(
        cmds[0],
        Cmd::RevokeToken {
            url: URL.into(),
            token_id: 7,
            storage: TokenStorage::File,
            pin: None,
        }
    );
    assert!(matches!(
        cmds[1],
        Cmd::StoreSecret {
            storage: TokenStorage::Keychain,
            ..
        }
    ));
    assert_eq!(
        cmds[2],
        Cmd::DeleteSecret {
            url: URL.into(),
            storage: TokenStorage::File
        }
    );
}

#[test]
fn connection_results_are_accepted_only_while_testing_a_signed_in_server() {
    let info = ConnectionInfo {
        version: None,
        username: "alice".into(),
        is_admin: false,
    };
    let mut w = connected(true);
    w.send(Ev::ConnectionTested {
        url: URL.into(),
        result: Ok(info.clone()),
    });
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Untested);

    w.send(Ev::TestConnectionRequested { url: URL.into() });
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    w.drain_commands();
    w.send(Ev::ConnectionTested {
        url: URL.into(),
        result: Ok(info),
    });
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Untested);
}

#[test]
fn servers_show_and_old_tokens_are_revoked_even_when_a_database_is_invalid() {
    let doc = format!(
        "{DOC}\n[databases.bad]\ntransform = \"bogus\"\n\n[servers.\"{URL}\"]\nusername = \"alice\"\ntoken_id = 7\n"
    );
    let mut w = SettingsWindow::new(&common::portable_roots(&doc), platform(true)).unwrap();
    assert_eq!(servers_of(&w), [(URL.to_string(), true)]);
    sign_in(&mut w, "pw");
    w.drain_commands();
    signed_in_with(&mut w, 8, "new");
    assert!(matches!(
        w.drain_commands()[0],
        Cmd::RevokeToken { token_id: 7, .. }
    ));
}

#[test]
fn a_failed_secret_store_leaves_a_new_server_out_and_says_so() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "pw");
    signed_in(&mut w);
    w.drain_commands();
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    let view = w.view();
    assert!(view.servers.is_empty());
    assert_eq!(
        view.server_sign_in_error.map(|m| m.id),
        Some("settings-servers-error-store-secret")
    );
    let text = config_text(&w.drain_commands());
    assert!(Config::parse(&text).unwrap().servers().is_empty());
}

#[test]
fn a_failed_secret_store_signs_out_a_known_server() {
    let mut w = connected(true);
    sign_in(&mut w, "pw");
    signed_in_with(&mut w, 8, "l64_new");
    w.drain_commands();
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 8,
    });
    let view = w.view();
    assert_eq!(view.servers.len(), 1);
    assert!(!view.servers[0].signed_in);
    assert!(view.server_sign_in_error.is_some());
}

#[test]
fn a_secret_store_failure_nobody_waits_for_is_ignored() {
    let mut w = window(DOC);
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    assert_eq!(w.view().server_sign_in_error, None);
    assert!(w.drain_commands().is_empty());
    // a later operation makes an old failure stale
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    assert_eq!(w.view().server_sign_in_error, None);
    assert!(w.drain_commands().is_empty());
}

fn write_id(cmds: &[Cmd]) -> u64 {
    cmds.iter()
        .rev()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a config write")
}

#[test]
fn a_failed_write_shows_an_error_and_keeps_the_edit_for_another_try() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let write = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: write });
    let view = w.view();
    assert_eq!(
        view.config_write_error.map(|m| m.id),
        Some("settings-error-config-write-failed")
    );
    assert_eq!(view.databases[0].name, "movies", "the value stays");
    // leaving the field again, with the same text, tries again
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    let cmds = w.drain_commands();
    assert!(config_text(&cmds).contains("movies"));
    w.send(Ev::ConfigWritten {
        id: write_id(&cmds),
    });
    assert_eq!(w.view().config_write_error, None);
    assert_eq!(names(&w), ["movies", "docs"]);
}

#[test]
fn a_failed_write_after_signing_in_keeps_the_server_and_offers_a_retry() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "pw");
    signed_in(&mut w);
    let write = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: write });
    let v = w.view();
    assert!(
        v.servers[0].signed_in,
        "the token is stored, so the Server stays"
    );
    assert!(v.config_write_error.is_some());
    // the next save carries the Server too
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let text = config_text(&w.drain_commands());
    assert!(text.contains("token_id = 7"));
}

#[test]
fn a_failed_write_after_signing_out_keeps_the_server_signed_out() {
    let mut w = connected(true);
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let write = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: write });
    assert!(!w.view().servers[0].signed_in);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let text = config_text(&w.drain_commands());
    assert!(!text.contains("token_id"));
}

#[test]
fn a_failed_write_after_removing_keeps_the_server_removed() {
    let mut w = connected(true);
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let write = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: write });
    assert!(w.view().servers.is_empty());
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let text = config_text(&w.drain_commands());
    assert!(Config::parse(&text).unwrap().servers().is_empty());
}

#[test]
fn a_failed_write_after_signing_in_again_keeps_the_new_token() {
    let mut w = connected(true);
    sign_in(&mut w, "pw");
    signed_in_with(&mut w, 8, "l64_new");
    let write = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: write });
    assert!(w.view().servers[0].signed_in);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    assert!(config_text(&w.drain_commands()).contains("token_id = 8"));
}

#[test]
fn only_the_failure_of_the_latest_pending_write_is_acted_on() {
    // a rename, then a Server write that includes it
    let mut w = connected(true);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let first = write_id(&w.drain_commands());
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let second = write_id(&w.drain_commands());
    assert_ne!(first, second);
    w.send(Ev::ConfigWriteFailed { id: first });
    // the later write carries the renames too: nothing is taken back
    assert!(names(&w).contains(&"movies".to_string()));
    assert_eq!(w.view().config_write_error, None);
    w.send(Ev::ConfigWritten { id: second });
    assert_eq!(w.view().config_write_error, None);
}

#[test]
fn a_failure_of_an_unknown_write_is_ignored() {
    let mut w = window(DOC);
    w.send(Ev::ConfigWriteFailed { id: 999 });
    assert_eq!(w.view().config_write_error, None);
}

#[test]
fn button_enablement_comes_from_the_view_state() {
    let mut w = connected(true);
    let v = w.view();
    assert!(v.sign_in_enabled);
    assert!(
        v.servers[0].test_enabled && v.servers[0].sign_out_enabled && v.servers[0].remove_enabled
    );

    w.send(Ev::SignOutRequested { url: URL.into() });
    let v = w.view();
    assert!(!v.sign_in_enabled);
    let s = &v.servers[0];
    assert!(!s.test_enabled && !s.sign_out_enabled && !s.remove_enabled);

    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let v = w.view();
    assert!(v.sign_in_enabled);
    // signed out: nothing to test or sign out of, but it can be removed
    let s = &v.servers[0];
    assert!(!s.test_enabled && !s.sign_out_enabled && s.remove_enabled);
}

#[test]
fn removal_confirmation_and_sign_in_disable_the_buttons() {
    let mut w = connected(true);
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    assert!(!w.view().sign_in_enabled);
    assert!(!w.view().servers[0].remove_enabled);
    w.send(Ev::RemoveServerCancelled);
    sign_in_to(&mut w, "https://other.example", "pw");
    let v = w.view();
    assert!(!v.sign_in_enabled && !v.servers[0].sign_out_enabled && !v.servers[0].remove_enabled);
}

// ---- Config lifecycle: close, external edits, open in editor ----

/// DOC as hand-edited on disk: `future_key` has a new value.
fn edited_on_disk() -> String {
    pdoc().replace("future_key = \"kept\"", "future_key = \"changed\"")
}

#[test]
fn closing_a_clean_window_closes_it_at_once() {
    let mut w = window(DOC);
    w.send(Ev::CloseRequested);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

#[test]
fn save_on_closing_writes_what_is_valid_and_stays_open_for_what_is_not() {
    let mut w = window(DOC);
    let (media, docs) = (row(&w, "media"), row(&w, "docs"));
    type_name(&mut w, media, "movies");
    type_name(&mut w, docs, "bad name");
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    let text = config_text(&cmds);
    assert!(text.contains("[databases.movies]") && text.contains("[databases.docs]"));
    let Cmd::WriteConfig { id, .. } = &cmds[0] else {
        panic!()
    };
    w.send(Ev::ConfigWritten { id: *id });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().databases.iter().any(|d| d.error.is_some()));
}

#[test]
fn a_reload_while_clean_updates_the_view_silently() {
    let mut w = window(DOC);
    let docs = row(&w, "docs");
    let media = row(&w, "media");
    w.send(Ev::ConfigReloaded {
        text: pdoc().replace("databases.docs", "databases.notes"),
    });
    assert_eq!(names(&w), ["media", "notes"]);
    // a Database that kept its name keeps its row
    assert_eq!(row(&w, "media"), media);
    // renamed outside with the same Roots: the same row
    assert_eq!(row(&w, "notes"), docs);
    assert!(w.drain_commands().is_empty());

    // the new document is the one later saves edit
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    assert!(written(&mut w).contains("[databases.notes]"));
}

#[test]
fn a_reload_keeps_row_ids_of_unchanged_databases() {
    let mut w = window(DOC);
    let media = row(&w, "media");
    w.send(Ev::ConfigReloaded {
        text: edited_on_disk(),
    });
    assert_eq!(row(&w, "media"), media);
}

#[test]
fn a_reload_of_what_was_just_written_is_not_an_external_change() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let text = written(&mut w);
    let id = row(&w, "docs");
    type_name(&mut w, id, "notes");
    w.send(Ev::ConfigReloaded { text });
    assert_eq!(w.view().databases[1].name, "notes", "the typing stays");
    assert_eq!(w.view().databases[1].name_conflict, None);
}

#[test]
fn an_outside_change_leaves_what_is_typed_elsewhere_alone() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    type_name(&mut w, id, "movies");
    w.send(Ev::ConfigReloaded {
        text: edited_on_disk(),
    });
    let view = w.view();
    assert_eq!(view.databases[0].name, "movies");
    assert_eq!(view.databases[0].name_conflict, None);
    assert!(w.drain_commands().is_empty());
    // saving it writes the file's other change too
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    let text = written(&mut w);
    assert!(text.contains("[databases.movies]"));
    assert!(text.contains("future_key = \"changed\""));
}

/// The file renames `media` to `films` while `movies` is typed into its name.
fn name_in_conflict() -> (SettingsWindow, DatabaseRowId) {
    let mut w = window(DOC);
    let id = row(&w, "media");
    type_name(&mut w, id, "movies");
    w.send(Ev::ConfigReloaded {
        text: pdoc().replace("databases.media", "databases.films"),
    });
    (w, id)
}

#[test]
fn an_outside_change_to_the_field_being_edited_marks_it() {
    let (mut w, id) = name_in_conflict();
    let view = w.view();
    assert_eq!(view.databases[0].id, id, "the row stays");
    assert_eq!(view.databases[0].name, "movies");
    assert_eq!(view.databases[0].name_conflict.as_deref(), Some("films"));
    assert_eq!(view.databases[1].name_conflict, None);
    // leaving the field does not overwrite the file's value
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().databases[0].name_conflict.is_some());
}

#[test]
fn a_conflict_can_be_settled_with_the_files_value() {
    let (mut w, id) = name_in_conflict();
    w.send(Ev::FieldFileValueUsed {
        field: FieldId::DatabaseName(id),
    });
    let view = w.view();
    assert_eq!(view.databases[0].name, "films");
    assert_eq!(view.databases[0].name_conflict, None);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_conflict_can_be_settled_keeping_mine() {
    let (mut w, id) = name_in_conflict();
    w.send(Ev::FieldMineKept {
        field: FieldId::DatabaseName(id),
    });
    let text = written(&mut w);
    assert!(text.contains("[databases.movies]") && !text.contains("films"));
    let view = w.view();
    assert_eq!(view.databases[0].name, "movies");
    assert_eq!(view.databases[0].name_conflict, None);
}

#[test]
fn keeping_mine_that_is_invalid_writes_nothing_and_shows_the_error() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    type_name(&mut w, id, "bad name");
    w.send(Ev::ConfigReloaded {
        text: pdoc().replace("databases.media", "databases.films"),
    });
    w.send(Ev::FieldMineKept {
        field: FieldId::DatabaseName(id),
    });
    assert!(w.drain_commands().is_empty());
    let view = w.view();
    assert_eq!(view.databases[0].name, "bad name");
    assert!(view.databases[0].error.is_some());
}

#[test]
fn a_database_removed_outside_while_edited_is_dropped_with_its_edit() {
    let mut w = window(DOC);
    let id = row(&w, "docs");
    type_name(&mut w, id, "notes");
    let without_docs = pdoc().split("[databases.docs]").next().unwrap().to_string();
    w.send(Ev::ConfigReloaded { text: without_docs });
    assert_eq!(names(&w), ["media"]);
    assert!(w.drain_commands().is_empty());
    // a late commit of the gone field does nothing
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(id),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_reload_that_is_not_valid_toml_is_reported_and_changes_nothing() {
    let mut w = window(DOC);
    w.send(Ev::ConfigReloaded {
        text: "[databases".into(),
    });
    let view = w.view();
    assert_eq!(
        view.external_config_error.as_ref().unwrap().id,
        "settings-error-external-config-invalid"
    );
    assert_eq!(names(&w), ["media", "docs"]);
    // a good reload clears the report
    w.send(Ev::ConfigReloaded {
        text: edited_on_disk(),
    });
    assert_eq!(w.view().external_config_error, None);
}

#[test]
fn a_clean_reload_shows_the_servers_of_the_new_document() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "pw");
    signed_in(&mut w);
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigWritten { id });
    assert_eq!(w.view().servers.len(), 1);
    w.send(Ev::ConfigReloaded { text: pdoc() });
    assert!(w.view().servers.is_empty());
}

#[test]
fn opening_the_config_file_emits_the_editor_command_with_the_path() {
    let mut w = SettingsWindow::new(
        &pdoc(),
        Platform {
            config_path: Some("/home/me/.config/locate64/config.toml".into()),
            ..Platform::default()
        },
    )
    .unwrap();
    assert!(w.view().open_config_enabled);
    w.send(Ev::OpenConfigFileRequested);
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenInEditor {
            path: "/home/me/.config/locate64/config.toml".into()
        }]
    );
}

#[test]
fn without_a_config_path_there_is_nothing_to_open() {
    let mut w = window(DOC);
    assert!(!w.view().open_config_enabled);
    w.send(Ev::OpenConfigFileRequested);
    assert!(w.drain_commands().is_empty());
}

/// Two renames written, both still in flight; returns the model, text A and text B.
fn two_writes() -> (SettingsWindow, String, String) {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let a = written(&mut w);
    let id = row(&w, "docs");
    rename(&mut w, id, "notes");
    let b = written(&mut w);
    (w, a, b)
}

#[test]
fn the_echo_of_an_older_write_in_flight_is_not_an_external_change() {
    let (mut w, a, _) = two_writes();
    w.send(Ev::ConfigReloaded { text: a.clone() });
    assert_eq!(names(&w), ["movies", "notes"]);

    // while something else is typed
    let id = row(&w, "movies");
    type_name(&mut w, id, "films");
    w.send(Ev::ConfigReloaded { text: a });
    assert_eq!(names(&w), ["films", "notes"]);
    assert_eq!(w.view().databases[0].name_conflict, None);
}

#[test]
fn an_older_write_failing_after_a_newer_one_succeeded_loses_nothing() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let first = write_id(&w.drain_commands());
    let id = row(&w, "docs");
    rename(&mut w, id, "notes");
    let second = write_id(&w.drain_commands());
    w.send(Ev::ConfigWritten { id: second });
    w.send(Ev::ConfigWriteFailed { id: first });
    assert_eq!(names(&w), ["movies", "notes"]);
    assert_eq!(w.view().config_write_error, None);
}

#[test]
fn two_writes_failing_keep_both_edits_and_the_next_commit_writes_both() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let first = write_id(&w.drain_commands());
    let docs = row(&w, "docs");
    rename(&mut w, docs, "notes");
    let second = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: first });
    w.send(Ev::ConfigWriteFailed { id: second });
    assert_eq!(names(&w), ["movies", "notes"]);
    assert!(w.view().config_write_error.is_some());
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(docs),
    });
    let text = written(&mut w);
    assert!(text.contains("[databases.movies]") && text.contains("[databases.notes]"));
}

#[test]
fn the_first_write_failing_and_the_second_succeeding_is_not_an_error() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let first = write_id(&w.drain_commands());
    let docs = row(&w, "docs");
    rename(&mut w, docs, "notes");
    let second = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id: first });
    w.send(Ev::ConfigWritten { id: second });
    assert_eq!(w.view().config_write_error, None);
    assert_eq!(names(&w), ["movies", "notes"]);
}

#[test]
fn a_reload_makes_a_failing_write_in_flight_stop_restoring_its_snapshot() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigReloaded {
        text: edited_on_disk(),
    });
    w.send(Ev::ConfigWriteFailed { id });
    // the file's content is taken and the rename is put back on it, written
    // again; the old snapshot is not restored
    assert_eq!(names(&w), ["movies", "docs"]);
    let second = write_id(&w.drain_commands());
    w.send(Ev::ConfigWritten { id: second });
    assert_eq!(names(&w), ["movies", "docs"]);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_reload_keeps_a_config_write_error_for_the_retry() {
    let mut w = with_keychain(true);
    sign_in(&mut w, "pw");
    signed_in(&mut w);
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id });
    assert!(w.view().config_write_error.is_some());
    w.send(Ev::ConfigReloaded {
        text: edited_on_disk(),
    });
    assert!(w.view().config_write_error.is_some());
}

#[test]
fn opening_the_local_data_directory_emits_the_open_folder_command_with_the_path() {
    let mut w = SettingsWindow::new(
        &pdoc(),
        Platform {
            local_data_dir: Some("/home/me/.local/share/locate64".into()),
            ..Platform::default()
        },
    )
    .unwrap();
    assert_eq!(
        w.view().local_data_dir,
        Some("/home/me/.local/share/locate64".into())
    );
    w.send(Ev::OpenLocalDataDirRequested);
    assert_eq!(
        w.drain_commands(),
        [Cmd::OpenFolder {
            path: "/home/me/.local/share/locate64".into()
        }]
    );
}

#[test]
fn without_a_local_data_directory_there_is_nothing_to_open() {
    let mut w = window(DOC);
    assert_eq!(w.view().local_data_dir, None);
    w.send(Ev::OpenLocalDataDirRequested);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_database_removed_before_it_was_answered_does_not_come_back_after_a_reload_and_a_failure() {
    let mut w = window(DOC);
    w.send(Ev::AddDatabase);
    let added = w.view().databases.last().unwrap().clone();
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(added.id),
        path: common::root("/added"),
    });
    let adding = write_id(&w.drain_commands());
    w.send(Ev::RemoveDatabaseRequested { database: added.id });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let removing = write_id(&w.drain_commands());
    w.send(Ev::GlobalExcludeAdded {
        pattern: "**/one".into(),
    });
    let third = write_id(&w.drain_commands());
    // the file changes outside: one write carries everything again
    let outside = pdoc().replace("\"kept\"", "\"changed\"");
    w.send(Ev::ConfigReloaded {
        text: outside.clone(),
    });
    let fourth = write_id(&w.drain_commands());
    for id in [adding, removing, third] {
        w.send(Ev::ConfigWriteRefused {
            id,
            current: outside.clone(),
        });
    }
    w.send(Ev::ConfigWriteFailed { id: fourth });
    assert_eq!(names(&w), ["media", "docs"]);
    w.drain_commands();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "**/two".into(),
    });
    let cmds = w.drain_commands();
    assert!(
        !config_text(&cmds).contains("[databases.database]"),
        "{cmds:?}"
    );
}

#[test]
fn a_late_refusal_of_a_write_a_reload_replaced_does_not_turn_the_view_back() {
    let (mut w, _, b) = two_writes();
    // the watcher reports a newer file that has both renames: nothing is left
    // to write
    let newer = b.replace("\"kept\"", "\"newer\"");
    w.send(Ev::ConfigReloaded {
        text: newer.clone(),
    });
    assert!(w.drain_commands().is_empty());
    // what the host found when it refused the first one is older than that
    let older = pdoc().replace("\"kept\"", "\"older\"");
    w.send(Ev::ConfigWriteRefused {
        id: 1,
        current: older.clone(),
    });
    w.send(Ev::ConfigWriteRefused {
        id: 2,
        current: older,
    });
    assert_eq!(names(&w), ["movies", "notes"]);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn globs_added_while_writes_are_in_flight_are_not_taken_for_the_ones_they_stand_beside() {
    let mut w = window(
        "[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\nexclude = [\"**/g2\", \"**/g3\"]\n",
    );
    let root = w.view().databases[0].roots[0].id;
    let globs = |w: &SettingsWindow| -> Vec<String> {
        w.view().databases[0].roots[0]
            .exclude
            .iter()
            .map(|g| g.glob.clone())
            .collect()
    };
    w.send(Ev::ExcludeRemoved { root, index: 1 });
    w.send(Ev::ExcludeAdded {
        root,
        glob: "**/a21".into(),
    });
    let file = config_text(&w.drain_commands());
    w.send(Ev::ExcludeAdded {
        root,
        glob: "**/a22".into(),
    });
    w.send(Ev::ExcludeRemoved { root, index: 0 });
    w.drain_commands();
    // the file has what an older write made, and a change from outside
    w.send(Ev::ConfigReloaded {
        text: format!("outside = 1\n{file}"),
    });
    assert_eq!(globs(&w), ["**/a21", "**/a22"]);
}

#[test]
fn an_index_is_still_deleted_when_the_write_carrying_the_deletion_fails_after_the_file_lost_the_database()
 {
    let mut w = window(DOC);
    let remove = |w: &mut SettingsWindow, name: &str| {
        let database = row(w, name);
        w.send(Ev::RemoveDatabaseRequested { database });
        w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
        write_id(&w.drain_commands())
    };
    let first = remove(&mut w, "media");
    let second = remove(&mut w, "docs");
    // the file has lost the first one, and has a change from outside
    let without_media = {
        let doc = pdoc();
        let from = doc.find("# the media disk").unwrap();
        let to = doc.find("[databases.docs]").unwrap();
        format!("outside = 1\n{}{}", &doc[..from], &doc[to..])
    };
    w.send(Ev::ConfigReloaded {
        text: without_media.clone(),
    });
    let third = write_id(&w.drain_commands());
    for id in [first, second] {
        w.send(Ev::ConfigWriteRefused {
            id,
            current: without_media.clone(),
        });
    }
    w.send(Ev::ConfigWriteFailed { id: third });
    let deleted: Vec<String> = w
        .drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::DeleteIndex { database } => Some(database),
            _ => None,
        })
        .collect();
    assert_eq!(deleted, ["media"]);
    // the removal that did not happen is taken back, the other is not
    assert_eq!(names(&w), ["docs"]);
}

#[test]
fn discarding_a_refused_published_path_leaves_the_default_following_the_scan_path() {
    let mut w = window(
        "[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/r8\"\n\n[[databases.media.roots]]\nscan_path = \"/r12\"\n",
    );
    let second = w.view().databases[0].roots[1].id;
    let commit = |w: &mut SettingsWindow, field: FieldId, value: String| {
        w.send(Ev::FieldEdited {
            field: field.clone(),
            value,
        });
        w.send(Ev::FieldCommitted { field });
    };
    commit(&mut w, FieldId::PublishedPath(second), common::root("/r8/"));
    assert!(w.drain_commands().is_empty(), "refused as a duplicate");
    commit(&mut w, FieldId::ScanPath(second), common::root("/r6"));
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigWritten { id });
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    let root = w.view().databases[0].roots[1].clone();
    assert!(root.published_is_default);
    assert_eq!(root.published_path, root.scan_path);
}

/// The file holding what our own write put there is no conflict with what is
/// typed past it; what someone else put there is one.
#[test]
fn a_glob_typed_on_past_our_own_write_stays_one_row() {
    for (theirs, conflict) in [("**/g", None), ("**/h", Some("**/h"))] {
        let mut w = window(
            "[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\nexclude = [\"**/a\"]\n",
        );
        let root = w.view().databases[0].roots[0].id;
        let field = FieldId::Exclude(root, 0);
        w.send(Ev::FieldEdited {
            field: field.clone(),
            value: "**/g".into(),
        });
        w.send(Ev::FieldCommitted {
            field: field.clone(),
        });
        let file = config_text(&w.drain_commands());
        w.send(Ev::FieldEdited {
            field,
            value: "**/gt".into(),
        });
        w.send(Ev::ConfigReloaded {
            text: format!("outside = 1\n{}", file.replace("**/g", theirs)),
        });
        let globs = w.view().databases[0].roots[0].exclude.clone();
        let shown: Vec<&str> = globs.iter().map(|g| g.glob.as_str()).collect();
        assert_eq!(shown, ["**/gt"]);
        assert_eq!(globs[0].conflict.as_deref(), conflict);
    }
}

#[test]
fn no_index_is_deleted_for_a_database_an_older_write_put_into_the_file_after_a_reload() {
    let mut w = window(DOC);
    let media = row(&w, "media");
    rename(&mut w, media, "movies");
    let mut ids = vec![write_id(&w.drain_commands())];
    let outside = format!("outside = 1\n{}", pdoc());
    let reload = |w: &mut SettingsWindow| {
        w.send(Ev::ConfigReloaded {
            text: outside.clone(),
        });
        w.drain_commands()
    };
    // the rename, planned again on the file's text
    let cmds = reload(&mut w);
    ids.push(write_id(&cmds));
    let renamed = config_text(&cmds);
    // enough writes for that text to be forgotten as one of ours
    for i in 0..9 {
        w.send(Ev::GlobalExcludeAdded {
            pattern: format!("**/p{i}"),
        });
        ids.push(write_id(&w.drain_commands()));
    }
    let database = row(&w, "movies");
    w.send(Ev::RemoveDatabaseRequested { database });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    ids.push(write_id(&w.drain_commands()));
    ids.push(write_id(&reload(&mut w)));
    let last = ids.pop().unwrap();
    for (n, id) in ids.into_iter().enumerate() {
        w.send(match n {
            1 => Ev::ConfigWritten { id },
            0 => Ev::ConfigWriteRefused {
                id,
                current: outside.clone(),
            },
            _ => Ev::ConfigWriteRefused {
                id,
                current: renamed.clone(),
            },
        });
    }
    w.send(Ev::ConfigWriteFailed { id: last });
    let cmds = w.drain_commands();
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::DeleteIndex { .. })),
        "{cmds:?}"
    );
}

/// Gets the window to plan its last write on a text the file has moved on
/// from: the watcher reports the file again after it has been forgotten as one
/// of ours, and only then does the host run an earlier write planned on it
/// (which holds what `before` did). `undo` takes that back, the last write
/// fails, and the next save writes. Returns that write and the file.
fn retry_of_a_failed_undo(
    w: &mut SettingsWindow,
    before: impl FnOnce(&mut SettingsWindow),
    undo: impl FnOnce(&mut SettingsWindow),
) -> (Vec<Cmd>, String) {
    retry_of_a_failed_undo_meanwhile(w, before, undo, Meanwhile::default())
}

/// What else happens in [`retry_of_a_failed_undo_meanwhile`].
#[derive(Default)]
struct Meanwhile {
    /// None of the writes lands: the older ones are all refused, and the one
    /// that fails is planned on a later edit of the file that holds their
    /// changes, not on the older one.
    nothing_lands: bool,
    /// What the file is by the time the host answers the older writes.
    outside: Option<fn(&str) -> String>,
    /// Between the failed write and the next save.
    after_failure: Option<fn(&mut SettingsWindow)>,
}

fn retry_of_a_failed_undo_meanwhile(
    w: &mut SettingsWindow,
    before: impl FnOnce(&mut SettingsWindow),
    undo: impl FnOnce(&mut SettingsWindow),
    meanwhile: Meanwhile,
) -> (Vec<Cmd>, String) {
    let file = format!("outside = 1\n{}", pdoc());
    let reload = |w: &mut SettingsWindow| {
        w.send(Ev::ConfigReloaded { text: file.clone() });
        w.drain_commands()
    };
    before(w);
    let first = write_id(&w.drain_commands());
    // planned on the file's text: the host will run it, late
    let cmds = reload(w);
    let (second, landed) = (write_id(&cmds), config_text(&cmds));
    let mut ids = Vec::new();
    for i in 0..8 {
        w.send(Ev::GlobalExcludeAdded {
            pattern: format!("**/p{i}"),
        });
        ids.push(write_id(&w.drain_commands()));
    }
    undo(w);
    ids.push(write_id(&w.drain_commands()));
    let landed = if meanwhile.nothing_lands {
        let edited = format!("newer = 2\n{landed}");
        w.send(Ev::ConfigReloaded {
            text: edited.clone(),
        });
        ids.push(write_id(&w.drain_commands()));
        edited
    } else {
        ids.push(write_id(&reload(w)));
        landed
    };
    let last = ids.pop().unwrap();
    w.send(Ev::ConfigWriteRefused {
        id: first,
        current: file.clone(),
    });
    let landed = meanwhile
        .outside
        .map_or(landed.clone(), |edit| edit(&landed));
    if meanwhile.nothing_lands {
        ids.insert(0, second);
    } else {
        w.send(Ev::ConfigWritten { id: second });
    }
    for id in ids {
        w.send(Ev::ConfigWriteRefused {
            id,
            current: landed.clone(),
        });
    }
    w.send(Ev::ConfigWriteFailed { id: last });
    if let Some(then) = meanwhile.after_failure {
        then(w);
    }
    w.drain_commands();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "**/next".into(),
    });
    let cmds = w.drain_commands();
    let id = write_id(&cmds);
    // the host refuses it: it was not planned on the file
    w.send(Ev::ConfigWriteRefused {
        id,
        current: landed.clone(),
    });
    (w.drain_commands(), landed)
}

#[test]
fn a_removed_global_exclusion_is_not_lost_when_the_write_removing_it_fails() {
    let mut w = window(DOC);
    let (cmds, file) = retry_of_a_failed_undo(
        &mut w,
        |w| {
            w.send(Ev::GlobalExcludeAdded {
                pattern: "**/gx".into(),
            })
        },
        |w| {
            let at = w.view().global_exclusions.patterns;
            let index = at.iter().position(|p| p == "**/gx").unwrap();
            w.send(Ev::GlobalExcludeRemoved { index });
        },
    );
    assert!(file.contains("**/gx"));
    let text = config_text(&cmds);
    assert!(!text.contains("**/gx"), "{text}");
    assert!(text.contains("**/next"), "{text}");
}

#[test]
fn a_sign_out_is_not_lost_when_the_write_carrying_it_fails() {
    let mut w = window(DOC);
    let (cmds, file) = retry_of_a_failed_undo(
        &mut w,
        |w| {
            sign_in(w, "pw");
            signed_in(w);
        },
        |w| {
            let url = w.view().servers[0].url.clone();
            w.send(Ev::SignOutRequested { url: url.clone() });
            w.send(Ev::TokenRevoked {
                url,
                token_id: 7,
                result: Ok(()),
            });
        },
    );
    assert!(file.contains("token_id"));
    let text = config_text(&cmds);
    assert!(!text.contains("token_id"), "{text}");
}

#[test]
fn a_typed_glob_is_written_though_the_preset_added_the_same_one_meanwhile() {
    let mut w = window(
        "[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\nexclude = [\"**/a\"]\n",
    );
    let root = w.view().databases[0].roots[0].id;
    let field = FieldId::Exclude(root, 0);
    w.send(Ev::FieldEdited {
        field: field.clone(),
        value: "**/.git".into(),
    });
    w.send(Ev::ExcludePresetAdded {
        root,
        preset: ExcludePreset::Git,
    });
    w.drain_commands();
    w.send(Ev::FieldCommitted { field });
    // both are what the user asked for
    let text = config_text(&w.drain_commands());
    assert!(
        text.contains(r#"exclude = ["**/.git", "**/.git"]"#),
        "{text}"
    );
}

/// Fails the writes `edit` makes, one after the other has been made.
fn fail_all_writes(w: &mut SettingsWindow, edit: impl FnOnce(&mut SettingsWindow)) {
    edit(w);
    let ids: Vec<u64> = w
        .drain_commands()
        .iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert!(!ids.is_empty());
    for id in ids {
        w.send(Ev::ConfigWriteFailed { id });
    }
}

/// The host refuses the write just made: the file has `current`. Returns what
/// is written instead.
fn refused_with(w: &mut SettingsWindow, current: &str) -> String {
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteRefused {
        id,
        current: current.into(),
    });
    config_text(&w.drain_commands())
}

fn patterns(text: &str) -> Vec<String> {
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    let list = doc["exclude"].as_array().unwrap();
    list.iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

fn remove_global(w: &mut SettingsWindow, pattern: &str) {
    let at = w.view().global_exclusions.patterns;
    let index = at.iter().position(|p| p == pattern).unwrap();
    w.send(Ev::GlobalExcludeRemoved { index });
}

fn add_global(w: &mut SettingsWindow, pattern: &str) {
    w.send(Ev::GlobalExcludeAdded {
        pattern: pattern.into(),
    });
}

#[test]
fn a_limit_set_outside_stays_after_our_changes_of_it_failed_and_undid_each_other() {
    let mut w = window("[history]\nlimit = 10\n");
    fail_all_writes(&mut w, |w| {
        for limit in ["20", "10"] {
            w.send(Ev::HistoryLimitEdited(limit.into()));
            w.send(Ev::HistoryLimitCommitted);
        }
    });
    add_global(&mut w, "**/next");
    let text = refused_with(&mut w, "[history]\nlimit = 30\n");
    assert!(text.contains("limit = 30"), "{text}");
}

#[test]
fn a_pattern_removed_outside_stays_removed_after_our_failed_removal_and_re_adding() {
    let mut w = window("exclude = [\"**/a\", \"**/b\"]\n");
    fail_all_writes(&mut w, |w| {
        remove_global(w, "**/b");
        add_global(w, "**/b");
    });
    add_global(&mut w, "**/next");
    let text = refused_with(&mut w, "exclude = [\"**/a\"]\n");
    assert_eq!(patterns(&text), ["**/a", "**/next"]);
}

#[test]
fn an_order_set_outside_stays_after_a_failed_add_is_taken_back() {
    let reordered = "exclude = [\"**/b\", \"**/a\"]\n";
    for reported_late in [false, true] {
        let mut w = window("exclude = [\"**/a\", \"**/b\"]\n");
        fail_all_writes(&mut w, |w| add_global(w, "**/x"));
        remove_global(&mut w, "**/x");
        let text = if reported_late {
            let id = write_id(&w.drain_commands());
            w.send(Ev::ConfigReloaded {
                text: reordered.into(),
            });
            let cmds = w.drain_commands();
            w.send(Ev::ConfigWriteRefused {
                id,
                current: reordered.into(),
            });
            // nothing of ours differs from the file: there may be no write
            cmds.iter()
                .find_map(|c| match c {
                    Cmd::WriteConfig { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| reordered.into())
        } else {
            refused_with(&mut w, reordered)
        };
        assert_eq!(patterns(&text), ["**/b", "**/a"], "late: {reported_late}");
    }
}

/// Makes `edit` on [a, b, c], then the watcher reports [c, b, a] before the
/// write is answered. Returns the patterns of the write planned again.
fn patterns_reordered_outside(edit: impl FnOnce(&mut SettingsWindow)) -> Vec<String> {
    let mut w = window("exclude = [\"**/a\", \"**/b\", \"**/c\"]\n");
    edit(&mut w);
    w.drain_commands();
    w.send(Ev::ConfigReloaded {
        text: "exclude = [\"**/c\", \"**/b\", \"**/a\"]\n".into(),
    });
    patterns(&config_text(&w.drain_commands()))
}

#[test]
fn an_added_pattern_on_its_way_keeps_an_order_set_outside() {
    assert_eq!(
        patterns_reordered_outside(|w| add_global(w, "**/d")),
        ["**/c", "**/b", "**/a", "**/d"]
    );
}

#[test]
fn a_removed_pattern_on_its_way_keeps_an_order_set_outside() {
    assert_eq!(
        patterns_reordered_outside(|w| remove_global(w, "**/b")),
        ["**/c", "**/a"]
    );
}

#[test]
fn a_removal_still_owed_is_kept_while_the_file_cannot_be_read() {
    let mut w = window(DOC);
    let (cmds, file) = retry_of_a_failed_undo_meanwhile(
        &mut w,
        |w| add_global(w, "**/gx"),
        |w| remove_global(w, "**/gx"),
        Meanwhile {
            after_failure: Some(|w| {
                w.send(Ev::ConfigReloaded {
                    text: "[not toml\n".into(),
                });
                add_global(w, "**/unreadable");
            }),
            ..Meanwhile::default()
        },
    );
    assert!(file.contains("**/gx"));
    let text = config_text(&cmds);
    assert!(!text.contains("**/gx"), "{text}");
}

#[test]
fn a_value_set_outside_is_not_overwritten_by_an_older_write_of_ours() {
    let mut w = window(DOC);
    let (cmds, file) = retry_of_a_failed_undo_meanwhile(
        &mut w,
        |w| w.send(Ev::ThemeChosen(Theme::Dark)),
        |w| add_global(w, "**/x"),
        Meanwhile {
            nothing_lands: true,
            outside: Some(|landed| landed.replace("theme = \"dark\"", "theme = \"light\"")),
            ..Meanwhile::default()
        },
    );
    assert!(file.contains("theme = \"light\""), "{file}");
    let text = config_text(&cmds);
    assert!(text.contains("theme = \"light\""), "{text}");
}

#[test]
fn a_removed_last_key_of_a_table_leaves_no_empty_header() {
    let mut w = window(DOC);
    let (cmds, file) = retry_of_a_failed_undo(
        &mut w,
        |w| w.send(Ev::LanguageChosen(Some(Language::De))),
        |w| w.send(Ev::LanguageChosen(None)),
    );
    assert!(file.contains("language"), "{file}");
    let text = config_text(&cmds);
    assert!(!text.contains("language"), "{text}");
    assert!(!text.contains("[appearance]"), "{text}");
}

#[test]
fn a_refusal_with_exactly_our_text_clears_the_unreadable_file_error() {
    let mut w = window(DOC);
    add_global(&mut w, "**/gx");
    let cmds = w.drain_commands();
    let (id, ours) = (write_id(&cmds), config_text(&cmds));
    w.send(Ev::ConfigReloaded {
        text: "[not toml\n".into(),
    });
    assert!(w.view().external_config_error.is_some());
    w.send(Ev::ConfigWriteRefused { id, current: ours });
    assert_eq!(w.view().external_config_error, None);
}
