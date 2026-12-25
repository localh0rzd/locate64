//! The Settings host: executes the settings model's commands against a
//! scripted fake Server and an in-memory keychain.

use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AdminAction, AdminFailure,
    AdminOutcome, ConnectionFailure, ConnectionInfo, DatabasePreview, GuestAccessAction,
    ListedRule, ListedUser, ManagedBy, ManagedUser, PickTarget, Platform, PreviewAccess,
    PreviewAllow, RevokeFailure, RuleSpec, Secret, ServerDatabase, ServerDatabaseAction,
    ServerDatabaseSpec, ServerDatabaseStatus, ServerFieldProblem, ServerInfo, ServerPathProblem,
    ServerRemapSuggestion, ServerRootSpec, ServerUpdateOutcome, ServerUpdateRecord,
    ServerUpdateState, ServerUpdateTrigger, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, SignInFailure,
};
use locate64_core::{Fingerprint, TokenStorage};
use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::secrets::{Keychain, SecretStore};
use locate64_gui::server::TransportError;
use locate64_gui::server::{Method, Request, Response, TokenStore, Transport};
use locate64_gui::settings::{FolderDialog, SettingsHost};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const URL: &str = "http://srv.test";

type Script = Vec<(Method, String, Result<Response, TransportError>)>;

#[derive(Clone, Default)]
struct FakeServer {
    script: Arc<Mutex<Script>>,
    seen: Arc<Mutex<Vec<Request>>>,
    /// Sees each request first; an answer it gives replaces the script's.
    hook: Arc<Mutex<Option<Hook>>>,
}

type Answer = Option<Result<Response, TransportError>>;
type Hook = Box<dyn FnMut(&Request) -> Answer + Send>;

impl FakeServer {
    fn reply(&self, method: Method, path: &str, status: u16, body: Value) -> &Self {
        self.script.lock().unwrap().push((
            method,
            path.into(),
            Ok(Response {
                status,
                body,
                cookie: None,
                retry_after: None,
            }),
        ));
        self
    }
    fn session(&self, cookie: &str) -> &Self {
        self.script.lock().unwrap().push((
            Method::Post,
            "/api/v1/session".into(),
            Ok(Response {
                status: 200,
                body: json!({"username": "ann"}),
                cookie: Some(cookie.into()),
                retry_after: None,
            }),
        ));
        self
    }
    fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for FakeServer {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        self.seen.lock().unwrap().push(request.clone());
        if let Some(hook) = self.hook.lock().unwrap().as_mut()
            && let Some(answer) = hook(request)
        {
            return answer;
        }
        let path = request.url.strip_prefix(URL).unwrap_or(&request.url);
        self.script
            .lock()
            .unwrap()
            .iter()
            .find(|(m, p, _)| *m == request.method && p == path)
            .map(|(_, _, r)| r.clone())
            .unwrap_or(Err("connection refused".into()))
    }
}

#[derive(Clone, Default)]
struct MemoryKeychain(Arc<Mutex<HashMap<String, String>>>);

impl Keychain for MemoryKeychain {
    fn get(&self, url: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(url).cloned())
    }
    fn set(&self, url: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(url.into(), secret.into());
        Ok(())
    }
    fn delete(&self, url: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(url);
        Ok(())
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    server: FakeServer,
    keychain: MemoryKeychain,
    host: SettingsHost,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let server = FakeServer::default();
    let keychain = MemoryKeychain::default();
    let secrets = SecretStore::new(dir.path().into(), Some(Box::new(keychain.clone())));
    let host = SettingsHost::new(
        Box::new(server.clone()),
        Arc::new(secrets),
        dir.path().join("config.toml"),
    );
    Fixture {
        dir,
        server,
        keychain,
        host,
    }
}

fn sign_in_cmd() -> Cmd {
    Cmd::SignIn {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("hunter2"),
        token_name: "locate64".into(),
        pin: None,
    }
}

fn signed_in_fixture() -> Fixture {
    let f = fixture();
    f.keychain.set(URL, "l64_tok").unwrap();
    f
}

#[test]
fn sign_in_exchanges_the_password_for_a_token_and_ends_the_session() {
    let f = fixture();
    f.server.session("l64_session=abc");
    f.server.reply(
        Method::Post,
        "/api/v1/tokens",
        201,
        json!({"id": 5, "name": "locate64", "token": "l64_new"}),
    );
    f.server
        .reply(Method::Delete, "/api/v1/session", 204, Value::Null);

    let events = f.host.execute(sign_in_cmd());

    assert_eq!(
        events,
        vec![Ev::SignInSucceeded {
            url: URL.into(),
            username: "ann".into(),
            token_id: 5,
            token: Secret::new("l64_new"),
        }]
    );
    let seen = f.server.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!(
        seen[0].body,
        Some(json!({"username": "ann", "password": "hunter2"}))
    );
    assert_eq!(seen[0].token, "");
    assert_eq!(seen[1].url, "http://srv.test/api/v1/tokens");
    assert_eq!(seen[1].body, Some(json!({"name": "locate64"})));
    assert_eq!(seen[1].cookie.as_deref(), Some("l64_session=abc"));
    assert!(
        seen[1]
            .headers
            .iter()
            .any(|(n, v)| n == "X-Locate64-Csrf" && !v.is_empty())
    );
    assert_eq!(seen[2].method, Method::Delete);
    assert_eq!(seen[2].cookie.as_deref(), Some("l64_session=abc"));
    assert!(seen[2].headers.iter().any(|(n, _)| n == "X-Locate64-Csrf"));
}

fn failure_of(f: &Fixture) -> SignInFailure {
    match f.host.execute(sign_in_cmd()).as_slice() {
        [Ev::SignInFailed { reason }] => reason.clone(),
        other => panic!("expected one failure, got {other:?}"),
    }
}

#[test]
fn sign_in_failures_are_told_apart() {
    let f = fixture();
    assert_eq!(failure_of(&f), SignInFailure::Unreachable);

    let f = fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/session",
        401,
        json!({"code": "invalid_credentials"}),
    );
    assert_eq!(failure_of(&f), SignInFailure::InvalidCredentials);

    let f = fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/session",
        429,
        json!({"code": "too_many_attempts", "args": {"retry_after": 30}}),
    );
    assert_eq!(
        failure_of(&f),
        SignInFailure::TooManyAttempts { retry_after: 30 }
    );

    let f = fixture();
    f.server
        .reply(Method::Post, "/api/v1/session", 500, Value::Null);
    assert_eq!(failure_of(&f), SignInFailure::ServerError);

    // the token could not be created
    let f = fixture();
    f.server.session("l64_session=abc");
    f.server
        .reply(Method::Post, "/api/v1/tokens", 500, Value::Null);
    f.server
        .reply(Method::Delete, "/api/v1/session", 204, Value::Null);
    assert_eq!(failure_of(&f), SignInFailure::ServerError);
    // and the session was still ended
    assert_eq!(f.server.seen().last().unwrap().method, Method::Delete);
}

#[test]
fn secrets_go_to_the_keychain_or_a_private_file() {
    let f = fixture();
    f.host.execute(Cmd::StoreSecret {
        url: URL.into(),
        token_id: 1,
        secret: Secret::new("k"),
        storage: TokenStorage::Keychain,
    });
    f.host.execute(Cmd::StoreSecret {
        url: URL.into(),
        token_id: 2,
        secret: Secret::new("f"),
        storage: TokenStorage::File,
    });
    assert_eq!(f.keychain.get(URL).unwrap().as_deref(), Some("k"));
    let file = locate64_core::token_file_path(f.dir.path(), URL);
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "f");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    f.host.execute(Cmd::DeleteSecret {
        url: URL.into(),
        storage: TokenStorage::Keychain,
    });
    f.host.execute(Cmd::DeleteSecret {
        url: URL.into(),
        storage: TokenStorage::File,
    });
    assert_eq!(f.keychain.get(URL).unwrap(), None);
    assert!(!file.exists());
}

#[test]
fn the_token_store_reads_keychain_and_file_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let keychain = MemoryKeychain::default();
    keychain.set(URL, "from-keychain").unwrap();
    let store = SecretStore::new(dir.path().into(), Some(Box::new(keychain)));
    assert_eq!(
        store.token(URL, TokenStorage::Keychain).as_deref(),
        Some("from-keychain")
    );
    assert_eq!(store.token(URL, TokenStorage::File), None);

    let no_keychain = SecretStore::new(dir.path().into(), None);
    assert_eq!(no_keychain.token(URL, TokenStorage::Keychain), None);
}

fn tested(f: &Fixture) -> Result<ConnectionInfo, ConnectionFailure> {
    match f
        .host
        .execute(Cmd::TestConnection {
            url: URL.into(),
            storage: TokenStorage::Keychain,
            pin: None,
        })
        .as_slice()
    {
        [Ev::ConnectionTested { url, result }] => {
            assert_eq!(url, URL);
            result.clone()
        }
        other => panic!("expected one answer, got {other:?}"),
    }
}

#[test]
fn a_connection_test_reports_version_and_user() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/version",
        200,
        json!({"version": "1.2.3"}),
    );
    f.server.reply(
        Method::Get,
        "/api/v1/user",
        200,
        json!({"username": "ann", "is_admin": false}),
    );
    assert_eq!(
        tested(&f),
        Ok(ConnectionInfo {
            version: Some("1.2.3".into()),
            username: "ann".into(),
            is_admin: false
        })
    );
    assert_eq!(f.server.seen()[1].token, "l64_tok");
}

#[test]
fn a_connection_test_copes_with_old_servers_and_failures() {
    // no /api/v1/version: the version is unknown
    let f = signed_in_fixture();
    f.server
        .reply(Method::Get, "/api/v1/version", 404, Value::Null);
    f.server
        .reply(Method::Get, "/api/v1/user", 200, json!({"username": "ann"}));
    assert_eq!(tested(&f).unwrap().version, None);

    // rejected token
    let f = signed_in_fixture();
    f.server
        .reply(Method::Get, "/api/v1/version", 200, json!({"version": "1"}));
    f.server
        .reply(Method::Get, "/api/v1/user", 401, Value::Null);
    assert_eq!(tested(&f), Err(ConnectionFailure::Unauthorized));

    // missing token
    let f = fixture();
    f.server
        .reply(Method::Get, "/api/v1/version", 200, json!({"version": "1"}));
    assert_eq!(tested(&f), Err(ConnectionFailure::Unauthorized));

    // down
    let f = signed_in_fixture();
    assert_eq!(tested(&f), Err(ConnectionFailure::Unreachable));
}

fn revoked(f: &Fixture) -> Result<(), RevokeFailure> {
    match f
        .host
        .execute(Cmd::RevokeToken {
            url: URL.into(),
            token_id: 5,
            storage: TokenStorage::Keychain,
            pin: None,
        })
        .as_slice()
    {
        [
            Ev::TokenRevoked {
                url,
                token_id,
                result,
            },
        ] => {
            assert_eq!((url.as_str(), *token_id), (URL, 5));
            result.clone()
        }
        other => panic!("expected one answer, got {other:?}"),
    }
}

#[test]
fn revoking_a_token_treats_not_found_as_done() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Delete, "/api/v1/tokens/5", 204, Value::Null);
    assert_eq!(revoked(&f), Ok(()));
    assert_eq!(f.server.seen()[0].token, "l64_tok");

    let f = signed_in_fixture();
    f.server
        .reply(Method::Delete, "/api/v1/tokens/5", 404, Value::Null);
    assert_eq!(revoked(&f), Ok(()));

    let f = signed_in_fixture();
    f.server
        .reply(Method::Delete, "/api/v1/tokens/5", 500, Value::Null);
    assert_eq!(revoked(&f), Err(RevokeFailure::ServerError));

    let f = signed_in_fixture();
    assert_eq!(revoked(&f), Err(RevokeFailure::Unreachable));

    // nothing stored to authenticate with: still answered
    let f = fixture();
    assert_eq!(revoked(&f), Err(RevokeFailure::ServerError));
}

/// The config file's text now (empty when there is none).
fn current_config(f: &Fixture) -> String {
    std::fs::read_to_string(f.dir.path().join("config.toml")).unwrap_or_default()
}

/// A `WriteConfig` planned on what the file holds now.
fn write_over(f: &Fixture, id: u64, text: &str) -> Vec<Ev> {
    f.host.execute(Cmd::WriteConfig {
        id,
        base: current_config(f),
        text: text.into(),
    })
}

#[test]
fn a_write_planned_on_older_text_is_refused_with_the_files_text() {
    let f = fixture();
    let path = f.dir.path().join("config.toml");
    write_over(&f, 1, "a = 1\n");
    std::fs::write(&path, "a = 1\nhand = 2\n").unwrap();
    assert_eq!(
        f.host.execute(Cmd::WriteConfig {
            id: 2,
            base: "a = 1\n".into(),
            text: "a = 3\n".into(),
        }),
        vec![Ev::ConfigWriteRefused {
            id: 2,
            current: "a = 1\nhand = 2\n".into()
        }]
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a = 1\nhand = 2\n");
}

#[test]
fn a_write_planned_on_a_file_that_is_gone_fails_instead_of_being_refused_with_nothing() {
    let f = fixture();
    let path = f.dir.path().join("config.toml");
    write_over(&f, 1, "a = 1\n");
    // an editor replacing the file in two steps: it is missing for a moment
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        f.host.execute(Cmd::WriteConfig {
            id: 2,
            base: "a = 1\n".into(),
            text: "a = 3\n".into(),
        }),
        vec![Ev::ConfigWriteFailed { id: 2 }]
    );
    assert!(!path.exists());
}

#[test]
fn the_first_write_without_a_config_file_has_the_empty_base() {
    let f = fixture();
    assert_eq!(
        f.host.execute(Cmd::WriteConfig {
            id: 1,
            base: String::new(),
            text: "a = 1\n".into(),
        }),
        vec![Ev::ConfigWritten { id: 1 }]
    );
    assert_eq!(current_config(&f), "a = 1\n");
}

#[test]
fn write_config_replaces_the_config_file_and_acknowledges() {
    let f = fixture();
    assert_eq!(
        write_over(&f, 4, "z = 0\n"),
        vec![Ev::ConfigWritten { id: 4 }]
    );
    write_over(&f, 1, "a = 1\n");
    write_over(&f, 1, "b = 2\n");
    assert_eq!(
        std::fs::read_to_string(f.dir.path().join("config.toml")).unwrap(),
        "b = 2\n"
    );
}

/// Feeds events to the model and runs its commands until it is quiet.
fn settle(model: &mut SettingsWindow, host: &SettingsHost, event: Ev) {
    model.send(event);
    loop {
        let commands = model.drain_commands();
        if commands.is_empty() {
            return;
        }
        for c in commands {
            for e in host.execute(c) {
                model.send(e);
            }
        }
    }
}

#[test]
fn adding_then_signing_out_of_a_server_walks_through_the_model() {
    let f = fixture();
    f.server.session("l64_session=abc");
    f.server.reply(
        Method::Post,
        "/api/v1/tokens",
        201,
        json!({"id": 5, "token": "l64_new"}),
    );
    f.server
        .reply(Method::Delete, "/api/v1/session", 204, Value::Null);
    f.server
        .reply(Method::Delete, "/api/v1/tokens/5", 204, Value::Null);
    let mut model = SettingsWindow::new(
        "",
        Platform {
            keychain: true,
            device_name: None,
            config_path: None,
            local_data_dir: None,
            schedule_backend: false,
            remap_in_web_storage: false,
            remap_servers: Vec::new(),
            os_language: None,
            native_thumbnails: true,
            admin_servers: Vec::new(),
            protocol_registration: false,
            web: false,
            local_search: false,
            viewer: Default::default(),
        },
    )
    .unwrap();

    settle(
        &mut model,
        &f.host,
        Ev::SignInSubmitted {
            url: "http://SRV.test/".into(),
            username: "ann".into(),
            password: Secret::new("hunter2"),
        },
    );
    let view = model.view();
    assert_eq!(view.servers.len(), 1);
    assert!(view.servers[0].signed_in);
    assert_eq!(f.keychain.get(URL).unwrap().as_deref(), Some("l64_new"));
    let config = std::fs::read_to_string(f.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("token_id = 5"), "{config}");
    assert!(!config.contains("l64_new"));

    settle(
        &mut model,
        &f.host,
        Ev::SignOutRequested { url: URL.into() },
    );
    assert!(!model.view().servers[0].signed_in);
    assert_eq!(f.keychain.get(URL).unwrap(), None);
}

#[derive(Clone, Default)]
struct BrokenKeychain;

impl Keychain for BrokenKeychain {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Err("locked".into())
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("locked".into())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Err("locked".into())
    }
}

#[test]
fn a_failed_config_write_is_reported_to_the_model() {
    let f = fixture();
    // the config path is a directory, so it cannot be replaced by a file
    std::fs::create_dir(f.dir.path().join("config.toml")).unwrap();
    assert_eq!(
        write_over(&f, 1, "a = 1\n"),
        vec![Ev::ConfigWriteFailed { id: 1 }]
    );
}

#[test]
fn a_failed_secret_store_is_reported_and_the_minted_token_revoked() {
    let dir = tempfile::tempdir().unwrap();
    let server = FakeServer::default();
    let host = SettingsHost::new(
        Box::new(server.clone()),
        Arc::new(SecretStore::new(
            dir.path().into(),
            Some(Box::new(BrokenKeychain)),
        )),
        dir.path().join("config.toml"),
    );
    server.session("locate64_session=abc");
    server.reply(
        Method::Post,
        "/api/v1/tokens",
        201,
        json!({"id": 5, "token": "l64_new"}),
    );
    server.reply(Method::Delete, "/api/v1/session", 204, Value::Null);
    server.reply(Method::Delete, "/api/v1/tokens/5", 204, Value::Null);
    host.execute(sign_in_cmd());
    let events = host.execute(Cmd::StoreSecret {
        url: URL.into(),
        token_id: 5,
        secret: Secret::new("l64_new"),
        storage: TokenStorage::Keychain,
    });
    assert_eq!(
        events,
        vec![Ev::SecretStoreFailed {
            url: URL.into(),
            token_id: 5
        }]
    );
    let last = server.seen().pop().unwrap();
    assert_eq!(
        (last.method, last.url.as_str()),
        (Method::Delete, "http://srv.test/api/v1/tokens/5")
    );
    assert_eq!(last.token, "l64_new");
}

#[test]
fn a_failed_secret_store_revokes_the_token_of_its_command_not_the_last_one_minted() {
    let dir = tempfile::tempdir().unwrap();
    let server = FakeServer::default();
    let host = SettingsHost::new(
        Box::new(server.clone()),
        Arc::new(SecretStore::new(
            dir.path().into(),
            Some(Box::new(BrokenKeychain)),
        )),
        dir.path().join("config.toml"),
    );
    server.reply(Method::Delete, "/api/v1/tokens/4", 204, Value::Null);
    // no sign-in ran in this host: the command carries all that is needed
    let events = host.execute(Cmd::StoreSecret {
        url: URL.into(),
        token_id: 4,
        secret: Secret::new("l64_ann"),
        storage: TokenStorage::Keychain,
    });
    assert_eq!(
        events,
        vec![Ev::SecretStoreFailed {
            url: URL.into(),
            token_id: 4
        }]
    );
    let last = server.seen().pop().unwrap();
    assert_eq!(last.url.as_str(), "http://srv.test/api/v1/tokens/4");
    assert_eq!(last.token, "l64_ann");
}

#[test]
fn a_user_lookup_that_fails_without_a_401_is_not_a_sign_in_problem() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Get, "/api/v1/version", 200, json!({"version": "1"}));
    f.server
        .reply(Method::Get, "/api/v1/user", 500, Value::Null);
    assert_eq!(tested(&f), Err(ConnectionFailure::Unreachable));
}

#[test]
fn only_a_missing_config_file_reads_as_empty() {
    use locate64_gui::settings::read_config_text;
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        read_config_text(&dir.path().join("none.toml")),
        Ok(String::new())
    );
    // a directory cannot be read as a file
    assert!(read_config_text(dir.path()).is_err());
    std::fs::write(dir.path().join("c.toml"), "x = 1\n").unwrap();
    assert_eq!(
        read_config_text(&dir.path().join("c.toml")),
        Ok("x = 1\n".into())
    );
}

#[cfg(unix)]
#[test]
fn write_config_keeps_the_files_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    let path = f.dir.path().join("config.toml");
    std::fs::write(&path, "a = 1\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    write_over(&f, 1, "b = 2\n");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn delete_index_removes_the_index_files_of_that_database_only() {
    let f = fixture();
    let data = f.dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let host = f.host.with_data_dir(data.clone());
    for name in ["media", "docs"] {
        for file in locate64_core::index_files(&data, name) {
            std::fs::write(file, b"x").unwrap();
        }
    }
    let events = host.execute(Cmd::DeleteIndex {
        database: "media".into(),
    });
    assert!(events.is_empty());
    assert!(
        locate64_core::index_files(&data, "media")
            .iter()
            .all(|p| !p.exists())
    );
    assert!(
        locate64_core::index_files(&data, "docs")
            .iter()
            .all(|p| p.exists())
    );
    // a Database that never had an Index is not an error
    host.execute(Cmd::DeleteIndex {
        database: "never".into(),
    });
}

/// A host with Index files of `media` and `docs`, and the config file as
/// `config` makes it (from the directory the files are in).
fn indexes_and_config(
    config: impl FnOnce(&Path) -> String,
) -> (tempfile::TempDir, PathBuf, SettingsHost) {
    let Fixture { dir, host, .. } = fixture();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    for name in ["media", "docs"] {
        for file in locate64_core::index_files(&data, name) {
            std::fs::write(file, b"x").unwrap();
        }
    }
    std::fs::write(dir.path().join("config.toml"), config(dir.path())).unwrap();
    let host = host.with_data_dir(data.clone());
    (dir, data, host)
}

#[test]
fn delete_index_keeps_the_index_of_a_database_the_file_has_again() {
    let (_dir, data, host) = indexes_and_config(|dir| {
        format!(
            "[databases.media]\n[[databases.media.roots]]\nscan_path = '{}'\n",
            dir.display()
        )
    });
    host.execute(Cmd::DeleteIndex {
        database: "media".into(),
    });
    assert!(
        locate64_core::index_files(&data, "media")
            .iter()
            .all(|p| p.exists()),
        "the Index of a Database the file has was deleted"
    );
    host.execute(Cmd::DeleteIndex {
        database: "docs".into(),
    });
    assert!(
        locate64_core::index_files(&data, "docs")
            .iter()
            .all(|p| !p.exists())
    );
}

#[test]
fn delete_index_keeps_every_index_while_the_config_cannot_be_read_as_a_config() {
    let (_dir, data, host) = indexes_and_config(|_| "[databases.media\nnot toml".into());
    host.execute(Cmd::DeleteIndex {
        database: "docs".into(),
    });
    assert!(
        locate64_core::index_files(&data, "docs")
            .iter()
            .all(|p| p.exists()),
        "an Index was deleted though the config could not be read"
    );
}

struct FakeDialog(Option<PathBuf>);

impl FolderDialog for FakeDialog {
    fn pick_folder(&self) -> Option<PathBuf> {
        self.0.clone()
    }
}

type UrlHook = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone, Default)]
struct FakePlatform {
    opened: Arc<Mutex<Vec<PathBuf>>>,
    urls: Arc<Mutex<Vec<String>>>,
    /// What the "browser" does with an opened URL.
    on_url: Option<UrlHook>,
    fail: bool,
}

impl DesktopPlatform for FakePlatform {
    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        self.opened.lock().unwrap().extend(paths.iter().cloned());
        if self.fail {
            Err(PlatformError::NoHandler)
        } else {
            Ok(())
        }
    }
    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        self.urls.lock().unwrap().push(url.to_string());
        if let Some(on_url) = &self.on_url {
            on_url(url);
        }
        Ok(())
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!("Settings never reveals")
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        unreachable!("Settings never copies")
    }
}

fn pick_cmd() -> (Cmd, PickTarget) {
    let w = SettingsWindow::new("[databases.d]\n", Platform::default()).unwrap();
    let database = w.view().databases[0].id;
    let target = PickTarget::NewRoot(database);
    (Cmd::PickFolder { target }, target)
}

#[test]
fn a_picked_folder_is_answered_with_its_target() {
    let f = fixture();
    let (cmd, target) = pick_cmd();
    let host = f
        .host
        .with_folder_dialog(Arc::new(FakeDialog(Some("/data/x".into()))));
    assert_eq!(
        host.execute(cmd),
        vec![Ev::FolderPicked {
            target,
            path: "/data/x".into()
        }]
    );
}

#[test]
fn a_cancelled_or_missing_folder_dialog_answers_nothing() {
    let f = fixture();
    let (cmd, _) = pick_cmd();
    let host = f.host.with_folder_dialog(Arc::new(FakeDialog(None)));
    assert_eq!(host.execute(cmd.clone()), vec![]);
    // no dialog at all
    assert_eq!(fixture().host.execute(cmd), vec![]);
}

#[test]
fn open_in_editor_opens_the_config_file_with_the_platform() {
    let f = fixture();
    let platform = FakePlatform::default();
    let host = f.host.with_platform(Arc::new(platform.clone()));
    let path = f.dir.path().join("config.toml");
    assert_eq!(
        host.execute(Cmd::OpenInEditor { path: path.clone() }),
        vec![]
    );
    assert_eq!(*platform.opened.lock().unwrap(), vec![path]);
}

#[test]
fn a_failed_open_in_editor_does_not_break_the_host() {
    let f = fixture();
    let platform = FakePlatform {
        fail: true,
        ..FakePlatform::default()
    };
    let host = f.host.with_platform(Arc::new(platform));
    assert_eq!(
        host.execute(Cmd::OpenInEditor {
            path: "/x/config.toml".into()
        }),
        vec![]
    );
}

fn sso_cmd() -> Cmd {
    Cmd::SsoSignIn {
        url: URL.into(),
        token_name: "locate64".into(),
        pin: None,
    }
}

/// A host whose browser is `platform`, on a Server with SSO.
fn sso_fixture(platform: &FakePlatform, timeout: Duration) -> Fixture {
    let mut f = fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/oidc/token",
        400,
        json!({"code": "invalid_request"}),
    );
    f.host = f
        .host
        .with_platform(Arc::new(platform.clone()))
        .with_sso_timeout(timeout);
    f
}

#[test]
fn an_sso_sign_in_opens_the_browser_at_the_servers_login() {
    let platform = FakePlatform::default();
    let mut f = sso_fixture(&platform, Duration::from_millis(200));
    // The browser never comes back: the clock jumps to the timeout.
    let clock = Arc::new(locate64_gui::clock::ManualClock::new());
    clock.advance_waits_while(|| true);
    f.host = f.host.with_sso_clock(clock);
    assert_eq!(
        f.host.execute(sso_cmd()),
        vec![Ev::SignInFailed {
            reason: SignInFailure::TimedOut
        }]
    );
    let urls = platform.urls.lock().unwrap();
    assert_eq!(urls.len(), 1);
    assert!(
        urls[0].starts_with("http://srv.test/api/v1/oidc/login?loopback=http%3A%2F%2F127.0.0.1%3A"),
        "{}",
        urls[0]
    );
}

#[test]
fn cancelling_an_sso_sign_in_ends_it_with_a_cancelled_answer() {
    let platform = FakePlatform::default();
    let f = Arc::new(sso_fixture(&platform, Duration::from_secs(30)));
    let running = {
        let f = f.clone();
        std::thread::spawn(move || f.host.execute(sso_cmd()))
    };
    platform.wait_for_urls(1);
    assert!(
        f.host
            .execute(Cmd::CancelSsoSignIn { url: URL.into() })
            .is_empty()
    );
    // the model shows "cancelled" itself: the flow adds no answer of its own
    assert_eq!(running.join().unwrap(), Vec::<Ev>::new());
}

impl FakePlatform {
    /// Waits (at most 10 s) until the browser has been opened `count` times.
    fn wait_for_urls(&self, count: usize) {
        crate::support::until(&format!("the browser opened {count} times"), || {
            self.urls.lock().unwrap().len() >= count
        });
    }
}

fn start_sso(f: &Arc<Fixture>) -> std::thread::JoinHandle<Vec<Ev>> {
    let f = f.clone();
    std::thread::spawn(move || f.host.execute(sso_cmd()))
}

#[test]
fn a_cancelled_flow_does_not_answer_for_a_newer_one() {
    let platform = FakePlatform::default();
    let f = Arc::new(sso_fixture(&platform, Duration::from_secs(30)));
    let old = start_sso(&f);
    platform.wait_for_urls(1);
    f.host.execute(Cmd::CancelSsoSignIn { url: URL.into() });
    let new = start_sso(&f);
    platform.wait_for_urls(2);
    assert_eq!(old.join().unwrap(), Vec::<Ev>::new());
    assert!(!new.is_finished(), "the newer sign-in is still waiting");
    f.host.execute(Cmd::CancelSsoSignIn { url: URL.into() });
    assert_eq!(new.join().unwrap(), Vec::<Ev>::new());
}

#[test]
fn closing_the_window_cancels_a_pending_sso_sign_in() {
    let platform = FakePlatform::default();
    let f = Arc::new(sso_fixture(&platform, Duration::from_secs(30)));
    let running = start_sso(&f);
    platform.wait_for_urls(1);
    f.host.cancel_sso_sign_ins();
    assert_eq!(running.join().unwrap(), Vec::<Ev>::new());
}

#[test]
fn a_token_minted_after_a_cancel_is_revoked_and_not_reported() {
    let platform = FakePlatform {
        // a browser is concurrent: the flow only listens once the URL is opened
        on_url: Some(Arc::new(|url| {
            let url = reqwest::Url::parse(url).unwrap();
            let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
            let callback = format!("{}?code=c&state={}", q["loopback"], q["state"]);
            std::thread::spawn(move || {
                locate64_client::install_default_crypto_provider();
                let _ = reqwest::blocking::get(callback);
            });
        })),
        ..FakePlatform::default()
    };
    let f = Arc::new(sso_fixture(&platform, Duration::from_secs(30)));
    f.server
        .reply(Method::Delete, "/api/v1/tokens/9", 204, Value::Null);
    // the user cancels while the Server is minting
    let host = f.clone();
    *f.server.hook.lock().unwrap() = Some(Box::new(move |request| {
        let redeem = request.body.as_ref().is_some_and(|b| b["code"] == "c");
        redeem.then(|| {
            host.host.execute(Cmd::CancelSsoSignIn { url: URL.into() });
            Ok(Response {
                status: 200,
                body: json!({"username": "alice", "token_id": 9, "token": "l64_late"}),
                cookie: None,
                retry_after: None,
            })
        })
    }));
    assert_eq!(f.host.execute(sso_cmd()), Vec::<Ev>::new());
    let revoked = f
        .server
        .seen()
        .into_iter()
        .find(|r| r.method == Method::Delete)
        .expect("the orphaned token is revoked");
    assert_eq!(revoked.url, "http://srv.test/api/v1/tokens/9");
    assert_eq!(revoked.token, "l64_late");
}

#[test]
fn an_sso_sign_in_without_a_browser_is_unavailable() {
    let f = fixture();
    assert_eq!(
        f.host.execute(sso_cmd()),
        vec![Ev::SignInFailed {
            reason: SignInFailure::SsoUnavailable
        }]
    );
}

#[test]
fn a_server_without_sso_is_unavailable() {
    let platform = FakePlatform::default();
    let f = fixture();
    f.server
        .reply(Method::Post, "/api/v1/oidc/token", 404, json!({}));
    let host = f.host.with_platform(Arc::new(platform.clone()));
    assert_eq!(
        host.execute(sso_cmd()),
        vec![Ev::SignInFailed {
            reason: SignInFailure::SsoUnavailable
        }]
    );
    assert!(platform.urls.lock().unwrap().is_empty());
}

#[test]
fn check_path_exists_answers_with_what_is_on_disk() {
    use locate64_core::search_window::PathState;
    let f = fixture();
    let here = f.dir.path().to_string_lossy().into_owned();
    let gone = f.dir.path().join("gone").to_string_lossy().into_owned();
    assert_eq!(
        f.host.execute(Cmd::CheckPathExists { path: here.clone() }),
        vec![Ev::RemapTargetChecked {
            path: here,
            state: PathState::Exists
        }]
    );
    assert_eq!(
        f.host.execute(Cmd::CheckPathExists { path: gone.clone() }),
        vec![Ev::RemapTargetChecked {
            path: gone,
            state: PathState::Missing
        }]
    );
}

#[test]
fn fetching_remap_suggestions_lists_every_database_in_order() {
    use locate64_core::settings_window::RemapRuleText;
    let f = fixture();
    f.keychain.set(URL, "tok").unwrap();
    f.server
        .reply(
            Method::Get,
            "/api/v1/databases",
            200,
            json!([{"name": "a"}, {"name": "b"}]),
        )
        .reply(
            Method::Get,
            "/api/v1/databases/a/remap-suggestions",
            200,
            json!({"database": "a", "rules": [{"from": "/x", "to": "/one"}]}),
        )
        .reply(
            Method::Get,
            "/api/v1/databases/b/remap-suggestions",
            200,
            json!({"database": "b", "rules": [
                {"from": "/x", "to": "/two"}, {"from": "/y", "to": "/three"}]}),
        );
    let events = f.host.execute(fetch_cmd());
    assert_eq!(
        events,
        vec![Ev::RemapSuggestionsReported {
            server: URL.into(),
            result: Ok(vec![
                RemapRuleText::new("/x", "/one"),
                RemapRuleText::new("/x", "/two"),
                RemapRuleText::new("/y", "/three"),
            ]),
        }]
    );
}

fn fetch_cmd() -> Cmd {
    Cmd::FetchRemapSuggestions {
        server: URL.into(),
        storage: Some(TokenStorage::Keychain),
        pin: None,
    }
}

#[test]
fn fetching_remap_suggestions_reports_why_it_failed() {
    use locate64_core::settings_window::ServerListFailure as Failure;
    let f = fixture();
    let failed = |f: &Fixture| match f.host.execute(fetch_cmd()).as_slice() {
        [Ev::RemapSuggestionsReported { result: Err(e), .. }] => *e,
        other => panic!("{other:?}"),
    };
    assert_eq!(failed(&f), Failure::NotSignedIn);
    f.keychain.set(URL, "tok").unwrap();
    assert_eq!(failed(&f), Failure::Unreachable);
    f.server
        .reply(Method::Get, "/api/v1/databases", 500, Value::Null);
    assert_eq!(failed(&f), Failure::Status(500));
}

#[test]
fn suggested_remap_rules_fail_when_the_databases_are_no_list_or_the_token_is_refused() {
    use locate64_core::settings_window::ServerListFailure as Failure;
    for (status, body, expected) in [
        (200, json!({"oops": 1}), Failure::Unreachable),
        (401, Value::Null, Failure::NotSignedIn),
    ] {
        let f = fixture();
        f.keychain.set(URL, "tok").unwrap();
        f.server
            .reply(Method::Get, "/api/v1/databases", status, body);
        match f.host.execute(fetch_cmd()).as_slice() {
            [Ev::RemapSuggestionsReported { result: Err(e), .. }] => assert_eq!(*e, expected),
            other => panic!("{other:?}"),
        }
    }
}

fn admin(f: &Fixture, action: AdminAction) -> Result<AdminOutcome, AdminFailure> {
    match f
        .host
        .execute(Cmd::AdminRequest {
            server: URL.into(),
            storage: TokenStorage::Keychain,
            pin: None,
            action: action.clone(),
        })
        .as_slice()
    {
        [
            Ev::AdminResponded {
                server,
                call,
                result,
            },
        ] => {
            assert_eq!(server, URL);
            assert_eq!(*call, action.call());
            result.clone()
        }
        other => panic!("expected one answer, got {other:?}"),
    }
}

#[test]
fn admin_lists_users_with_the_bearer_token() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/users",
        200,
        json!([
            {"name": "admin", "is_admin": true, "disabled": false, "managed": {"password": "env", "disabled": null, "rules": null}},
            {"name": "ann", "is_admin": false, "disabled": true, "managed": {"password": null, "disabled": null, "rules": null}},
            {"name": "kid", "is_admin": false, "disabled": false,
             "managed": {"password": null, "disabled": "seed", "rules": "seed", "exists": "seed"}},
        ]),
    );
    assert_eq!(
        admin(&f, AdminAction::ListUsers),
        Ok(AdminOutcome::Users(vec![
            ListedUser {
                name: "admin".into(),
                is_admin: true,
                disabled: false,
                managed: ManagedUser {
                    password: Some(ManagedBy::Env),
                    ..ManagedUser::default()
                },
            },
            ListedUser {
                name: "ann".into(),
                is_admin: false,
                disabled: true,
                managed: ManagedUser::default(),
            },
            ListedUser {
                name: "kid".into(),
                is_admin: false,
                disabled: false,
                managed: ManagedUser {
                    password: None,
                    disabled: Some(ManagedBy::Seed),
                    rules: Some(ManagedBy::Seed),
                    exists: Some(ManagedBy::Seed),
                },
            },
        ]))
    );
    assert_eq!(f.server.seen()[0].token, "l64_tok");
}

#[test]
fn admin_creates_a_user_and_maps_a_taken_name() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/users",
        201,
        json!({"name": "cy", "is_admin": false, "disabled": false}),
    );
    let create = AdminAction::CreateUser {
        name: "cy".into(),
        password: Secret::new("pw"),
    };
    assert_eq!(admin(&f, create.clone()), Ok(AdminOutcome::Done));
    assert_eq!(
        f.server.seen()[0].body,
        Some(json!({"name": "cy", "password": "pw"}))
    );

    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/users",
        409,
        json!({"code": "user_exists"}),
    );
    assert_eq!(admin(&f, create), Err(AdminFailure::UserExists));
}

#[test]
fn admin_disables_and_resets_a_password_with_patch() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Patch,
        "/api/v1/users/ann",
        200,
        json!({"name": "ann", "is_admin": false, "disabled": true}),
    );
    let disable = AdminAction::SetDisabled {
        name: "ann".into(),
        disabled: true,
    };
    assert_eq!(admin(&f, disable), Ok(AdminOutcome::Done));
    assert_eq!(f.server.seen()[0].body, Some(json!({"disabled": true})));

    let reset = AdminAction::ResetPassword {
        name: "ann".into(),
        password: Secret::new("new"),
    };
    assert_eq!(admin(&f, reset), Ok(AdminOutcome::Done));
    assert_eq!(f.server.seen()[1].body, Some(json!({"password": "new"})));
}

#[test]
fn admin_deletes_a_user_and_maps_the_failures() {
    let delete = AdminAction::DeleteUser { name: "ann".into() };
    let cases = [
        (204, json!(null), Ok(AdminOutcome::Done)),
        (404, json!(null), Err(AdminFailure::NotFound)),
        (
            409,
            json!({"code": "admin_protected"}),
            Err(AdminFailure::AdminProtected),
        ),
        (401, json!(null), Err(AdminFailure::NotSignedIn)),
        (403, json!(null), Err(AdminFailure::NotAllowed)),
        (
            409,
            json!({"code": "something_else"}),
            Err(AdminFailure::ServerError),
        ),
        (400, json!(null), Err(AdminFailure::Invalid)),
        (500, json!(null), Err(AdminFailure::ServerError)),
    ];
    for (status, body, expected) in cases {
        let f = signed_in_fixture();
        f.server
            .reply(Method::Delete, "/api/v1/users/ann", status, body);
        assert_eq!(admin(&f, delete.clone()), expected, "status {status}");
    }
    let f = signed_in_fixture();
    assert_eq!(admin(&f, delete.clone()), Err(AdminFailure::Unreachable));
    // no stored token: not signed in, without a request
    let f = fixture();
    assert_eq!(admin(&f, delete), Err(AdminFailure::NotSignedIn));
    assert!(f.server.seen().is_empty());
}

#[test]
fn admin_listing_with_a_404_is_a_server_error() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Get, "/api/v1/users", 404, json!(null));
    assert_eq!(
        admin(&f, AdminAction::ListUsers),
        Err(AdminFailure::ServerError)
    );
}

#[test]
fn a_connection_test_reports_whether_the_user_is_the_admin() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Get, "/api/v1/version", 200, json!({"version": "1"}));
    f.server.reply(
        Method::Get,
        "/api/v1/user",
        200,
        json!({"username": "admin", "is_admin": true}),
    );
    assert!(tested(&f).unwrap().is_admin);
}

#[test]
fn admin_percent_encodes_user_names_in_the_path() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Delete, "/api/v1/users/a%20b%2Fc", 204, Value::Null);
    let delete = AdminAction::DeleteUser {
        name: "a b/c".into(),
    };
    assert_eq!(admin(&f, delete), Ok(AdminOutcome::Done));
}

fn access(f: &Fixture, action: AccessAction) -> Result<AdminOutcome, AdminFailure> {
    admin(f, AdminAction::Access(action))
}

fn rule_spec(path: Option<&str>) -> RuleSpec {
    RuleSpec {
        database: "main".into(),
        path: path.map(String::from),
        effect: AccessEffect::Deny,
        permission: AccessPermission::Content,
    }
}

#[test]
fn access_lists_databases_and_rules() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/databases",
        200,
        json!([{"name": "main", "entries": 3}, {"name": "other"}]),
    );
    assert_eq!(
        access(&f, AccessAction::ListDatabases),
        Ok(AdminOutcome::Databases(vec!["main".into(), "other".into()]))
    );
    f.server.reply(
        Method::Get,
        "/api/v1/users/ann/rules",
        200,
        json!([
            {"id": 1, "database": "main", "path": "/r/pub", "effect": "allow", "permission": "content"},
            {"id": 2, "database": "main", "path": null, "effect": "deny", "permission": "metadata"},
        ]),
    );
    let Ok(AdminOutcome::Rules(rules)) = access(
        &f,
        AccessAction::ListRules {
            who: AccessPrincipal::User("ann".into()),
        },
    ) else {
        panic!("rules")
    };
    assert_eq!(
        rules,
        vec![
            ListedRule {
                id: 1,
                rule: RuleSpec {
                    database: "main".into(),
                    path: Some("/r/pub".into()),
                    effect: AccessEffect::Allow,
                    permission: AccessPermission::Content,
                }
            },
            ListedRule {
                id: 2,
                rule: RuleSpec {
                    database: "main".into(),
                    path: None,
                    effect: AccessEffect::Deny,
                    permission: AccessPermission::Metadata,
                }
            },
        ]
    );
}

#[test]
fn access_adds_replaces_and_deletes_rules() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/users/ann/rules",
        201,
        json!({"id": 3}),
    );
    let add = AccessAction::AddRule {
        who: AccessPrincipal::User("ann".into()),
        rule: rule_spec(Some("/r/x")),
    };
    assert_eq!(access(&f, add), Ok(AdminOutcome::Done));
    assert_eq!(
        f.server.seen()[0].body,
        Some(json!({
            "database": "main", "path": "/r/x", "effect": "deny", "permission": "content"
        }))
    );
    f.server.reply(
        Method::Put,
        "/api/v1/users/ann/rules/3",
        200,
        json!({"id": 3}),
    );
    let replace = AccessAction::ReplaceRule {
        who: AccessPrincipal::User("ann".into()),
        id: 3,
        rule: rule_spec(None),
    };
    assert_eq!(access(&f, replace), Ok(AdminOutcome::Done));
    assert_eq!(
        f.server.seen()[1].body,
        Some(json!({
            "database": "main", "path": null, "effect": "deny", "permission": "content"
        }))
    );
    f.server.reply(
        Method::Delete,
        "/api/v1/users/ann/rules/3",
        204,
        Value::Null,
    );
    let delete = AccessAction::DeleteRule {
        who: AccessPrincipal::User("ann".into()),
        id: 3,
    };
    assert_eq!(access(&f, delete), Ok(AdminOutcome::Done));
}

#[test]
fn access_maps_failures_of_a_rule_change() {
    let add = AccessAction::AddRule {
        who: AccessPrincipal::User("admin".into()),
        rule: rule_spec(None),
    };
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/users/admin/rules",
        409,
        json!({"code": "admin_protected"}),
    );
    assert_eq!(access(&f, add.clone()), Err(AdminFailure::AdminProtected));
    let f = signed_in_fixture();
    f.server
        .reply(Method::Post, "/api/v1/users/admin/rules", 404, json!(null));
    assert_eq!(access(&f, add.clone()), Err(AdminFailure::NotFound));
    let f = signed_in_fixture();
    f.server
        .reply(Method::Post, "/api/v1/users/admin/rules", 400, json!(null));
    assert_eq!(access(&f, add), Err(AdminFailure::Invalid));
}

#[test]
fn access_previews_one_database_or_all() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/users/ann/effective-rules",
        200,
        json!([
            {"database": "main", "access": "restricted",
             "allow": [{"path": "/r/pub", "permission": "content"}],
             "deny": ["/r/pub/secret"], "entries": 5},
            {"database": "other", "access": "none", "allow": [], "deny": [], "entries": 0},
            {"database": "new", "access": "full", "allow": [], "deny": [], "entries": null},
        ]),
    );
    let all = AccessAction::Preview {
        who: AccessPrincipal::User("ann".into()),
        database: None,
    };
    assert_eq!(
        access(&f, all),
        Ok(AdminOutcome::Preview(vec![
            DatabasePreview {
                database: "main".into(),
                access: PreviewAccess::Restricted,
                allow: vec![PreviewAllow {
                    path: "/r/pub".into(),
                    permission: AccessPermission::Content
                }],
                deny: vec!["/r/pub/secret".into()],
                entries: Some(5),
            },
            DatabasePreview {
                database: "other".into(),
                access: PreviewAccess::None,
                allow: vec![],
                deny: vec![],
                entries: Some(0),
            },
            DatabasePreview {
                database: "new".into(),
                access: PreviewAccess::Full,
                allow: vec![],
                deny: vec![],
                entries: None,
            },
        ]))
    );
    f.server.reply(
        Method::Get,
        "/api/v1/users/ann/effective-rules?database=a%20b",
        200,
        json!([]),
    );
    let one = AccessAction::Preview {
        who: AccessPrincipal::User("ann".into()),
        database: Some("a b".into()),
    };
    assert_eq!(access(&f, one), Ok(AdminOutcome::Preview(vec![])));
}

#[test]
fn access_browses_directories_with_a_search_as_the_admin() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/search",
        200,
        json!({"hits": [
            {"path": "/r/pub", "name": "pub", "type": "dir"},
            {"path": "/r/pub/a", "name": "a", "type": "dir"},
        ], "total": 2, "capped": false}),
    );
    let browse = AccessAction::BrowseDirectories {
        database: "main".into(),
        query: "type:dir path:/r/pub".into(),
    };
    assert_eq!(
        access(&f, browse.clone()),
        Ok(AdminOutcome::Directories {
            paths: vec!["/r/pub".into(), "/r/pub/a".into()],
            truncated: false
        })
    );
    let sent = f.server.seen();
    assert_eq!(sent[0].token, "l64_tok");
    assert_eq!(
        sent[0].body,
        Some(json!({
            "query": "type:dir path:/r/pub", "databases": ["main"], "sort": "path",
            "stream": false
        }))
    );
    // more Hits than the page carries
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/search",
        200,
        json!({"hits": [{"path": "/r", "type": "dir"}], "total": 5000, "capped": false}),
    );
    assert_eq!(
        access(&f, browse),
        Ok(AdminOutcome::Directories {
            paths: vec!["/r".into()],
            truncated: true
        })
    );
}

#[test]
fn access_browsing_reads_further_pages_of_the_stored_result() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/search",
        200,
        json!({"result_id": "r1", "offset": 0,
               "hits": [{"path": "/a", "type": "dir"}, {"path": "/a/x", "type": "file"}],
               "total": 4, "capped": false}),
    );
    f.server.reply(
        Method::Get,
        "/api/v1/search/r1?offset=2",
        200,
        json!({"result_id": "r1", "offset": 2,
               "hits": [{"path": "/b", "type": "dir"}, {"path": "/c", "type": "dir"}],
               "total": 4, "capped": false}),
    );
    let browse = AccessAction::BrowseDirectories {
        database: "main".into(),
        query: "type:dir".into(),
    };
    assert_eq!(
        access(&f, browse),
        Ok(AdminOutcome::Directories {
            paths: vec!["/a".into(), "/b".into(), "/c".into()],
            truncated: false
        })
    );
}

#[test]
fn access_browsing_stops_at_a_page_bound_and_says_so() {
    let f = signed_in_fixture();
    // every page claims more Hits to come
    *f.server.hook.lock().unwrap() = Some(Box::new(|r: &Request| {
        let offset: u64 = r
            .url
            .split("offset=")
            .nth(1)
            .and_then(|o| o.parse().ok())
            .unwrap_or(0);
        Some(Ok(Response {
            status: 200,
            body: json!({"result_id": "r1", "offset": offset,
                         "hits": [{"path": format!("/d{offset}"), "type": "dir"}],
                         "total": 100000, "capped": false}),
            cookie: None,
            retry_after: None,
        }))
    }));
    let browse = AccessAction::BrowseDirectories {
        database: "main".into(),
        query: "type:dir".into(),
    };
    let Ok(AdminOutcome::Directories { paths, truncated }) = access(&f, browse) else {
        panic!("directories")
    };
    assert!(truncated);
    assert_eq!(paths.len(), 10);
}

#[test]
fn access_browsing_a_capped_result_is_truncated_even_when_every_hit_is_kept() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/search",
        200,
        json!({"result_id": "r1", "offset": 0, "hits": [{"path": "/a", "type": "dir"}],
               "total": 1, "capped": true}),
    );
    let browse = AccessAction::BrowseDirectories {
        database: "main".into(),
        query: "type:dir".into(),
    };
    assert_eq!(
        access(&f, browse),
        Ok(AdminOutcome::Directories {
            paths: vec!["/a".into()],
            truncated: true
        })
    );
    // no request for a further page
    assert_eq!(f.server.seen().len(), 1);
}

#[test]
fn access_browsing_handles_an_expired_result_and_a_rejected_token_while_paging() {
    let first = json!({"result_id": "r1", "offset": 0, "hits": [{"path": "/a", "type": "dir"}],
                       "total": 3, "capped": false});
    let browse = AccessAction::BrowseDirectories {
        database: "main".into(),
        query: "type:dir".into(),
    };
    let f = signed_in_fixture();
    f.server
        .reply(Method::Post, "/api/v1/search", 200, first.clone());
    f.server.reply(
        Method::Get,
        "/api/v1/search/r1?offset=1",
        410,
        json!({"code": "result_expired"}),
    );
    assert_eq!(
        access(&f, browse.clone()),
        Ok(AdminOutcome::Directories {
            paths: vec!["/a".into()],
            truncated: true
        })
    );
    let f = signed_in_fixture();
    f.server.reply(Method::Post, "/api/v1/search", 200, first);
    f.server
        .reply(Method::Get, "/api/v1/search/r1?offset=1", 401, json!(null));
    assert_eq!(access(&f, browse), Err(AdminFailure::NotSignedIn));
}

#[test]
fn access_drops_a_rule_with_an_unknown_permission() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/users/ann/rules",
        200,
        json!([
            {"id": 1, "database": "main", "path": null, "effect": "allow", "permission": "write"},
            {"id": 2, "database": "main", "path": null, "effect": "allow", "permission": "metadata"},
        ]),
    );
    let Ok(AdminOutcome::Rules(rules)) = access(
        &f,
        AccessAction::ListRules {
            who: AccessPrincipal::User("ann".into()),
        },
    ) else {
        panic!("rules")
    };
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].id, 2);
}

type Db = ServerDatabaseAction;

fn databases(f: &Fixture, action: Db) -> Result<AdminOutcome, AdminFailure> {
    admin(f, AdminAction::Databases(action))
}

fn spec() -> ServerDatabaseSpec {
    ServerDatabaseSpec {
        name: "main".into(),
        transform: Some("und-t-und-latn-d0-ascii".into()),
        one_filesystem: false,
        schedule: Some("every 6h".into()),
        roots: vec![ServerRootSpec {
            scan_path: "/scan/main".into(),
            published_path: "/pub/main".into(),
            exclude: vec!["*.tmp".into()],
            global_exclude: false,
        }],
    }
}

fn spec_json() -> Value {
    json!({
        "name": "main", "transform": "und-t-und-latn-d0-ascii", "one_filesystem": false,
        "schedule": "every 6h",
        "roots": [{"scan_path": "/scan/main", "published_path": "/pub/main", "exclude": ["*.tmp"], "global_exclude": false}],
    })
}

#[test]
fn databases_list_the_definitions_with_managed_by_and_suggestions() {
    let f = signed_in_fixture();
    let mut stored = spec_json();
    stored["remap_suggestions"] = json!([{"from": "/pub/main", "to": "/mnt/main"}]);
    stored["managed_by"] = json!("seed");
    stored["schedule_managed_by"] = json!("env");
    let mut other = spec_json();
    other["name"] = json!("other");
    other["transform"] = Value::Null;
    other["schedule"] = Value::Null;
    other["remap_suggestions"] = json!([]);
    other["managed_by"] = Value::Null;
    f.server.reply(
        Method::Get,
        "/api/v1/admin/databases",
        200,
        json!([stored, other]),
    );
    let Ok(AdminOutcome::ServerDatabases(list)) = databases(&f, Db::List) else {
        panic!("expected databases");
    };
    assert_eq!(
        list[0],
        ServerDatabase {
            spec: spec(),
            managed_by: Some(ManagedBy::Seed),
            schedule_managed_by: Some(ManagedBy::Env),
            remap_suggestions: vec![ServerRemapSuggestion {
                from: "/pub/main".into(),
                to: "/mnt/main".into()
            }],
        }
    );
    assert_eq!(list[1].spec.name, "other");
    assert_eq!(list[1].spec.transform, None);
    assert_eq!(list[1].managed_by, None);
    assert_eq!(f.server.seen()[0].token, "l64_tok");
}

#[test]
fn databases_status_reads_the_update_state_of_each() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/databases",
        200,
        json!([
            {"name": "main", "index_version": 3, "last_updated": 1800000000u64,
             "entries": 42, "transform": null, "update_state": "running"},
            {"name": "new", "index_version": null, "last_updated": null,
             "entries": 0, "transform": null, "update_state": "never_updated"},
            {"name": "odd", "update_state": "from-the-future"},
        ]),
    );
    assert_eq!(
        databases(&f, Db::Status),
        Ok(AdminOutcome::ServerDatabaseStatuses(vec![
            ServerDatabaseStatus {
                name: "main".into(),
                state: ServerUpdateState::Running,
                last_updated: Some(1_800_000_000),
                entries: 42,
                progress: None,
            },
            ServerDatabaseStatus {
                name: "new".into(),
                state: ServerUpdateState::NeverUpdated,
                last_updated: None,
                entries: 0,
                progress: None,
            },
        ]))
    );
}

#[test]
fn databases_status_reads_the_snapshot_of_a_running_update() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/databases",
        200,
        json!([
            {"name": "main", "entries": 2, "update_state": "running",
             "update_progress": {"phase": "building", "files": 7, "folders": 3,
                 "bytes": 99, "errors": 1, "recent_dir": "/r/a",
                 "started": 1800000000u64, "previous_entries": 5}},
        ]),
    );
    let Ok(AdminOutcome::ServerDatabaseStatuses(list)) = databases(&f, Db::Status) else {
        panic!("not a status list");
    };
    let report = list[0].progress.clone().expect("no snapshot");
    assert_eq!(report.progress.phase, locate64_core::UpdatePhase::Building);
    assert_eq!(
        (
            report.progress.files,
            report.progress.folders,
            report.progress.errors
        ),
        (7, 3, 1)
    );
    assert_eq!(report.progress.recent_dir, "/r/a");
    assert_eq!(report.previous_entries, Some(5));
}

#[test]
fn the_servers_global_exclusions_are_read_and_replaced() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/admin/exclude",
        200,
        json!({"patterns": ["a/"], "managed_by": "env"}),
    );
    assert_eq!(
        databases(&f, Db::GetExclude),
        Ok(AdminOutcome::ServerExclusions(
            locate64_core::settings_window::ServerGlobalExclusions {
                patterns: vec!["a/".into()],
                managed_by: Some(ManagedBy::Env),
            }
        ))
    );
    f.server.reply(
        Method::Put,
        "/api/v1/admin/exclude",
        200,
        json!({"patterns": ["a/", "b/"], "managed_by": null}),
    );
    assert!(matches!(
        databases(&f, Db::SetExclude(vec!["a/".into(), "b/".into()])),
        Ok(AdminOutcome::ServerExclusions(e)) if e.patterns.len() == 2 && e.managed_by.is_none()
    ));
    assert_eq!(
        f.server.seen()[1].body,
        Some(json!({"patterns": ["a/", "b/"]}))
    );
    // the fixture answers with the first scripted reply of a route: a new one
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/exclude",
        400,
        json!({"code": "invalid_exclude", "args": {"errors": [{"field": "patterns[0]", "problem": "bad"}]}}),
    );
    let rejected = databases(&f, Db::SetExclude(vec!["[".into()]));
    assert!(
        matches!(&rejected, Ok(AdminOutcome::Rejected(p)) if p[0].field == "patterns[0]"),
        "{rejected:?}"
    );
}

#[test]
fn a_managed_global_exclusion_list_is_told_apart_from_other_conflicts() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/exclude",
        409,
        json!({"code": "exclude_managed"}),
    );
    assert_eq!(
        databases(&f, Db::SetExclude(vec!["a/".into()])),
        Err(AdminFailure::ExcludeManaged)
    );
}

#[test]
fn databases_are_created_replaced_and_deleted() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Post, "/api/v1/admin/databases", 201, spec_json());
    assert_eq!(databases(&f, Db::Create(spec())), Ok(AdminOutcome::Done));
    assert_eq!(f.server.seen()[0].body, Some(spec_json()));

    f.server.reply(
        Method::Put,
        "/api/v1/admin/databases/main",
        200,
        spec_json(),
    );
    assert_eq!(databases(&f, Db::Replace(spec())), Ok(AdminOutcome::Done));
    assert_eq!(f.server.seen()[1].body, Some(spec_json()));

    f.server.reply(
        Method::Delete,
        "/api/v1/admin/databases/main",
        204,
        Value::Null,
    );
    assert_eq!(
        databases(
            &f,
            Db::Delete {
                name: "main".into()
            }
        ),
        Ok(AdminOutcome::Done)
    );
}

#[test]
fn a_database_with_no_transform_or_schedule_sends_nulls() {
    let f = signed_in_fixture();
    f.server
        .reply(Method::Post, "/api/v1/admin/databases", 201, json!({}));
    let mut bare = spec();
    bare.transform = None;
    bare.schedule = None;
    assert_eq!(databases(&f, Db::Create(bare)), Ok(AdminOutcome::Done));
    let body = f.server.seen()[0].body.clone().unwrap();
    assert_eq!(body["transform"], Value::Null);
    assert_eq!(body["schedule"], Value::Null);
}

#[test]
fn a_rejected_definition_carries_the_field_problems() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/admin/databases",
        400,
        json!({"code": "invalid_database", "args": {"errors": [
            {"field": "roots[0].scan_path", "problem": "must be absolute"},
            {"field": "schedule", "problem": "not a schedule"},
        ]}}),
    );
    assert_eq!(
        databases(&f, Db::Create(spec())),
        Ok(AdminOutcome::Rejected(vec![
            ServerFieldProblem {
                field: "roots[0].scan_path".into(),
                problem: "must be absolute".into()
            },
            ServerFieldProblem {
                field: "schedule".into(),
                problem: "not a schedule".into()
            },
        ]))
    );
    // a 400 without field problems is a plain invalid request
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/admin/databases",
        400,
        json!({"code": "invalid_request"}),
    );
    assert_eq!(
        databases(&f, Db::Create(spec())),
        Err(AdminFailure::Invalid)
    );
}

#[test]
fn database_conflicts_are_told_apart() {
    for (code, expected) in [
        ("database_exists", AdminFailure::DatabaseExists),
        ("update_already_running", AdminFailure::UpdateRunning),
        ("database_busy", AdminFailure::DatabaseBusy),
        ("something_else", AdminFailure::ServerError),
    ] {
        let f = signed_in_fixture();
        f.server.reply(
            Method::Post,
            "/api/v1/admin/databases/main/update",
            409,
            json!({"code": code}),
        );
        assert_eq!(
            databases(
                &f,
                Db::TriggerUpdate {
                    name: "main".into()
                }
            ),
            Err(expected),
            "{code}"
        );
    }
}

#[test]
fn triggering_an_update_reads_the_accepted_state() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/admin/databases/main/update",
        202,
        json!({"state": "queued"}),
    );
    assert_eq!(
        databases(
            &f,
            Db::TriggerUpdate {
                name: "main".into()
            }
        ),
        Ok(AdminOutcome::UpdateStarted(ServerUpdateState::Queued))
    );
}

#[test]
fn the_update_history_reads_results_and_errors() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/admin/databases/main/updates",
        200,
        json!([
            {"started": 300, "finished": 303, "duration_ms": 3000, "trigger": "manual",
             "state": "succeeded", "entries": 10, "error_count": 2, "excluded_dirs": 312,
             "errors": [{"path": "/scan/main/x", "message": "permission denied"}],
             "failure": null, "error_list": true},
            // an older Server says nothing about the Error list
            {"started": 200, "finished": 201, "duration_ms": 900, "trigger": "schedule",
             "state": "failed", "entries": null, "error_count": 0, "errors": [],
             "failure": "root is missing"},
        ]),
    );
    assert_eq!(
        databases(
            &f,
            Db::History {
                name: "main".into()
            }
        ),
        Ok(AdminOutcome::ServerUpdateHistory {
            name: "main".into(),
            records: vec![
                ServerUpdateRecord {
                    started: 300,
                    finished: 303,
                    duration_ms: 3000,
                    trigger: ServerUpdateTrigger::Manual,
                    error_list: true,
                    outcome: ServerUpdateOutcome::Succeeded {
                        entries: 10,
                        error_count: 2,
                        excluded_dirs: 312,
                        errors: vec![ServerPathProblem {
                            path: "/scan/main/x".into(),
                            message: "permission denied".into()
                        }],
                    },
                },
                ServerUpdateRecord {
                    started: 200,
                    finished: 201,
                    duration_ms: 900,
                    trigger: ServerUpdateTrigger::Schedule,
                    error_list: false,
                    outcome: ServerUpdateOutcome::Failed {
                        why: "root is missing".into()
                    },
                },
            ],
        })
    );
}

#[test]
fn suggested_remap_rules_are_replaced_as_a_set() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/databases/main/remap-suggestions",
        200,
        json!({"database": "main", "rules": []}),
    );
    let set = Db::SetRemapSuggestions {
        name: "main".into(),
        rules: vec![ServerRemapSuggestion {
            from: "/pub/main".into(),
            to: "/mnt/main".into(),
        }],
    };
    assert_eq!(databases(&f, set.clone()), Ok(AdminOutcome::Done));
    assert_eq!(
        f.server.seen()[0].body,
        Some(json!({"rules": [{"from": "/pub/main", "to": "/mnt/main"}]}))
    );
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/databases/main/remap-suggestions",
        400,
        json!({"code": "invalid_remap_suggestions", "args": {"errors": [
            {"field": "rules[0].from", "problem": "outside every Root"}]}}),
    );
    assert_eq!(
        databases(&f, set),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "rules[0].from".into(),
            problem: "outside every Root".into()
        }]))
    );
}

#[test]
fn database_names_are_percent_encoded_in_the_path() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Delete,
        "/api/v1/admin/databases/a%20b",
        204,
        Value::Null,
    );
    assert_eq!(
        databases(&f, Db::Delete { name: "a b".into() }),
        Ok(AdminOutcome::Done)
    );
}

#[test]
fn admin_lists_and_revokes_tokens_and_sessions() {
    use locate64_core::settings_window::{CredentialAction as C, ListedSession, ListedToken};
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/users/ann/tokens",
        200,
        json!([{"id": 4, "name": "phone", "created": 1800000000}]),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::Credentials(C::ListTokens { user: "ann".into() })
        ),
        Ok(AdminOutcome::Tokens(vec![ListedToken {
            id: 4,
            name: "phone".into(),
            created: 1800000000
        }]))
    );
    f.server.reply(
        Method::Get,
        "/api/v1/users/ann/sessions",
        200,
        json!([{"id": 9, "expires": 1800001000}]),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::Credentials(C::ListSessions { user: "ann".into() })
        ),
        Ok(AdminOutcome::Sessions(vec![ListedSession {
            id: 9,
            expires: 1800001000
        }]))
    );
    f.server.reply(
        Method::Delete,
        "/api/v1/users/ann/tokens/4",
        204,
        json!(null),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::Credentials(C::RevokeToken {
                user: "ann".into(),
                id: 4
            })
        ),
        Ok(AdminOutcome::Done)
    );
    f.server.reply(
        Method::Delete,
        "/api/v1/users/ann/sessions/9",
        204,
        json!(null),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::Credentials(C::EndSession {
                user: "ann".into(),
                id: 9
            })
        ),
        Ok(AdminOutcome::Done)
    );
    let seen = f.server.seen();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|r| r.token == "l64_tok"));
}

#[test]
fn admin_makes_a_sign_in_link_and_maps_the_failures() {
    use locate64_core::settings_window::CredentialAction as C;
    let make = AdminAction::Credentials(C::CreateSignInLink { user: "ann".into() });
    let cases = [
        (
            201,
            json!({"path": "/api/v1/sign-in/abc", "expires": 1800000900}),
            Ok(AdminOutcome::SignInLink {
                url: None,
                path: "/api/v1/sign-in/abc".into(),
                expires: 1800000900,
            }),
        ),
        (
            409,
            json!({"code": "admin_protected"}),
            Err(AdminFailure::AdminProtected),
        ),
        (404, json!(null), Err(AdminFailure::NotFound)),
        (403, json!(null), Err(AdminFailure::NotAllowed)),
        (401, json!(null), Err(AdminFailure::NotSignedIn)),
        // a link without its path is not a link
        (201, json!({"expires": 1}), Err(AdminFailure::ServerError)),
    ];
    for (status, body, expected) in cases {
        let f = signed_in_fixture();
        f.server
            .reply(Method::Post, "/api/v1/users/ann/sign-in-link", status, body);
        assert_eq!(admin(&f, make.clone()), expected, "status {status}");
    }
    let f = signed_in_fixture();
    assert_eq!(admin(&f, make), Err(AdminFailure::Unreachable));
}

#[test]
fn admin_credential_calls_escape_the_user_name() {
    use locate64_core::settings_window::CredentialAction as C;
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/users/a%20b%2Fc/tokens",
        200,
        json!([]),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::Credentials(C::ListTokens {
                user: "a b/c".into()
            })
        ),
        Ok(AdminOutcome::Tokens(vec![]))
    );
}

fn one(events: Vec<Ev>) -> Ev {
    match <[Ev; 1]>::try_from(events) {
        Ok([event]) => event,
        Err(other) => panic!("expected one answer, got {other:?}"),
    }
}

#[test]
fn a_server_lookup_reads_guest_access_and_sends_no_credentials() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/server-info",
        200,
        json!({"name": "h", "version": "1", "guest_access": true, "guest_has_access": false,
               "sign_in_methods": ["password"]}),
    );
    let look = || Cmd::LookUpServerInfo {
        url: URL.into(),
        pin: None,
    };
    assert_eq!(
        one(f.host.execute(look())),
        Ev::ServerInfoReceived {
            url: URL.into(),
            result: Ok(ServerInfo::password_only(true)),
        }
    );
    assert!(f.server.seen().iter().all(|r| r.token.is_empty()));
    // the sign-in methods it lists are what the dialog offers; one that lists none takes a password
    let o = signed_in_fixture();
    o.server.reply(
        Method::Get,
        "/api/v1/server-info",
        200,
        json!({"guest_access": false, "sign_in_methods": ["oidc"]}),
    );
    assert_eq!(
        one(o.host.execute(look())),
        Ev::ServerInfoReceived {
            url: URL.into(),
            result: Ok(ServerInfo {
                guest_access: false,
                password: false,
                sso: true
            }),
        }
    );
    let o = signed_in_fixture();
    o.server.reply(
        Method::Get,
        "/api/v1/server-info",
        200,
        json!({"guest_access": false}),
    );
    assert_eq!(
        one(o.host.execute(look())),
        Ev::ServerInfoReceived {
            url: URL.into(),
            result: Ok(ServerInfo::password_only(false)),
        }
    );
    // an older Server, or one that is down, withdraws the offer
    let g = fixture();
    assert_eq!(
        one(g.host.execute(look())),
        Ev::ServerInfoReceived {
            url: URL.into(),
            result: Err(ConnectionFailure::Unreachable),
        }
    );
    g.server
        .reply(Method::Get, "/api/v1/server-info", 404, Value::Null);
    assert_eq!(
        one(g.host.execute(look())),
        Ev::ServerInfoReceived {
            url: URL.into(),
            result: Err(ConnectionFailure::Unreachable),
        }
    );
}

fn connect_as_guest(f: &Fixture) -> Ev {
    one(f.host.execute(Cmd::ConnectAsGuest {
        url: URL.into(),
        pin: None,
    }))
}

#[test]
fn connecting_as_the_guest_needs_no_token_and_stores_nothing() {
    let f = fixture();
    f.server
        .reply(Method::Get, "/api/v1/user", 200, json!({"guest": true}));
    assert_eq!(
        connect_as_guest(&f),
        Ev::GuestSignInSucceeded { url: URL.into() }
    );
    let seen = f.server.seen();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].token.is_empty() && seen[0].cookie.is_none());
    assert_eq!(f.keychain.get(URL).unwrap(), None);
}

#[test]
fn connecting_as_the_guest_tells_the_failures_apart() {
    let failed = |reason| Ev::SignInFailed { reason };
    let f = fixture();
    assert_eq!(connect_as_guest(&f), failed(SignInFailure::Unreachable));
    f.server
        .reply(Method::Get, "/api/v1/user", 401, Value::Null);
    assert_eq!(connect_as_guest(&f), failed(SignInFailure::GuestAccessOff));
    let g = fixture();
    g.server.reply(
        Method::Get,
        "/api/v1/user",
        200,
        json!({"username": "ann", "is_admin": false}),
    );
    assert_eq!(connect_as_guest(&g), failed(SignInFailure::ServerError));
    let h = fixture();
    h.server
        .reply(Method::Get, "/api/v1/user", 500, Value::Null);
    assert_eq!(connect_as_guest(&h), failed(SignInFailure::ServerError));
}

fn guest_tested(f: &Fixture) -> Result<ConnectionInfo, ConnectionFailure> {
    match one(f.host.execute(Cmd::TestGuestConnection {
        url: URL.into(),
        pin: None,
    })) {
        Ev::GuestConnectionTested { url, result } => {
            assert_eq!(url, URL);
            result
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_guest_connection_test_reports_the_version_and_no_user() {
    let f = fixture();
    f.keychain.set(URL, "l64_stale").unwrap();
    f.server.reply(
        Method::Get,
        "/api/v1/version",
        200,
        json!({"version": "1.2"}),
    );
    f.server
        .reply(Method::Get, "/api/v1/user", 200, json!({"guest": true}));
    assert_eq!(
        guest_tested(&f),
        Ok(ConnectionInfo {
            version: Some("1.2".into()),
            username: String::new(),
            is_admin: false,
        })
    );
    // a stale token in the keychain is never sent
    assert!(f.server.seen().iter().all(|r| r.token.is_empty()));
    let g = fixture();
    g.server.reply(
        Method::Get,
        "/api/v1/version",
        200,
        json!({"version": "1.2"}),
    );
    g.server
        .reply(Method::Get, "/api/v1/user", 401, Value::Null);
    assert_eq!(guest_tested(&g), Err(ConnectionFailure::Unauthorized));
    let h = fixture();
    assert_eq!(guest_tested(&h), Err(ConnectionFailure::Unreachable));
}

#[test]
fn guest_rules_use_the_guest_endpoints() {
    let f = signed_in_fixture();
    let guest = |action| access(&f, action);
    f.server.reply(
        Method::Get,
        "/api/v1/guest/rules",
        200,
        json!([{"id": 4, "database": "main", "path": "/p", "effect": "allow", "permission": "metadata"}]),
    );
    assert_eq!(
        guest(AccessAction::ListRules {
            who: AccessPrincipal::Guest
        }),
        Ok(AdminOutcome::Rules(vec![ListedRule {
            id: 4,
            rule: RuleSpec {
                database: "main".into(),
                path: Some("/p".into()),
                effect: AccessEffect::Allow,
                permission: AccessPermission::Metadata,
            }
        }]))
    );
    f.server
        .reply(Method::Post, "/api/v1/guest/rules", 201, json!({"id": 5}));
    assert_eq!(
        guest(AccessAction::AddRule {
            who: AccessPrincipal::Guest,
            rule: rule_spec(Some("/r/x")),
        }),
        Ok(AdminOutcome::Done)
    );
    f.server
        .reply(Method::Put, "/api/v1/guest/rules/5", 200, json!({"id": 5}));
    assert_eq!(
        guest(AccessAction::ReplaceRule {
            who: AccessPrincipal::Guest,
            id: 5,
            rule: rule_spec(None),
        }),
        Ok(AdminOutcome::Done)
    );
    f.server
        .reply(Method::Delete, "/api/v1/guest/rules/5", 204, Value::Null);
    assert_eq!(
        guest(AccessAction::DeleteRule {
            who: AccessPrincipal::Guest,
            id: 5
        }),
        Ok(AdminOutcome::Done)
    );
    f.server.reply(
        Method::Get,
        "/api/v1/guest/effective-rules?database=a%20b",
        200,
        json!([{"database": "a b", "access": "full", "allow": [], "deny": [], "entries": 2}]),
    );
    assert_eq!(
        guest(AccessAction::Preview {
            who: AccessPrincipal::Guest,
            database: Some("a b".into()),
        }),
        Ok(AdminOutcome::Preview(vec![DatabasePreview {
            database: "a b".into(),
            access: PreviewAccess::Full,
            allow: vec![],
            deny: vec![],
            entries: Some(2),
        }]))
    );
    // every one of these is the Admin's call
    assert!(f.server.seen().iter().all(|r| r.token == "l64_tok"));
}

#[test]
fn the_guest_access_switch_is_read_and_set_with_has_access() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/admin/settings/guest-access",
        200,
        json!({"enabled": true, "locked": false}),
    );
    f.server.reply(
        Method::Get,
        "/api/v1/server-info",
        200,
        json!({"guest_access": true, "guest_has_access": true}),
    );
    assert_eq!(
        admin(&f, AdminAction::GuestAccess(GuestAccessAction::Get)),
        Ok(AdminOutcome::GuestAccess {
            enabled: true,
            locked: false,
            has_access: Some(true),
        })
    );
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/settings/guest-access",
        200,
        json!({"enabled": false, "locked": false}),
    );
    f.server.reply(
        Method::Get,
        "/api/v1/server-info",
        200,
        json!({"guest_access": false, "guest_has_access": false}),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::GuestAccess(GuestAccessAction::Set { enabled: false })
        ),
        Ok(AdminOutcome::GuestAccess {
            enabled: false,
            locked: false,
            has_access: Some(false),
        })
    );
    let put = f
        .server
        .seen()
        .into_iter()
        .find(|r| r.method == Method::Put)
        .unwrap();
    assert_eq!(put.body, Some(json!({"enabled": false})));
}

#[test]
fn a_locked_guest_access_switch_and_an_unknown_has_access() {
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/settings/guest-access",
        409,
        json!({"code": "locked"}),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::GuestAccess(GuestAccessAction::Set { enabled: true })
        ),
        Err(AdminFailure::GuestAccessLocked)
    );
    // the switch is read, but server-info is not: has_access is not known
    let g = signed_in_fixture();
    g.server.reply(
        Method::Get,
        "/api/v1/admin/settings/guest-access",
        200,
        json!({"enabled": true, "locked": true}),
    );
    assert_eq!(
        admin(&g, AdminAction::GuestAccess(GuestAccessAction::Get)),
        Ok(AdminOutcome::GuestAccess {
            enabled: true,
            locked: true,
            has_access: None,
        })
    );
}

#[test]
fn the_public_url_is_read_set_cleared_and_its_refusals_mapped() {
    use locate64_core::settings_window::PublicUrlAction;
    let f = signed_in_fixture();
    f.server.reply(
        Method::Get,
        "/api/v1/admin/settings/public-url",
        200,
        json!({"public_url": "http://nas.lan", "locked": true, "warning": "http"}),
    );
    assert_eq!(
        admin(&f, AdminAction::PublicUrl(PublicUrlAction::Get)),
        Ok(AdminOutcome::PublicUrl {
            url: Some("http://nas.lan".into()),
            locked: true,
            warning_http: true,
        })
    );
    let f = signed_in_fixture();
    f.server.reply(
        Method::Put,
        "/api/v1/admin/settings/public-url",
        200,
        json!({"public_url": null, "locked": false, "warning": null}),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::PublicUrl(PublicUrlAction::Set { url: "".into() })
        ),
        Ok(AdminOutcome::PublicUrl {
            url: None,
            locked: false,
            warning_http: false,
        })
    );
    let put = f
        .server
        .seen()
        .into_iter()
        .find(|r| r.method == Method::Put)
        .unwrap();
    assert_eq!(put.body, Some(json!({"public_url": null})));
    let cases = [
        (
            400,
            json!({"code": "invalid_public_url", "args": {"reason": "scheme"}}),
            AdminFailure::PublicUrlScheme,
        ),
        (
            400,
            json!({"code": "invalid_public_url", "args": {"reason": "not_a_url"}}),
            AdminFailure::PublicUrlNotAUrl,
        ),
        (
            400,
            json!({"code": "invalid_public_url", "args": {"reason": "query_or_fragment"}}),
            AdminFailure::PublicUrlQueryOrFragment,
        ),
        (
            409,
            json!({"code": "locked"}),
            AdminFailure::PublicUrlLocked,
        ),
    ];
    for (status, body, expected) in cases {
        let f = signed_in_fixture();
        f.server.reply(
            Method::Put,
            "/api/v1/admin/settings/public-url",
            status,
            body,
        );
        assert_eq!(
            admin(
                &f,
                AdminAction::PublicUrl(PublicUrlAction::Set { url: "x".into() })
            ),
            Err(expected)
        );
    }
}

#[test]
fn a_sign_in_link_on_the_public_url_is_returned_complete() {
    use locate64_core::settings_window::CredentialAction as C;
    let f = signed_in_fixture();
    f.server.reply(
        Method::Post,
        "/api/v1/users/ann/sign-in-link",
        201,
        json!({"path": "/api/v1/sign-in/abc", "url": "https://x.test/api/v1/sign-in/abc", "expires": 5}),
    );
    assert_eq!(
        admin(
            &f,
            AdminAction::Credentials(C::CreateSignInLink { user: "ann".into() })
        ),
        Ok(AdminOutcome::SignInLink {
            path: "/api/v1/sign-in/abc".into(),
            url: Some("https://x.test/api/v1/sign-in/abc".into()),
            expires: 5,
        })
    );
}

fn sync_fetch_cmd() -> Cmd {
    Cmd::FetchSyncDatabases {
        server: URL.into(),
        request: 4,
        storage: TokenStorage::Keychain,
        pin: None,
    }
}

#[test]
fn fetching_the_sync_databases_reports_name_size_and_folded_names() {
    use locate64_core::settings_window::SyncDatabaseInfo;
    let f = fixture();
    f.keychain.set(URL, "tok").unwrap();
    f.server.reply(
        Method::Get,
        "/api/v1/databases",
        200,
        json!([
            {"name": "docs", "transform": "accent-folding", "export_size": 1536, "has_folded_names": true},
            {"name": "media", "transform": null, "export_size": null, "has_folded_names": null},
            {"name": "built", "transform": null, "export_size": 9, "has_folded_names": false},
        ]),
    );
    let events = f.host.execute(sync_fetch_cmd());
    assert_eq!(
        events,
        vec![Ev::SyncDatabasesReported {
            server: URL.into(),
            request: 4,
            result: Ok(vec![
                SyncDatabaseInfo {
                    name: "docs".into(),
                    export_size: Some(1536),
                    has_folded_names: Some(true),
                    has_transform: true,
                },
                SyncDatabaseInfo {
                    name: "media".into(),
                    export_size: None,
                    has_folded_names: None,
                    has_transform: false,
                },
                SyncDatabaseInfo {
                    name: "built".into(),
                    export_size: Some(9),
                    has_folded_names: Some(false),
                    has_transform: false,
                },
            ]),
        }]
    );
    let seen = f.server.seen();
    assert_eq!(seen[0].token, "tok");
}

#[test]
fn fetching_the_sync_databases_reports_why_it_failed() {
    use locate64_core::settings_window::ServerListFailure as Failure;
    let f = fixture();
    let failed = |f: &Fixture| match f.host.execute(sync_fetch_cmd()).as_slice() {
        [Ev::SyncDatabasesReported { result: Err(e), .. }] => *e,
        other => panic!("{other:?}"),
    };
    assert_eq!(failed(&f), Failure::NotSignedIn);
    f.keychain.set(URL, "tok").unwrap();
    assert_eq!(failed(&f), Failure::Unreachable);
    f.server
        .reply(Method::Get, "/api/v1/databases", 500, Value::Null);
    assert_eq!(failed(&f), Failure::Status(500));
    // each answer is scripted in a Server of its own: the first one counts
    for (status, body, expected) in [
        (401, Value::Null, Failure::NotSignedIn),
        // an answer that is no list is no list of zero Databases
        (200, json!({"oops": 1}), Failure::Unreachable),
    ] {
        let f = fixture();
        f.keychain.set(URL, "tok").unwrap();
        f.server
            .reply(Method::Get, "/api/v1/databases", status, body);
        assert_eq!(failed(&f), expected);
    }
}

#[test]
fn deleting_a_synced_index_removes_that_users_index_of_that_database_only() {
    use locate64_core::SyncedStorage;
    let f = fixture();
    let root = f.dir.path().join("sync");
    let host = f.host.with_sync_dir(root.clone());
    let server = SyncedStorage::new(root).server(URL, None);
    let put = |user: &str, database: &str| {
        let path = server.state(user, database).path().to_path_buf();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
        path
    };
    let (docs, media, others) = (put("ann", "docs"), put("ann", "media"), put("bob", "docs"));
    let events = host.execute(Cmd::DeleteSyncedIndex {
        url: URL.into(),
        username: "ann".into(),
        pin: None,
        database: "docs".into(),
    });
    assert!(events.is_empty());
    assert!(!docs.exists());
    assert!(media.exists());
    assert!(others.exists());
    // one that was never synced is not an error
    host.execute(Cmd::DeleteSyncedIndex {
        url: URL.into(),
        username: "ann".into(),
        pin: None,
        database: "never".into(),
    });
}

fn delete_cmd(database: &str) -> Cmd {
    Cmd::DeleteSyncedIndex {
        url: URL.into(),
        username: "ann".into(),
        pin: None,
        database: database.into(),
    }
}

#[test]
fn a_database_name_that_is_a_path_deletes_nothing_and_says_so() {
    let f = fixture();
    let root = f.dir.path().join("sync");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(f.dir.path().join("keep.txt"), b"x").unwrap();
    let host = f.host.with_sync_dir(root);
    for name in ["../x", "a/b", ""] {
        assert_eq!(
            host.execute(delete_cmd(name)),
            vec![Ev::SyncIndexDeletionFailed {
                server: URL.into(),
                database: name.into()
            }],
            "{name:?}"
        );
    }
    assert!(f.dir.path().join("keep.txt").exists());
}

#[test]
fn a_deletion_that_fails_is_reported() {
    use locate64_core::SyncedStorage;
    let f = fixture();
    let root = f.dir.path().join("sync");
    let server = SyncedStorage::new(root.clone()).server(URL, None);
    // a directory where the state file should be cannot be removed as a file
    let state = server.state("ann", "docs").path().to_path_buf();
    std::fs::create_dir_all(state.join("inside")).unwrap();
    let host = f.host.with_sync_dir(root);
    assert_eq!(
        host.execute(delete_cmd("docs")),
        vec![Ev::SyncIndexDeletionFailed {
            server: URL.into(),
            database: "docs".into()
        }]
    );
}

#[test]
fn deleting_a_synced_index_makes_the_running_coordinator_let_go_of_it_first() {
    use locate64_core::SyncedDatabaseDef;
    use locate64_core::SyncedStorage;
    use locate64_core::search_window::SearchWindowEvent;
    use locate64_gui::sync_host::SyncService;
    use locate64_gui::update_host::ServerLink;
    let f = fixture();
    let root = f.dir.path().join("sync");
    let heard: Arc<Mutex<Vec<SearchWindowEvent>>> = Arc::default();
    let sink = heard.clone();
    let marked = SyncedDatabaseDef {
        database: "docs".into(),
        folded_names: true,
        automatic: false,
    };
    let service = SyncService::new(
        ServerLink {
            url: URL.into(),
            token: "tok".into(),
        },
        "ann",
        SyncedStorage::new(root.clone()).server(URL, None),
        vec![marked.clone()],
        Arc::new(f.server.clone()),
        Box::new(move |e| sink.lock().unwrap().push(e)),
    )
    .with_runner(Arc::new(|_job| {}));
    let services = vec![service.clone()];
    let config_before = current_config(&f);
    let host = f
        .host
        .with_sync_dir(root)
        .with_sync_services(Arc::new(move || services.clone()));
    let source = locate64_core::server_source_id(URL, "docs");
    assert!(service.request_source(&source));

    host.execute(delete_cmd("docs"));
    assert_eq!(
        heard.lock().unwrap().last(),
        Some(&SearchWindowEvent::LastSyncedChanged {
            source: source.clone(),
            age_secs: None
        })
    );
    assert!(!service.request_source(&source), "blocked");
    // another User's coordinator of the same Server is not touched
    let other = Cmd::DeleteSyncedIndex {
        url: URL.into(),
        username: "bob".into(),
        pin: None,
        database: "docs".into(),
    };
    let before = heard.lock().unwrap().len();
    host.execute(other);
    assert_eq!(heard.lock().unwrap().len(), before);

    // the config marks it again: it syncs again
    let text = format!(
        "[servers.\"{URL}\"]\nusername = \"ann\"\ntoken_id = 1\ntoken_storage = \"file\"\n\n[servers.\"{URL}\".synced.docs]\n"
    );
    host.execute(Cmd::WriteConfig {
        id: 1,
        base: config_before,
        text,
    });
    assert!(service.request_source(&source));
}

/// A coordinator of ann's Synced indexes that records nothing; its runner
/// does not run.
fn ann_service(
    f: &Fixture,
    root: &std::path::Path,
) -> (
    Arc<locate64_gui::sync_host::SyncService>,
    locate64_core::search_window::SourceId,
) {
    use locate64_core::{SyncedDatabaseDef, SyncedStorage};
    use locate64_gui::sync_host::SyncService;
    use locate64_gui::update_host::ServerLink;
    let service = SyncService::new(
        ServerLink {
            url: URL.into(),
            token: "tok".into(),
        },
        "ann",
        SyncedStorage::new(root.to_path_buf()).server(URL, None),
        vec![SyncedDatabaseDef {
            database: "docs".into(),
            folded_names: true,
            automatic: false,
        }],
        Arc::new(f.server.clone()),
        Box::new(|_| {}),
    )
    .with_runner(Arc::new(|_job| {}));
    (service, locate64_core::server_source_id(URL, "docs"))
}

fn marking_config(url: &str) -> String {
    format!(
        "[servers.\"{url}\"]\nusername = \"ann\"\ntoken_id = 1\ntoken_storage = \"file\"\n\n[servers.\"{url}\".synced.docs]\n"
    )
}

#[test]
fn a_file_that_marks_the_database_stops_its_deletion() {
    use locate64_core::SyncedStorage;
    // the file as typed, and as another spelling of the Server's URL
    for url in [URL.to_string(), format!("{}/", URL.to_uppercase())] {
        let f = fixture();
        let root = f.dir.path().join("sync");
        let state = SyncedStorage::new(root.clone())
            .server(URL, None)
            .state("ann", "docs")
            .path()
            .to_path_buf();
        std::fs::create_dir_all(state.parent().unwrap()).unwrap();
        std::fs::write(&state, b"x").unwrap();
        let (service, source) = ann_service(&f, &root);
        std::fs::write(f.dir.path().join("config.toml"), marking_config(&url)).unwrap();
        let services = vec![service.clone()];
        let host = f
            .host
            .with_sync_dir(root)
            .with_sync_services(Arc::new(move || services.clone()));
        assert_eq!(
            host.execute(delete_cmd("docs")),
            vec![Ev::SyncIndexDeletionFailed {
                server: URL.into(),
                database: "docs".into()
            }],
            "{url}"
        );
        assert!(state.exists(), "{url}");
        assert!(service.request_source(&source), "not blocked: {url}");
    }
}

#[test]
fn a_file_that_does_not_mark_it_or_cannot_be_read_does_not_stop_the_deletion() {
    use locate64_core::SyncedStorage;
    let other_user = marking_config(URL).replace("ann", "bob");
    let unmarked = marking_config(URL).replace(".synced.docs", ".synced.media");
    for text in [
        Some(other_user),
        Some(unmarked),
        Some("[[".to_string()),
        None,
    ] {
        let f = fixture();
        let root = f.dir.path().join("sync");
        let state = SyncedStorage::new(root.clone())
            .server(URL, None)
            .state("ann", "docs")
            .path()
            .to_path_buf();
        std::fs::create_dir_all(state.parent().unwrap()).unwrap();
        std::fs::write(&state, b"x").unwrap();
        if let Some(text) = &text {
            std::fs::write(f.dir.path().join("config.toml"), text).unwrap();
        }
        let host = f.host.with_sync_dir(root);
        assert!(host.execute(delete_cmd("docs")).is_empty(), "{text:?}");
        assert!(!state.exists(), "{text:?}");
    }
}

#[test]
fn a_bad_remap_rule_elsewhere_in_the_config_does_not_keep_a_block_up() {
    let f = fixture();
    let root = f.dir.path().join("sync");
    let (service, source) = ann_service(&f, &root);
    let services = vec![service.clone()];
    let config_before = current_config(&f);
    let host = f
        .host
        .with_sync_dir(root)
        .with_sync_services(Arc::new(move || services.clone()));
    host.execute(delete_cmd("docs"));
    assert!(!service.request_source(&source), "blocked");
    let text = format!(
        "{}\n[[servers.\"{URL}\".remap]]\nfrom = \"\"\nto = \"/x\"\n",
        marking_config(URL)
    );
    host.execute(Cmd::WriteConfig {
        id: 1,
        base: config_before,
        text,
    });
    assert!(service.request_source(&source), "unblocked");
}

#[test]
fn a_mark_that_returns_by_a_change_of_the_file_unblocks_the_database() {
    let f = fixture();
    let root = f.dir.path().join("sync");
    let config = f.dir.path().join("config.toml");
    let (service, source) = ann_service(&f, &root);
    let services = vec![service.clone()];
    let host = f
        .host
        .with_sync_dir(root)
        .with_sync_services(Arc::new(move || services.clone()));
    host.execute(delete_cmd("docs"));
    assert!(!service.request_source(&source), "blocked");
    // a hand edit or the CLI: nobody told this host to write it
    host.config_changed();
    assert!(!service.request_source(&source), "the file has no mark yet");
    std::fs::write(&config, marking_config(URL)).unwrap();
    host.config_changed();
    assert!(service.request_source(&source), "unblocked");
}

// ---- schedule: `locate64 schedule ...` through a scripted runner ----

use locate64_core::settings_window::{ScheduleFailure, ScheduleSetting, ScheduleStatus};
use locate64_gui::settings_schedule::ScheduleRunner;

/// Answers each `locate64 schedule` call from a queue and records the arguments.
#[derive(Clone, Default)]
struct FakeScheduler {
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    answers: Arc<Mutex<Vec<Result<String, String>>>>,
}

impl FakeScheduler {
    fn answering(answer: Result<&str, &str>) -> FakeScheduler {
        let f = FakeScheduler::default();
        f.answers
            .lock()
            .unwrap()
            .push(answer.map(String::from).map_err(String::from));
        f
    }
    fn seen(&self) -> Vec<Vec<String>> {
        self.seen.lock().unwrap().clone()
    }
}

impl ScheduleRunner for FakeScheduler {
    fn run(&self, args: &[String]) -> Result<String, String> {
        self.seen.lock().unwrap().push(args.to_vec());
        self.answers.lock().unwrap().remove(0)
    }
}

fn with_scheduler(answer: Result<&str, &str>) -> (SettingsHost, FakeScheduler) {
    let scheduler = FakeScheduler::answering(answer);
    let host = fixture().host.with_scheduler(Arc::new(scheduler.clone()));
    (host, scheduler)
}

#[test]
fn installing_a_daily_schedule_runs_schedule_install_daily() {
    let (host, scheduler) = with_scheduler(Ok("schedule installed: daily 03:05\n"));
    let events = host.execute(Cmd::InstallSchedule {
        schedule: ScheduleSetting::Daily { hour: 3, minute: 5 },
    });
    assert_eq!(events, vec![Ev::ScheduleChanged { result: Ok(()) }]);
    assert_eq!(scheduler.seen(), vec![vec!["install", "--daily", "03:05"]]);
}

#[test]
fn installing_an_interval_runs_schedule_install_every() {
    let (host, scheduler) = with_scheduler(Ok(""));
    host.execute(Cmd::InstallSchedule {
        schedule: ScheduleSetting::EveryHours(6),
    });
    assert_eq!(scheduler.seen(), vec![vec!["install", "--every", "6h"]]);
}

#[test]
fn a_failed_install_reports_the_problem() {
    let (host, _) = with_scheduler(Err("schtasks refused"));
    let events = host.execute(Cmd::InstallSchedule {
        schedule: ScheduleSetting::EveryHours(6),
    });
    assert_eq!(
        events,
        vec![Ev::ScheduleChanged {
            result: Err(ScheduleFailure {
                problem: "schtasks refused".into()
            })
        }]
    );
}

#[test]
fn removing_runs_schedule_remove() {
    let (host, scheduler) = with_scheduler(Ok("schedule removed\n"));
    let events = host.execute(Cmd::RemoveSchedule);
    assert_eq!(events, vec![Ev::ScheduleChanged { result: Ok(()) }]);
    assert_eq!(scheduler.seen(), vec![vec!["remove"]]);
}

#[test]
fn status_of_an_installed_timer_is_parsed() {
    let out = "installed\nschedule: daily 03:00\ntimer: enabled, active\nlast run: -\n\
               next run: 2026-12-05 03:00\nlast result: (no log yet)\nlog: /x/update.log\n";
    let (host, scheduler) = with_scheduler(Ok(out));
    let events = host.execute(Cmd::QuerySchedule);
    assert_eq!(scheduler.seen(), vec![vec!["status"]]);
    assert_eq!(
        events,
        vec![Ev::ScheduleStatusReported {
            result: Ok(Some(ScheduleStatus {
                schedule: Some(ScheduleSetting::Daily { hour: 3, minute: 0 }),
                timer: Some("enabled, active".into()),
                last_run: None,
                next_run: Some("2026-12-05 03:00".into()),
                last_result: None,
            }))
        }]
    );
}

#[test]
fn status_keeps_a_real_last_result() {
    let out = "installed\nschedule: every 6h\ntimer: -\nlast run: -\nnext run: -\n\
               last result: 2026-12-04 ok: 10 entries\nlog: x\n";
    let (host, _) = with_scheduler(Ok(out));
    let events = host.execute(Cmd::QuerySchedule);
    let Ev::ScheduleStatusReported {
        result: Ok(Some(s)),
    } = &events[0]
    else {
        panic!("{events:?}")
    };
    assert_eq!(s.last_result.as_deref(), Some("2026-12-04 ok: 10 entries"));
    assert_eq!(s.timer, None);
}

#[test]
fn status_not_installed_is_none() {
    let (host, _) = with_scheduler(Ok("not installed\n"));
    assert_eq!(
        host.execute(Cmd::QuerySchedule),
        vec![Ev::ScheduleStatusReported { result: Ok(None) }]
    );
}

#[test]
fn without_a_runner_every_schedule_command_still_answers_once() {
    let host = fixture().host;
    assert!(matches!(
        host.execute(Cmd::QuerySchedule).as_slice(),
        [Ev::ScheduleStatusReported { result: Err(_) }]
    ));
    assert!(matches!(
        host.execute(Cmd::RemoveSchedule).as_slice(),
        [Ev::ScheduleChanged { result: Err(_) }]
    ));
}

// ---- schedule: the section's lines and the event its controls send ----

use locate64_core::settings_window::{CloseAnswer, ScheduleRequest};
use locate64_gui::settings_schedule::{ScheduleMode, block, fields, prefill, request};

fn schedule_window(backend: bool) -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            schedule_backend: backend,
            ..Platform::default()
        },
    )
    .unwrap()
}

#[test]
fn a_host_without_a_timer_backend_says_why_and_offers_no_controls() {
    let b = block(&schedule_window(false).view());
    assert_eq!(
        b.unavailable,
        "This system has no scheduler the Update timer could use."
    );
    assert!(!b.controls);
}

#[test]
fn the_section_reports_the_timers_state_after_the_answer() {
    let mut w = schedule_window(true);
    w.send(Ev::ScheduleStatusRequested);
    assert_eq!(block(&w.view()).status, "Checking the timer\u{2026}");
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    let b = block(&w.view());
    assert!(b.controls);
    assert_eq!(b.status, "No timer is installed.");
    assert!(!b.remove_enabled);
    w.send(Ev::ScheduleStatusRequested);
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(ScheduleStatus {
            schedule: Some(ScheduleSetting::EveryHours(6)),
            timer: Some("Ready".into()),
            last_run: None,
            next_run: Some("2026-12-05 03:00".into()),
            last_result: None,
        })),
    });
    let b = block(&w.view());
    assert_eq!(
        b.status,
        "Timer installed: every 6h (Ready)\nLast run: unknown\nNext run: 2026-12-05 03:00\nLast result: no result yet"
    );
    assert!(b.remove_enabled);
}

#[test]
fn the_field_shows_the_typed_text_when_it_is_drawn_again() {
    let mut w = schedule_window(true);
    let installed = ScheduleStatus {
        schedule: Some(ScheduleSetting::Daily { hour: 3, minute: 0 }),
        timer: None,
        last_run: None,
        next_run: None,
        last_result: None,
    };
    let mut prefilled = None;
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(installed)),
    });
    assert_eq!(
        fields(&w.view(), &mut prefilled),
        Some((ScheduleMode::Daily, "03:00".into()))
    );
    // once: the mode chosen since is not put back
    assert_eq!(fields(&w.view(), &mut prefilled), None);
    let typed = ScheduleRequest::EveryHours { hours: "5".into() };
    w.send(Ev::ScheduleTextEdited { request: typed });
    for _ in 0..2 {
        assert_eq!(
            fields(&w.view(), &mut prefilled),
            Some((ScheduleMode::EveryHours, "5".into()))
        );
    }
    // dropped: the installed schedule is back
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert_eq!(
        fields(&w.view(), &mut prefilled),
        Some((ScheduleMode::Daily, "03:00".into()))
    );
}

#[test]
fn a_mode_chosen_brings_a_text_that_fits_it_into_the_field() {
    let mut w = schedule_window(true);
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(ScheduleStatus {
            schedule: Some(ScheduleSetting::Daily { hour: 4, minute: 0 }),
            timer: None,
            last_run: None,
            next_run: None,
            last_result: None,
        })),
    });
    let mut prefilled = None;
    fields(&w.view(), &mut prefilled);
    // what the chooser sends: its mode, with the text the field still has
    for (mode, had, brings) in [
        (ScheduleMode::EveryHours, "04:00", "6"),
        (ScheduleMode::Daily, "6", "04:00"),
    ] {
        w.send(Ev::ScheduleModeChosen {
            request: request(mode, had),
        });
        assert_eq!(
            fields(&w.view(), &mut prefilled),
            Some((mode, brings.into()))
        );
    }
}

#[test]
fn a_committed_text_is_not_replaced_by_the_schedule_it_replaces() {
    let mut w = schedule_window(true);
    let daily = |hour| ScheduleStatus {
        schedule: Some(ScheduleSetting::Daily { hour, minute: 0 }),
        timer: None,
        last_run: None,
        next_run: None,
        last_result: None,
    };
    let mut prefilled = None;
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(daily(3))),
    });
    fields(&w.view(), &mut prefilled);
    let typed = ScheduleRequest::Daily {
        time: "04:00".into(),
    };
    w.send(Ev::ScheduleTextEdited {
        request: typed.clone(),
    });
    w.send(Ev::ScheduleSetRequested { request: typed });
    assert_eq!(
        fields(&w.view(), &mut prefilled),
        Some((ScheduleMode::Daily, "04:00".into()))
    );
    // installed, the fresh status not yet in: the old one is still shown
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert_eq!(fields(&w.view(), &mut prefilled), None);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(daily(4))),
    });
    assert_eq!(
        fields(&w.view(), &mut prefilled),
        Some((ScheduleMode::Daily, "04:00".into()))
    );
}

#[test]
fn a_failed_command_shows_its_problem_and_a_refused_time_its_reason() {
    let mut w = schedule_window(true);
    w.send(Ev::ScheduleTextEdited {
        request: ScheduleRequest::Daily {
            time: "25:00".into(),
        },
    });
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Daily {
            time: "25:00".into(),
        },
    });
    assert_eq!(
        block(&w.view()).error,
        "Enter the time as HH:MM, for example 03:00."
    );
    w.send(Ev::ScheduleTextEdited {
        request: ScheduleRequest::EveryHours { hours: "5".into() },
    });
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::EveryHours { hours: "5".into() },
    });
    assert_eq!(
        block(&w.view()).error,
        "The interval must divide 24: 1, 2, 3, 4, 6, 8, 12, 24."
    );
    w.send(Ev::ScheduleTextEdited {
        request: ScheduleRequest::EveryHours { hours: "x".into() },
    });
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::EveryHours { hours: "x".into() },
    });
    assert_eq!(
        block(&w.view()).error,
        "Enter the interval as a number of hours."
    );
}

#[test]
fn the_controls_map_to_the_models_request() {
    assert_eq!(
        request(ScheduleMode::Daily, " 03:00 "),
        ScheduleRequest::Daily {
            time: " 03:00 ".into()
        }
    );
    assert_eq!(
        request(ScheduleMode::EveryHours, "6"),
        ScheduleRequest::EveryHours { hours: "6".into() }
    );
    assert_eq!(request(ScheduleMode::Off, "ignored"), ScheduleRequest::Off);
}

#[test]
fn the_controls_start_from_the_installed_schedule() {
    let status = |s| ScheduleStatus {
        schedule: Some(s),
        timer: None,
        last_run: None,
        next_run: None,
        last_result: None,
    };
    assert_eq!(
        prefill(&status(ScheduleSetting::Daily {
            hour: 4,
            minute: 30
        })),
        Some((ScheduleMode::Daily, "04:30".into()))
    );
    assert_eq!(
        prefill(&status(ScheduleSetting::EveryHours(8))),
        Some((ScheduleMode::EveryHours, "8".into()))
    );
    assert_eq!(
        prefill(&ScheduleStatus {
            schedule: None,
            ..status(ScheduleSetting::EveryHours(1))
        }),
        None
    );
}

#[test]
fn a_failed_install_shows_the_problem_in_the_section() {
    let mut w = schedule_window(true);
    w.send(Ev::ScheduleTextEdited {
        request: ScheduleRequest::Daily {
            time: "03:00".into(),
        },
    });
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Daily {
            time: "03:00".into(),
        },
    });
    w.send(Ev::ScheduleChanged {
        result: Err(ScheduleFailure {
            problem: "schtasks refused".into(),
        }),
    });
    assert_eq!(
        block(&w.view()).error,
        "The timer could not be changed: schtasks refused"
    );
}

// ---- Windows Credential Manager (a real round trip) ----

#[cfg(windows)]
#[test]
#[ignore = "settings-window/16: writes the real Credential Manager"]
fn the_credential_manager_keeps_a_token_per_url() {
    use locate64_gui::secrets_windows::WindowsKeychain;
    /// Deletes the credential even when an assertion fails.
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = WindowsKeychain.delete(&self.0);
        }
    }
    let keychain = WindowsKeychain;
    // a URL of this test only, so a real Server's token is never touched
    let url = format!("http://locate64-test-{}.invalid", std::process::id());
    let _cleanup = Cleanup(url.clone());
    assert_eq!(keychain.get(&url).unwrap(), None);
    keychain.set(&url, "l64_first").unwrap();
    assert_eq!(keychain.get(&url).unwrap().as_deref(), Some("l64_first"));
    keychain.set(&url, "l64_second").unwrap();
    assert_eq!(keychain.get(&url).unwrap().as_deref(), Some("l64_second"));
    keychain.delete(&url).unwrap();
    assert_eq!(keychain.get(&url).unwrap(), None);
    // deleting a missing one is fine
    keychain.delete(&url).unwrap();
}

#[test]
fn status_output_that_is_neither_installed_nor_not_installed_is_an_error() {
    let (host, _) = with_scheduler(Ok("something else\n"));
    assert_eq!(
        host.execute(Cmd::QuerySchedule),
        vec![Ev::ScheduleStatusReported {
            result: Err(ScheduleFailure {
                problem: "unexpected output from locate64 schedule status".into()
            })
        }]
    );
}

#[test]
fn the_mode_chooser_index_maps_both_ways() {
    assert_eq!(ScheduleMode::from_index(0), ScheduleMode::Daily);
    assert_eq!(ScheduleMode::from_index(1), ScheduleMode::EveryHours);
    assert_eq!(ScheduleMode::Daily.index(), 0);
    assert_eq!(ScheduleMode::EveryHours.index(), 1);
}

#[test]
fn a_chosen_language_is_in_the_config_the_host_wrote_and_changing_it_needs_nothing_more() {
    let f = fixture();
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::LanguageChosen(Some(
        locate64_core::search_window::Language::De,
    )));
    let mut changed = false;
    for cmd in w.drain_commands() {
        changed |= matches!(
            cmd,
            Cmd::LanguageChanged {
                language: locate64_core::search_window::Language::De
            }
        );
        assert!(
            f.host
                .execute(cmd)
                .iter()
                .all(|e| matches!(e, Ev::ConfigWritten { .. })),
            "only the config write is answered"
        );
    }
    assert!(changed);
    let text = std::fs::read_to_string(f.dir.path().join("config.toml")).unwrap();
    assert!(text.contains("language = \"de\""), "{text}");
}

#[test]
fn deleting_every_synced_index_of_a_server_keeps_other_users_and_servers() {
    use locate64_core::SyncedStorage;
    let f = fixture();
    let root = f.dir.path().join("sync");
    let host = f.host.with_sync_dir(root.clone());
    let pin = Fingerprint::parse(&"ab".repeat(32)).unwrap();
    let put = |url: &str, pin: Option<&Fingerprint>, user: &str, database: &str| {
        let path = SyncedStorage::new(root.clone())
            .server(url, pin)
            .state(user, database)
            .path()
            .to_path_buf();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
        path
    };
    let (docs, media) = (
        put(URL, Some(&pin), "ann", "docs"),
        put(URL, Some(&pin), "ann", "media"),
    );
    let (bob, unpinned, elsewhere) = (
        put(URL, Some(&pin), "bob", "docs"),
        put(URL, None, "ann", "docs"),
        put("http://other.example", None, "ann", "docs"),
    );
    let events = host.execute(Cmd::DeleteSyncedIndexes {
        url: URL.into(),
        username: "ann".into(),
        pin: Some(pin),
    });
    assert!(events.is_empty());
    assert!(!docs.exists() && !media.exists());
    assert!(bob.exists(), "another User's");
    assert!(unpinned.exists(), "the storage of another pin");
    assert!(elsewhere.exists(), "another Server's");
}

/// A coordinator of `username`'s Synced indexes of `url` whose sink calls
/// `heard` with each event it sends.
fn service_of(
    f: &Fixture,
    root: &std::path::Path,
    url: &str,
    username: &str,
    heard: impl Fn(locate64_core::search_window::SearchWindowEvent) + Send + Sync + 'static,
) -> Arc<locate64_gui::sync_host::SyncService> {
    use locate64_core::{SyncedDatabaseDef, SyncedStorage};
    use locate64_gui::sync_host::SyncService;
    use locate64_gui::update_host::ServerLink;
    SyncService::new(
        ServerLink {
            url: url.into(),
            token: "tok".into(),
        },
        username,
        SyncedStorage::new(root.to_path_buf()).server(url, None),
        vec![SyncedDatabaseDef {
            database: "docs".into(),
            folded_names: true,
            automatic: false,
        }],
        Arc::new(f.server.clone()),
        Box::new(heard),
    )
    .with_runner(Arc::new(|_job| {}))
}

fn state_path(root: &std::path::Path, url: &str, user: &str) -> PathBuf {
    locate64_core::SyncedStorage::new(root)
        .server(url, None)
        .state(user, "docs")
        .path()
        .to_path_buf()
}

fn write_state_file(path: &PathBuf) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
}

#[test]
fn deleting_every_synced_index_makes_the_running_coordinator_let_go_first() {
    let f = fixture();
    let root = f.dir.path().join("sync");
    let state = state_path(&root, URL, "ann");
    write_state_file(&state);
    // what the state file looked like when the coordinator let go
    let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
    let (sink, watched) = (seen.clone(), state.clone());
    let service = service_of(&f, &root, URL, "ann", move |_| {
        sink.lock().unwrap().push(watched.exists())
    });
    let source = locate64_core::server_source_id(URL, "docs");
    let services = vec![service.clone()];
    // the config still marks the Database: a Server is removed before its entry is
    let config_before = current_config(&f);
    let host = f
        .host
        .with_sync_dir(root)
        .with_sync_services(Arc::new(move || services.clone()));
    host.execute(Cmd::WriteConfig {
        id: 1,
        base: config_before,
        text: marking_config(URL),
    });
    assert!(service.request_source(&source));
    host.execute(Cmd::DeleteSyncedIndexes {
        url: URL.into(),
        username: "ann".into(),
        pin: None,
    });
    assert_eq!(
        *seen.lock().unwrap(),
        [true],
        "the coordinator let go once, while the state still existed"
    );
    assert!(!service.request_source(&source), "blocked");
    assert!(!state.exists());
}

#[test]
fn deleting_every_synced_index_leaves_other_users_and_servers_coordinators_alone() {
    let f = fixture();
    let root = f.dir.path().join("sync");
    write_state_file(&state_path(&root, URL, "ann"));
    let heard: Arc<Mutex<usize>> = Arc::default();
    let mut services = Vec::new();
    for (url, user) in [(URL, "bob"), ("http://other.example", "ann")] {
        let count = heard.clone();
        services.push(service_of(&f, &root, url, user, move |_| {
            *count.lock().unwrap() += 1
        }));
    }
    let sources = [
        locate64_core::server_source_id(URL, "docs"),
        locate64_core::server_source_id("http://other.example", "docs"),
    ];
    let host = f.host.with_sync_dir(root).with_sync_services(Arc::new({
        let services = services.clone();
        move || services.clone()
    }));
    host.execute(Cmd::DeleteSyncedIndexes {
        url: URL.into(),
        username: "ann".into(),
        pin: None,
    });
    assert_eq!(*heard.lock().unwrap(), 0);
    for (service, source) in services.iter().zip(&sources) {
        assert!(service.request_source(source), "not blocked");
    }
}

#[test]
fn deleting_every_synced_index_removes_its_own_chunks_and_keeps_shared_ones() {
    use locate64_core::{
        ChunkStore, ContentDefinedChunker, Entry, EntryKind, FoldedNames, Index, IndexBuilder,
        RuleSet, SavedState, SyncedStorage,
    };
    let f = fixture();
    let root = f.dir.path().join("sync");
    let server = SyncedStorage::new(&root).server(URL, None);
    let mut store = server.chunks().unwrap();
    let saved = |count: u64, store: &mut locate64_core::DirChunkStore| {
        let mut builder = IndexBuilder::new().version(1);
        builder.add(Entry {
            published_path: "/r".into(),
            kind: EntryKind::Dir,
            size: 0,
            mtime: 2,
            btime: None,
            flags: Default::default(),
        });
        for i in 0..count {
            builder.add(Entry {
                published_path: format!("/r/file-{i:05}-with-a-longer-name.dat"),
                kind: EntryKind::File,
                size: i * 7919 % 1000,
                mtime: 2,
                btime: None,
                flags: Default::default(),
            });
        }
        let index = Index::load(builder.build().unwrap()).unwrap();
        let export = index.export(&RuleSet::new().allow("/").unwrap()).unwrap();
        let list = export
            .chunk_into(&ContentDefinedChunker::new(64, 256, 1024), store)
            .unwrap();
        SavedState {
            list,
            etag: Some("\"e\"".into()),
            last_synced: 42,
            folded_names: FoldedNames::Include,
        }
    };
    let kept = saved(1500, &mut store);
    let forgotten = saved(3000, &mut store);
    let own: Vec<_> = forgotten
        .live_hashes()
        .difference(&kept.live_hashes())
        .copied()
        .collect();
    let shared: Vec<_> = forgotten
        .live_hashes()
        .intersection(&kept.live_hashes())
        .copied()
        .collect();
    assert!(
        !own.is_empty() && !shared.is_empty(),
        "the fixture needs both"
    );
    server.state("bob", "docs").save(&kept).unwrap();
    server.state("ann", "docs").save(&forgotten).unwrap();

    let host = f.host.with_sync_dir(root);
    host.execute(Cmd::DeleteSyncedIndexes {
        url: URL.into(),
        username: "ann".into(),
        pin: None,
    });

    assert!(server.databases("ann").is_empty());
    assert_eq!(server.databases("bob"), ["docs"]);
    let have: std::collections::BTreeSet<_> = store.list().unwrap().into_iter().collect();
    assert!(own.iter().all(|h| !have.contains(h)), "its own Chunks go");
    assert!(
        shared.iter().all(|h| have.contains(h)),
        "shared Chunks stay"
    );
}

mod web_links {
    use super::*;
    use locate64_core::settings_window::{
        WebLinkField, WebLinkFieldError, WebLinkProblem, WebLinkScope, WebLinkText, WebLinksFailure,
    };

    fn signed_in() -> Fixture {
        let f = fixture();
        f.keychain.set(URL, "tok").unwrap();
        f
    }

    fn links(pairs: &[(&str, &str)]) -> Vec<WebLinkText> {
        pairs
            .iter()
            .map(|(p, u)| WebLinkText::new(*p, *u))
            .collect()
    }

    fn load() -> Cmd {
        Cmd::LoadWebLinks {
            server: URL.into(),
            storage: TokenStorage::Keychain,
            pin: None,
        }
    }

    #[test]
    fn loading_reads_the_admins_and_the_own_list_with_the_token() {
        let f = signed_in();
        f.server.reply(
            Method::Get,
            "/api/v1/web-links",
            200,
            json!({
                "admin": [{"prefix": "/srv", "url": "https://files.example/"}],
                "own": [{"prefix": "/srv/me", "url": "https://me.example/"}],
            }),
        );
        assert_eq!(
            f.host.execute(load()),
            vec![Ev::WebLinksLoaded {
                server: URL.into(),
                admin: links(&[("/srv", "https://files.example/")]),
                own: links(&[("/srv/me", "https://me.example/")]),
            }]
        );
        assert_eq!(f.server.seen()[0].token, "tok");
    }

    #[test]
    fn loading_without_an_own_list_leaves_it_empty() {
        let f = signed_in();
        f.server
            .reply(Method::Get, "/api/v1/web-links", 200, json!({"admin": []}));
        assert_eq!(
            f.host.execute(load()),
            vec![Ev::WebLinksLoaded {
                server: URL.into(),
                admin: vec![],
                own: vec![],
            }]
        );
    }

    #[test]
    fn loading_fails_when_not_signed_in_unreachable_or_refused() {
        let failed = Ev::WebLinksLoadFailed { server: URL.into() };
        // no config, no token
        let f = fixture();
        assert_eq!(f.host.execute(load()), vec![failed.clone()]);
        // signed in, Server unreachable
        let f = signed_in();
        assert_eq!(f.host.execute(load()), vec![failed.clone()]);
        // an answer that is not the two lists
        let f = signed_in();
        f.server
            .reply(Method::Get, "/api/v1/web-links", 200, json!([1]));
        assert_eq!(f.host.execute(load()), vec![failed.clone()]);
        let f = signed_in();
        f.server
            .reply(Method::Get, "/api/v1/web-links", 401, Value::Null);
        assert_eq!(f.host.execute(load()), vec![failed]);
    }

    fn store(scope: WebLinkScope, rows: Vec<WebLinkText>) -> Cmd {
        match scope {
            WebLinkScope::Admin => Cmd::StoreAdminWebLinks {
                server: URL.into(),
                storage: TokenStorage::Keychain,
                pin: None,
                links: rows,
            },
            WebLinkScope::Own => Cmd::StoreOwnWebLinks {
                server: URL.into(),
                storage: TokenStorage::Keychain,
                pin: None,
                links: rows,
            },
        }
    }

    fn stored(scope: WebLinkScope, result: Result<(), WebLinksFailure>) -> Vec<Ev> {
        vec![Ev::WebLinksStored {
            server: URL.into(),
            scope,
            result,
        }]
    }

    #[test]
    fn storing_puts_the_whole_list_to_the_endpoint_of_its_scope() {
        for (scope, path) in [
            (WebLinkScope::Admin, "/api/v1/admin/web-links"),
            (WebLinkScope::Own, "/api/v1/web-links/own"),
        ] {
            let f = signed_in();
            f.server.reply(Method::Put, path, 200, json!({"links": []}));
            let rows = links(&[("/a", "https://a.example/"), ("/b", "https://b.example/")]);
            assert_eq!(f.host.execute(store(scope, rows)), stored(scope, Ok(())));
            let seen = f.server.seen();
            assert_eq!(seen[0].token, "tok");
            assert_eq!(
                seen[0].body,
                Some(json!({"links": [
                    {"prefix": "/a", "url": "https://a.example/"},
                    {"prefix": "/b", "url": "https://b.example/"},
                ]}))
            );
        }
    }

    #[test]
    fn a_refusal_with_field_errors_is_passed_on_row_by_row() {
        {
            let status = 400;
            let f = signed_in();
            f.server.reply(
                Method::Put,
                "/api/v1/web-links/own",
                status,
                json!({"code": "invalid_web_links", "args": {"errors": [
                    {"field": "links[1].prefix", "problem": "invalid_prefix"},
                    {"field": "links[2].url", "problem": "invalid_url"},
                    {"field": "links[3].prefix", "problem": "duplicate_prefix"},
                    {"field": "links[x].prefix", "problem": "invalid_prefix"},
                    {"field": "links[4].other", "problem": "invalid_prefix"},
                    {"field": "links[5].url", "problem": "something_new"},
                ]}}),
            );
            let result = f
                .host
                .execute(store(WebLinkScope::Own, links(&[("/", "https://a/")])));
            assert_eq!(
                result,
                stored(
                    WebLinkScope::Own,
                    Err(WebLinksFailure::Rejected(vec![
                        WebLinkFieldError {
                            index: 1,
                            field: WebLinkField::Prefix,
                            problem: WebLinkProblem::InvalidPrefix,
                        },
                        WebLinkFieldError {
                            index: 2,
                            field: WebLinkField::Url,
                            problem: WebLinkProblem::InvalidUrl,
                        },
                        WebLinkFieldError {
                            index: 3,
                            field: WebLinkField::Prefix,
                            problem: WebLinkProblem::DuplicatePrefix,
                        },
                    ]))
                )
            );
        }
    }

    #[test]
    fn any_other_failure_to_store_is_plain_failed() {
        let rows = || links(&[("/a", "https://a.example/")]);
        // not signed in
        assert_eq!(
            fixture().host.execute(store(WebLinkScope::Admin, rows())),
            stored(WebLinkScope::Admin, Err(WebLinksFailure::Failed))
        );
        for (status, body) in [
            (403, Value::Null),
            (500, Value::Null),
            (400, json!({"code": "bad_request"})),
        ] {
            let f = signed_in();
            f.server
                .reply(Method::Put, "/api/v1/admin/web-links", status, body);
            assert_eq!(
                f.host.execute(store(WebLinkScope::Admin, rows())),
                stored(WebLinkScope::Admin, Err(WebLinksFailure::Failed))
            );
        }
        // unreachable
        let f = signed_in();
        assert_eq!(
            f.host.execute(store(WebLinkScope::Own, rows())),
            stored(WebLinkScope::Own, Err(WebLinksFailure::Failed))
        );
    }

    #[test]
    fn the_pin_of_the_command_is_used() {
        let f = signed_in();
        let pin = Fingerprint::parse(&"ab".repeat(32)).unwrap();
        f.server.reply(
            Method::Get,
            "/api/v1/web-links",
            200,
            json!({"admin": [], "own": []}),
        );
        f.host.execute(Cmd::LoadWebLinks {
            server: URL.into(),
            storage: TokenStorage::Keychain,
            pin: Some(pin.clone()),
        });
        assert_eq!(f.server.seen()[0].pin, Some(pin));
    }
}

mod browse_folder {
    use super::*;
    use locate64_core::settings_window::{BrowseFailure, FolderEntry, FolderListing};

    fn browse(path: &str) -> Cmd {
        Cmd::BrowseFolder {
            server: URL.into(),
            path: path.into(),
            storage: TokenStorage::Keychain,
            pin: None,
        }
    }

    fn signed_in() -> Fixture {
        let f = fixture();
        f.keychain.set(URL, "tok").unwrap();
        f
    }

    fn answered(path: &str, result: Result<FolderListing, BrowseFailure>) -> Vec<Ev> {
        vec![Ev::FolderWizardBrowsed {
            path: path.into(),
            result,
        }]
    }

    const SRV: &str = "/api/v1/admin/browse?path=%2Fsrv%2Fmy%20files";

    #[test]
    fn a_listing_is_read_with_the_token_and_the_path_escaped() {
        let f = signed_in();
        f.server.reply(
            Method::Get,
            SRV,
            200,
            json!({
                "path": "/srv/my files",
                "parent": "/srv",
                "entries": [
                    {"name": "a", "is_dir": true, "symlink": false, "hidden": false},
                    {"name": ".b", "is_dir": true, "symlink": true, "hidden": true},
                ],
                "truncated": true,
            }),
        );
        assert_eq!(
            f.host.execute(browse("/srv/my files")),
            answered(
                "/srv/my files",
                Ok(FolderListing {
                    path: "/srv/my files".into(),
                    parent: Some("/srv".into()),
                    entries: vec![
                        FolderEntry {
                            name: "a".into(),
                            symlink: false,
                            hidden: false
                        },
                        FolderEntry {
                            name: ".b".into(),
                            symlink: true,
                            hidden: true
                        },
                    ],
                    truncated: true,
                })
            )
        );
        let seen = f.server.seen();
        assert_eq!(seen[0].token, "tok");
        assert_eq!(seen[0].url, format!("{URL}{SRV}"));
    }

    #[test]
    fn the_top_has_no_parent() {
        let f = signed_in();
        f.server.reply(
            Method::Get,
            "/api/v1/admin/browse?path=%2F",
            200,
            json!({"path": "/", "parent": null, "entries": [], "truncated": false}),
        );
        assert_eq!(
            f.host.execute(browse("/")),
            answered(
                "/",
                Ok(FolderListing {
                    path: "/".into(),
                    parent: None,
                    entries: vec![],
                    truncated: false,
                })
            )
        );
    }

    #[test]
    fn the_servers_refusals_are_told_apart() {
        for (status, code, failure) in [
            (404, "not_found", BrowseFailure::NotFound),
            (400, "not_a_directory", BrowseFailure::NotADirectory),
            (403, "permission_denied", BrowseFailure::PermissionDenied),
            (400, "invalid_request", BrowseFailure::InvalidPath),
            (401, "unauthorized", BrowseFailure::Failed),
            (500, "internal", BrowseFailure::Failed),
        ] {
            let f = signed_in();
            f.server.reply(
                Method::Get,
                "/api/v1/admin/browse?path=%2Fx",
                status,
                json!({"code": code}),
            );
            assert_eq!(
                f.host.execute(browse("/x")),
                answered("/x", Err(failure)),
                "{status} {code}"
            );
        }
    }

    #[test]
    fn not_signed_in_or_unreachable_fails() {
        let failed = answered("/x", Err(BrowseFailure::Failed));
        assert_eq!(fixture().host.execute(browse("/x")), failed);
        assert_eq!(signed_in().host.execute(browse("/x")), failed);
    }

    #[test]
    fn the_pin_of_the_command_is_used() {
        let f = signed_in();
        let pin = Fingerprint::parse(&"ab".repeat(32)).unwrap();
        f.host.execute(Cmd::BrowseFolder {
            server: URL.into(),
            path: "/x".into(),
            storage: TokenStorage::Keychain,
            pin: Some(pin.clone()),
        });
        assert_eq!(f.server.seen()[0].pin, Some(pin));
    }
}

#[test]
fn open_folder_opens_the_folder_with_the_platform() {
    let f = fixture();
    let platform = FakePlatform::default();
    let host = f.host.with_platform(Arc::new(platform.clone()));
    let path = f.dir.path().to_path_buf();
    assert_eq!(host.execute(Cmd::OpenFolder { path: path.clone() }), vec![]);
    assert_eq!(*platform.opened.lock().unwrap(), vec![path]);
}

#[test]
fn a_failed_open_folder_does_not_break_the_host() {
    let f = fixture();
    let platform = FakePlatform {
        fail: true,
        ..FakePlatform::default()
    };
    let host = f.host.with_platform(Arc::new(platform));
    assert_eq!(
        host.execute(Cmd::OpenFolder {
            path: "/x/data".into()
        }),
        vec![]
    );
}

// A password or guest sign-in the user gave up: nothing is answered for it and a token it minted is revoked

fn password_fixture_minting(token_id: i64, token: &str) -> Fixture {
    let f = fixture();
    f.server.session("l64_session=abc");
    f.server.reply(
        Method::Post,
        "/api/v1/tokens",
        201,
        json!({"id": token_id, "name": "locate64", "token": token}),
    );
    f.server
        .reply(Method::Delete, "/api/v1/session", 204, Value::Null);
    f.server.reply(
        Method::Delete,
        &format!("/api/v1/tokens/{token_id}"),
        204,
        Value::Null,
    );
    f
}

#[test]
fn a_password_sign_in_cancelled_while_the_server_mints_answers_nothing_and_revokes_the_token() {
    let f = Arc::new(password_fixture_minting(5, "l64_late"));
    let host = f.clone();
    *f.server.hook.lock().unwrap() = Some(Box::new(move |request| {
        if request.url.ends_with("/api/v1/tokens") && request.method == Method::Post {
            host.host.execute(Cmd::CancelSignIn { url: URL.into() });
        }
        None
    }));
    assert_eq!(f.host.execute(sign_in_cmd()), Vec::<Ev>::new());
    let revoked = f
        .server
        .seen()
        .into_iter()
        .find(|r| r.method == Method::Delete && r.url.contains("/tokens/"))
        .expect("the orphaned token is revoked");
    assert_eq!(revoked.url, "http://srv.test/api/v1/tokens/5");
    assert_eq!(revoked.token, "l64_late");
}

#[test]
fn a_guest_connection_cancelled_meanwhile_answers_nothing() {
    let f = Arc::new(fixture());
    f.server
        .reply(Method::Get, "/api/v1/user", 200, json!({"guest": true}));
    let host = f.clone();
    *f.server.hook.lock().unwrap() = Some(Box::new(move |_| {
        host.host.execute(Cmd::CancelSignIn { url: URL.into() });
        None
    }));
    let events = f.host.execute(Cmd::ConnectAsGuest {
        url: URL.into(),
        pin: None,
    });
    assert_eq!(events, Vec::<Ev>::new());
}

#[test]
fn a_token_the_model_gave_up_is_revoked_with_itself() {
    let f = fixture();
    f.server
        .reply(Method::Delete, "/api/v1/tokens/9", 204, Value::Null);
    let events = f.host.execute(Cmd::DiscardToken {
        url: URL.into(),
        token_id: 9,
        token: Secret::new("l64_x"),
        pin: None,
    });
    assert_eq!(events, Vec::<Ev>::new());
    let seen = f.server.seen();
    assert_eq!(seen[0].url, "http://srv.test/api/v1/tokens/9");
    assert_eq!(seen[0].token, "l64_x");
}

#[test]
fn a_cancel_issued_before_the_next_sign_in_cannot_hit_it_however_the_threads_run() {
    // the window prepares each attempt and runs each cancel in command order; the threads of
    // the attempts then run in any order
    let f = password_fixture_minting(5, "l64_ann");
    let first = f.host.prepare(&sign_in_cmd());
    f.host
        .cancel_sign_in(&Cmd::CancelSignIn { url: URL.into() });
    let second = f.host.prepare(&sign_in_cmd());
    // the second one runs first, the cancelled one after it
    let events = f.host.execute_prepared(sign_in_cmd(), second);
    assert!(
        matches!(events.as_slice(), [Ev::SignInSucceeded { token_id: 5, .. }]),
        "{events:?}"
    );
    assert_eq!(
        f.host.execute_prepared(sign_in_cmd(), first),
        Vec::<Ev>::new(),
        "the cancelled attempt answers nothing"
    );
}

#[test]
fn a_discarded_token_is_revoked_with_the_pin_the_command_carries() {
    let f = fixture();
    f.server
        .reply(Method::Delete, "/api/v1/tokens/9", 204, Value::Null);
    let pin = Fingerprint::parse(&"ab".repeat(32)).unwrap();
    // the host's own pins were never filled (or were cleared)
    f.host.execute(Cmd::DiscardToken {
        url: URL.into(),
        token_id: 9,
        token: Secret::new("l64_x"),
        pin: Some(pin.clone()),
    });
    assert_eq!(f.server.seen()[0].pin, Some(pin));
}
