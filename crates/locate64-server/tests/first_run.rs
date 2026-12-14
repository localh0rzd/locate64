//! First run, seeding and environment variables, seen only through the
//! public start-up entry points and HTTP.
use crate::common;

use crate::support;
use crate::test_log::LogCapture;

use locate64_server::{
    RunningServer, SETUP_TOKEN_PREFIX, Seed, SeedDatabase, Server, ServerOptions, SettingSource,
    StartError,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The one-time setup token, when one was printed.
fn setup_token(log: &LogCapture) -> Option<String> {
    log.lines()
        .iter()
        .find_map(|l| l.split_once(SETUP_TOKEN_PREFIX))
        .map(|(_, token)| token.trim().to_string())
}

fn has_line(log: &LogCapture, text: &str) -> bool {
    log.lines().iter().any(|l| l == text)
}

struct Running {
    server: RunningServer,
    http: reqwest::Client,
    log: LogCapture,
}

impl Running {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr())
    }

    async fn sign_in(&self, password: &str) -> reqwest::Response {
        self.http
            .post(self.url("/api/v1/session"))
            .json(&json!({"username": "admin", "password": password}))
            .send()
            .await
            .unwrap()
    }

    /// Signs in with a session cookie and creates an API token with it.
    async fn token(&self, password: &str) -> String {
        support::api_token_for(&self.http, &self.url(""), "admin", password, "test").await
    }

    async fn set_admin_password(&self, token: &str, password: &str) -> reqwest::Response {
        self.http
            .post(self.url("/api/v1/setup/admin-password"))
            .json(&json!({"token": token, "password": password}))
            .send()
            .await
            .unwrap()
    }

    async fn setup_required(&self) -> Value {
        let info: Value = self
            .http
            .get(self.url("/api/v1/server-info"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        info["setup_required"].clone()
    }

    async fn databases(&self, password: &str) -> Value {
        let token = self.token(password).await;
        let r = self
            .http
            .get(self.url("/api/v1/admin/databases"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn users(&self, password: &str) -> Value {
        let token = self.token(password).await;
        let r = self
            .http
            .get(self.url("/api/v1/users"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn search_total(&self, password: &str, query: &str) -> (u64, Value) {
        let token = self.token(password).await;
        let body: Value = self
            .http
            .post(self.url("/api/v1/search"))
            .bearer_auth(token)
            .json(&json!({"query": query}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        (body["total"].as_u64().unwrap(), body)
    }
}

fn options(data_dir: &Path, seed: Seed) -> ServerOptions {
    ServerOptions::new(data_dir.to_path_buf(), seed)
}

async fn start(mut options: ServerOptions) -> Result<Running, StartError> {
    let log = LogCapture::install_debug();
    // these tests talk plain HTTP (a resolved seed defaults to TLS)
    options.tls = locate64_server::Tls::Off;
    let server = Server::start(options).await?;
    Ok(Running {
        server,
        http: reqwest::Client::new(),
        log,
    })
}

fn env(pairs: &[(&str, String)]) -> impl Fn(&str) -> Option<String> + use<> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    move |k| map.get(k).cloned()
}

fn toml_path(p: &Path) -> String {
    p.display().to_string()
}

fn sample_index(dir: &Path, name: &str, paths: &[&str]) -> PathBuf {
    let path = dir.join(format!("{name}.l64"));
    let entries: Vec<_> = paths.iter().map(|p| common::file(p, 1, 1)).collect();
    std::fs::write(&path, common::bytes_of(entries, None)).unwrap();
    path
}

#[tokio::test]
async fn without_an_admin_password_a_one_time_setup_token_sets_it_exactly_once() {
    let state = tempfile::tempdir().unwrap();
    let s = start(options(state.path(), Seed::default())).await.unwrap();
    let token = setup_token(&s.log).expect("a setup token is logged");

    // no default password exists
    assert_eq!(s.sign_in("").await.status(), 401);
    assert_eq!(s.sign_in("admin").await.status(), 401);

    let wrong = s.set_admin_password("not-the-token", "pw-one").await;
    assert_eq!(wrong.status(), 403);
    assert_eq!(
        wrong.json::<Value>().await.unwrap()["code"],
        "invalid_setup_token"
    );
    assert_eq!(s.sign_in("pw-one").await.status(), 401);

    assert_eq!(s.set_admin_password(&token, "pw-one").await.status(), 204);
    assert_eq!(s.sign_in("pw-one").await.status(), 200);

    // the token is spent
    let again = s.set_admin_password(&token, "pw-two").await;
    assert_eq!(again.status(), 403);
    assert_eq!(s.sign_in("pw-two").await.status(), 401);
    assert_eq!(s.sign_in("pw-one").await.status(), 200);
}

#[tokio::test]
async fn server_info_says_setup_is_required_exactly_while_the_admin_has_no_password() {
    let state = tempfile::tempdir().unwrap();
    let s = start(options(state.path(), Seed::default())).await.unwrap();
    let token = setup_token(&s.log).unwrap();
    assert_eq!(s.setup_required().await, json!(true));
    // the token is never in it
    let info = s
        .http
        .get(s.url("/api/v1/server-info"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!info.contains(&token));

    // a refused token changes nothing
    s.set_admin_password("wrong", "pw").await;
    assert_eq!(s.setup_required().await, json!(true));
    assert_eq!(s.set_admin_password(&token, "pw").await.status(), 204);
    // no restart needed
    assert_eq!(s.setup_required().await, json!(false));
}

#[tokio::test]
async fn server_info_needs_no_setup_for_a_seeded_admin_password() {
    let state = tempfile::tempdir().unwrap();
    let seed = Seed {
        admin_password: Some("seeded".into()),
        ..Seed::default()
    };
    let s = start(options(state.path(), seed)).await.unwrap();
    assert_eq!(s.setup_required().await, json!(false));
}

#[tokio::test]
async fn an_empty_password_is_refused_and_does_not_spend_the_token() {
    let state = tempfile::tempdir().unwrap();
    let s = start(options(state.path(), Seed::default())).await.unwrap();
    let token = setup_token(&s.log).unwrap();
    assert_eq!(s.set_admin_password(&token, "").await.status(), 400);
    assert_eq!(s.set_admin_password(&token, "pw").await.status(), 204);
}

#[tokio::test]
async fn after_setup_a_restart_prints_no_token_and_keeps_the_password() {
    let state = tempfile::tempdir().unwrap();
    {
        let s = start(options(state.path(), Seed::default())).await.unwrap();
        let token = setup_token(&s.log).unwrap();
        assert_eq!(s.set_admin_password(&token, "chosen").await.status(), 204);
    }
    let s = start(options(state.path(), Seed::default())).await.unwrap();
    assert_eq!(setup_token(&s.log), None);
    assert_eq!(s.sign_in("chosen").await.status(), 200);
}

#[tokio::test]
async fn a_changed_seeded_password_ends_the_old_sessions_and_an_unchanged_one_keeps_them() {
    let state = tempfile::tempdir().unwrap();
    let seed = |pw: &str| Seed {
        admin_password: Some(pw.into()),
        ..Seed::default()
    };
    let cookie = {
        let s = start(options(state.path(), seed("first"))).await.unwrap();
        let r = s.sign_in("first").await;
        assert_eq!(r.status(), 200);
        support::cookie_pair(&r)
    };
    let whoami = |s: &Running, cookie: &str| {
        s.http
            .get(s.url("/api/v1/user"))
            .header("cookie", cookie.to_string())
            .send()
    };
    {
        let s = start(options(state.path(), seed("first"))).await.unwrap();
        assert_eq!(whoami(&s, &cookie).await.unwrap().status(), 200);
    }
    let s = start(options(state.path(), seed("second"))).await.unwrap();
    assert_eq!(whoami(&s, &cookie).await.unwrap().status(), 401);
    assert_eq!(s.sign_in("second").await.status(), 200);
}

#[tokio::test]
async fn a_restart_before_setup_issues_a_fresh_token_and_the_old_one_stops_working() {
    let state = tempfile::tempdir().unwrap();
    let old = {
        let s = start(options(state.path(), Seed::default())).await.unwrap();
        setup_token(&s.log).unwrap()
    };
    let s = start(options(state.path(), Seed::default())).await.unwrap();
    let new = setup_token(&s.log).unwrap();
    assert_ne!(old, new);
    assert_eq!(s.set_admin_password(&old, "pw").await.status(), 403);
    assert_eq!(s.set_admin_password(&new, "pw").await.status(), 204);
}

#[tokio::test]
async fn a_seeded_admin_password_needs_no_setup_step() {
    let state = tempfile::tempdir().unwrap();
    let seed = Seed {
        admin_password: Some("seeded".into()),
        ..Seed::default()
    };
    let s = start(options(state.path(), seed)).await.unwrap();
    assert_eq!(setup_token(&s.log), None);
    // `locate64 service install` reads this line to tell "nothing to wait for"
    assert!(has_line(
        &s.log,
        "Admin password is already set; no setup step needed"
    ));
    assert_eq!(s.sign_in("seeded").await.status(), 200);
    // the setup endpoint is closed
    assert_eq!(s.set_admin_password("anything", "x").await.status(), 403);
}

#[tokio::test]
async fn an_environment_admin_password_works_without_setup_and_beats_the_seed_file() {
    let state = tempfile::tempdir().unwrap();
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_ADMIN_PASSWORD", "from-env".into()),
    ]);
    let opts = ServerOptions::resolve(Some("admin_password = 'from-file'"), &vars).unwrap();
    let s = start(opts).await.unwrap();
    assert_eq!(setup_token(&s.log), None);
    assert_eq!(s.sign_in("from-env").await.status(), 200);
    assert_eq!(s.sign_in("from-file").await.status(), 401);
}

#[tokio::test]
async fn the_seed_file_alone_can_set_everything() {
    let state = tempfile::tempdir().unwrap();
    let seed = format!(
        "data_dir = '{}'\nbind = '127.0.0.1:0'\nadmin_password = 'filepw'\n\
         [databases.shares]\none_filesystem = false\ntransform = 'accent-folding'\n\
         [[databases.shares.roots]]\nscan_path = '/mnt/a'\npublished_path = '/srv/a'\nexclude = ['*.tmp']\n",
        toml_path(&state.path().join("data"))
    );
    let opts = ServerOptions::resolve(Some(&common::portable_roots(&seed)), &env(&[])).unwrap();
    let s = start(opts).await.unwrap();
    assert_eq!(s.sign_in("filepw").await.status(), 200);
    assert_eq!(
        s.databases("filepw").await,
        json!([{
            "name": "shares",
            "transform": "und-t-und-latn-d0-ascii", "schedule": null, "remap_suggestions": [],
            "managed_by": "seed", "schedule_managed_by": null,
            "one_filesystem": false,
            "roots": [{"scan_path": common::root("/mnt/a"), "published_path": "/srv/a", "exclude": ["*.tmp"], "global_exclude": true}],
        }])
    );
}

#[tokio::test]
async fn environment_variables_replace_or_override_each_seed_setting() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\n\
        [databases.shares]\ntransform = 'accent-folding'\n\
        [[databases.shares.roots]]\nscan_path = '/mnt/a'\npublished_path = '/srv/a'\n\
        [databases.kept]\n[[databases.kept.roots]]\nscan_path = '/mnt/k'\n";
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        // replaces the roots of a file-defined database, overrides its transform
        (
            "LOCATE64_DATABASE_SHARES_ROOTS",
            format!(
                "{}=/srv/b;{}",
                common::root("/mnt/b"),
                common::root("/mnt/c")
            ),
        ),
        ("LOCATE64_DATABASE_SHARES_TRANSFORM", "none".into()),
        ("LOCATE64_DATABASE_SHARES_EXCLUDE", "*.tmp,cache".into()),
        // defines a database that is not in the file
        ("LOCATE64_DATABASES", "extra,my-db".into()),
        ("LOCATE64_DATABASE_EXTRA_ROOTS", common::root("/mnt/x")),
        ("LOCATE64_DATABASE_EXTRA_ONE_FILESYSTEM", "false".into()),
        ("LOCATE64_DATABASE_MY_DB_ROOTS", common::root("/mnt/m")),
    ]);
    let opts = ServerOptions::resolve(Some(&common::portable_roots(file)), &vars).unwrap();
    let s = start(opts).await.unwrap();
    let dbs = s.databases("pw").await;
    let by_name = |n: &str| {
        dbs.as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(
        by_name("shares"),
        json!({
            "name": "shares", "transform": null, "schedule": null, "remap_suggestions": [], "one_filesystem": true,
            "managed_by": "env", "schedule_managed_by": null,
            "roots": [
                {"scan_path": common::root("/mnt/b"), "published_path": "/srv/b", "exclude": ["*.tmp", "cache"], "global_exclude": true},
                {"scan_path": common::root("/mnt/c"), "published_path": locate64_core::canonical_published_path(&common::root("/mnt/c")), "exclude": ["*.tmp", "cache"], "global_exclude": true},
            ],
        })
    );
    assert_eq!(
        by_name("kept")["roots"][0]["scan_path"],
        common::root("/mnt/k")
    );
    assert_eq!(by_name("extra")["one_filesystem"], false);
    assert_eq!(
        by_name("extra")["roots"][0]["scan_path"],
        common::root("/mnt/x")
    );
    assert_eq!(
        by_name("my-db")["roots"][0]["scan_path"],
        common::root("/mnt/m")
    );
    assert_eq!(dbs.as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn data_dir_and_bind_come_from_the_environment_or_the_seed_file() {
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("env-data");
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(&data)),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
    ]);
    let file = "data_dir = '/definitely/not/used'\nbind = '10.255.255.255:1'\n";
    let opts = ServerOptions::resolve(Some(file), &vars).unwrap();
    let s = start(opts).await.unwrap();
    assert!(data.join("state.sqlite3").exists());
    assert!(s.server.addr().ip().is_loopback());
}

#[tokio::test]
async fn the_seed_file_alone_can_set_data_dir_and_bind() {
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("file-data");
    let file = format!(
        "data_dir = '{}'\nbind = '127.0.0.1:0'\nadmin_password = 'pw'\n",
        toml_path(&data)
    );
    let s = start(ServerOptions::resolve(Some(&file), &env(&[])).unwrap())
        .await
        .unwrap();
    assert!(data.join("state.sqlite3").exists());
    assert_eq!(s.sign_in("pw").await.status(), 200);
}

#[tokio::test]
async fn an_empty_environment_variable_counts_as_unset() {
    let state = tempfile::tempdir().unwrap();
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "".into()),
        ("LOCATE64_ADMIN_PASSWORD", "".into()),
    ]);
    let file = "admin_password = 'from-file'\nbind = '127.0.0.1:0'\n";
    let s = start(ServerOptions::resolve(Some(file), &vars).unwrap())
        .await
        .unwrap();
    assert_eq!(s.sign_in("from-file").await.status(), 200);
}

#[test]
fn database_names_that_share_environment_variables_are_refused() {
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/tmp/x".into()),
        ("LOCATE64_DATABASES", "my_db".into()),
    ]);
    let file = "[databases.my-db]\n[[databases.my-db.roots]]\nscan_path = '/a'\n";
    let r = ServerOptions::resolve(Some(&common::portable_roots(file)), &vars);
    assert_seed_error(r, "my-db", "my_db");
}

#[test]
fn the_default_bind_is_loopback_port_26464() {
    let vars = env(&[("LOCATE64_DATA_DIR", "/tmp/x".into())]);
    let opts = ServerOptions::resolve(None, &vars).unwrap();
    assert_eq!(opts.bind, "127.0.0.1:26464".parse().unwrap());
}

#[test]
fn the_log_level_comes_from_the_seed_file_and_the_environment_wins() {
    let vars = env(&[("LOCATE64_DATA_DIR", "/tmp/x".into())]);
    assert_eq!(ServerOptions::resolve(None, &vars).unwrap().log_level, None);
    let from_file = ServerOptions::resolve(Some("log_level = 'debug'"), &vars).unwrap();
    assert_eq!(from_file.log_level.as_deref(), Some("debug"));
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/tmp/x".into()),
        ("LOCATE64_LOG", "warn,hyper=info".into()),
    ]);
    let from_env = ServerOptions::resolve(Some("log_level = 'debug'"), &vars).unwrap();
    assert_eq!(from_env.log_level.as_deref(), Some("warn,hyper=info"));
}

#[test]
fn an_explicit_bind_keeps_its_port() {
    let vars = env(&[("LOCATE64_DATA_DIR", "/tmp/x".into())]);
    let from_file = ServerOptions::resolve(Some("bind = '0.0.0.0:8080'"), &vars).unwrap();
    assert_eq!(from_file.bind, "0.0.0.0:8080".parse().unwrap());
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/tmp/x".into()),
        ("LOCATE64_BIND", "0.0.0.0:9000".into()),
    ]);
    let from_env = ServerOptions::resolve(Some("bind = '0.0.0.0:8080'"), &vars).unwrap();
    assert_eq!(from_env.bind, "0.0.0.0:9000".parse().unwrap());
}

#[test]
fn a_bad_bind_names_where_it_came_from() {
    let vars = env(&[("LOCATE64_DATA_DIR", "/tmp/x".into())]);
    assert_seed_error(
        ServerOptions::resolve(Some("bind = 'nonsense'"), &vars),
        "seed file `bind`",
        "like 127.0.0.1:26464",
    );
}

#[tokio::test]
async fn a_server_01_state_store_is_migrated_in_place() {
    use argon2::PasswordHasher;
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let hash = argon2::Argon2::default()
        .hash_password(b"old-password")
        .unwrap()
        .to_string();
    {
        // the schema exactly as server/01 created it (no user_version)
        let conn = rusqlite::Connection::open(data.join("state.sqlite3")).unwrap();
        conn.execute_batch(
            "CREATE TABLE users (
                 name TEXT PRIMARY KEY,
                 password_hash TEXT NOT NULL,
                 is_admin INTEGER NOT NULL
             );
             CREATE TABLE databases (name TEXT PRIMARY KEY);
             INSERT INTO databases (name) VALUES ('legacy');",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users (name, password_hash, is_admin) VALUES ('admin', ?1, 1)",
            [&hash],
        )
        .unwrap();
    }
    let s = start(options(&data, Seed::default())).await.unwrap();
    assert_eq!(setup_token(&s.log), None);
    assert_eq!(s.sign_in("old-password").await.status(), 200);
    assert_eq!(
        s.databases("old-password").await,
        json!([{"name": "legacy", "transform": null, "one_filesystem": true, "roots": [], "schedule": null, "remap_suggestions": [], "managed_by": null, "schedule_managed_by": null}])
    );
}

#[tokio::test]
async fn a_state_store_from_a_newer_server_is_refused() {
    let state = tempfile::tempdir().unwrap();
    rusqlite::Connection::open(state.path().join("state.sqlite3"))
        .unwrap()
        .execute_batch("PRAGMA user_version = 99;")
        .unwrap();
    match start(options(state.path(), Seed::default())).await {
        Err(e) => assert!(e.to_string().contains("99"), "{e}"),
        Ok(_) => panic!("a newer store was accepted"),
    }
}

#[test]
fn exclude_without_roots_is_refused() {
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/tmp/x".into()),
        ("LOCATE64_DATABASES", "docs".into()),
        ("LOCATE64_DATABASE_DOCS_EXCLUDE", "*.tmp".into()),
    ]);
    assert_seed_error(ServerOptions::resolve(None, &vars), "docs", "no roots");
}

#[tokio::test]
async fn a_data_dir_override_beats_the_environment_and_the_file() {
    let state = tempfile::tempdir().unwrap();
    let chosen = state.path().join("chosen");
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/definitely/not/used".into()),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
    ]);
    let opts = ServerOptions::resolve_from(
        None,
        &vars,
        Some((chosen.clone(), SettingSource::Flag("--data-dir".into()))),
    )
    .unwrap();
    let _s = start(opts).await.unwrap();
    assert!(chosen.join("state.sqlite3").exists());
}

#[tokio::test]
async fn startup_io_errors_say_what_failed() {
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    match start(options(&file.join("sub"), Seed::default())).await {
        Err(e) => assert!(
            e.to_string().contains("cannot create data directory"),
            "{e}"
        ),
        Ok(_) => panic!("started"),
    }
    let first = start(options(&state.path().join("one"), Seed::default()))
        .await
        .unwrap();
    let mut second = options(&state.path().join("two"), Seed::default());
    second.bind = first.server.addr();
    match start(second).await {
        Err(e) => assert!(e.to_string().contains("cannot listen on"), "{e}"),
        Ok(_) => panic!("started"),
    }
}

fn assert_seed_error(r: Result<ServerOptions, StartError>, entity: &str, problem: &str) {
    match r {
        Err(e @ StartError::Seed { .. }) => {
            let text = e.to_string();
            assert!(text.contains(entity), "{text}");
            assert!(text.contains(problem), "{text}");
        }
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("invalid config was accepted"),
    }
}

#[test]
fn invalid_config_is_a_startup_error_naming_the_entity_and_the_problem() {
    let vars = env(&[("LOCATE64_DATA_DIR", "/tmp/x".into())]);
    let resolve = |file: &str| ServerOptions::resolve(Some(&common::portable_roots(file)), &vars);

    // bad Root
    assert_seed_error(
        resolve("[databases.docs]\n[[databases.docs.roots]]\nscan_path = 'relative/dir'\n"),
        "docs",
        "absolute",
    );
    // unknown Transform
    assert_seed_error(
        resolve(
            "[databases.docs]\ntransform = 'klingon'\n[[databases.docs.roots]]\nscan_path = '/a'\n",
        ),
        "docs",
        "klingon",
    );
    // not TOML
    assert_seed_error(resolve("databases = = ="), "seed", "");
    // a database with a bad name
    assert_seed_error(
        resolve("[databases.'../x']\n[[databases.'../x'.roots]]\nscan_path = '/a'\n"),
        "../x",
        "name",
    );
    // the same checks apply to settings that come from the environment
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/tmp/x".into()),
        ("LOCATE64_DATABASES", "docs".into()),
        ("LOCATE64_DATABASE_DOCS_ROOTS", "not-absolute".into()),
    ]);
    assert_seed_error(ServerOptions::resolve(None, &vars), "docs", "absolute");
    let vars = env(&[
        ("LOCATE64_DATA_DIR", "/tmp/x".into()),
        ("LOCATE64_BIND", "nonsense".into()),
    ]);
    assert_seed_error(
        ServerOptions::resolve(None, &vars),
        "LOCATE64_BIND",
        "address",
    );
}

#[tokio::test]
async fn applying_the_same_seed_twice_changes_nothing_and_edits_are_applied() {
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    let seed_text = |root: &str, pw: &str| {
        format!(
            "admin_password = '{pw}'\n[databases.shares]\n[[databases.shares.roots]]\nscan_path = '{root}'\n"
        )
    };
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(&data)),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
    ]);
    let first = {
        let s = start(
            ServerOptions::resolve(Some(&seed_text(&common::root("/mnt/a"), "pw1")), &vars)
                .unwrap(),
        )
        .await
        .unwrap();
        s.databases("pw1").await
    };
    let s = start(
        ServerOptions::resolve(Some(&seed_text(&common::root("/mnt/a"), "pw1")), &vars).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(s.databases("pw1").await, first);
    assert_eq!(first.as_array().unwrap().len(), 1);
    drop(s);

    // editing the seeded entities updates them
    let s = start(
        ServerOptions::resolve(Some(&seed_text(&common::root("/mnt/b"), "pw2")), &vars).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(s.sign_in("pw1").await.status(), 401);
    let dbs = s.databases("pw2").await;
    assert_eq!(dbs.as_array().unwrap().len(), 1);
    assert_eq!(dbs[0]["roots"][0]["scan_path"], common::root("/mnt/b"));
}

#[tokio::test]
async fn reseeding_does_not_replace_an_index_an_update_has_since_made_newer() {
    // the install-only-when-absent rule from the walking skeleton still holds
    let fixtures = tempfile::tempdir().unwrap();
    let a = sample_index(fixtures.path(), "a", &["/x/one.txt"]);
    let b = sample_index(fixtures.path(), "b", &["/x/one.txt", "/x/two.txt"]);
    let state = tempfile::tempdir().unwrap();
    let seed = |src: PathBuf| Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(src),
            ..SeedDatabase::default()
        }],
        ..Seed::default()
    };
    let s = start(options(state.path(), seed(a.clone()))).await.unwrap();
    assert_eq!(s.search_total("pw", "*.txt").await.0, 1);
    drop(s);
    let s = start(options(state.path(), seed(b))).await.unwrap();
    assert_eq!(s.search_total("pw", "*.txt").await.0, 1);
}

#[tokio::test]
async fn the_admin_searches_every_database() {
    let fixtures = tempfile::tempdir().unwrap();
    let a = sample_index(fixtures.path(), "a", &["/a/alpha.txt"]);
    let b = sample_index(fixtures.path(), "b", &["/b/beta.txt"]);
    let c = sample_index(fixtures.path(), "c", &["/c/gamma.txt"]);
    let state = tempfile::tempdir().unwrap();
    let databases = [("one", a), ("two", b), ("three", c)]
        .into_iter()
        .map(|(n, p)| SeedDatabase {
            name: n.into(),
            index_source: Some(p),
            ..SeedDatabase::default()
        })
        .collect();
    let seed = Seed {
        admin_password: Some("pw".into()),
        databases,
        ..Seed::default()
    };
    let s = start(options(state.path(), seed)).await.unwrap();
    let (total, body) = s.search_total("pw", "*.txt").await;
    assert_eq!(total, 3);
    let mut dbs: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["database"].as_str().unwrap())
        .collect();
    dbs.sort();
    assert_eq!(dbs, ["one", "three", "two"]);
}

#[tokio::test]
async fn corrupt_stored_roots_are_an_error_not_an_empty_list() {
    let state = tempfile::tempdir().unwrap();
    let seed = Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            ..SeedDatabase::default()
        }],
        ..Seed::default()
    };
    let s = start(options(state.path(), seed)).await.unwrap();
    rusqlite::Connection::open(state.path().join("state.sqlite3"))
        .unwrap()
        .execute("UPDATE databases SET roots = 'not json'", [])
        .unwrap();
    let token = s.token("pw").await;
    let r = s
        .http
        .get(s.url("/api/v1/admin/databases"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 500);
}

fn entry(list: &Value, name: &str) -> Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == name)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn databases_report_whether_the_seed_file_or_an_environment_variable_manages_them() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\n\
        [databases.filed]\n[[databases.filed.roots]]\nscan_path = '/mnt/f'\n\
        [databases.named]\n[[databases.named.roots]]\nscan_path = '/mnt/n'\n\
        [databases.both]\n[[databases.both.roots]]\nscan_path = '/mnt/b'\n";
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_DATABASE_BOTH_TRANSFORM", "none".into()),
        // naming a Database the file defines does not make it env-managed
        ("LOCATE64_DATABASES", "named,envonly".into()),
        ("LOCATE64_DATABASE_ENVONLY_ROOTS", common::root("/mnt/e")),
    ]);
    let s = start(ServerOptions::resolve(Some(&common::portable_roots(file)), &vars).unwrap())
        .await
        .unwrap();
    let token = s.token("pw").await;
    let made = s
        .http
        .post(s.url("/api/v1/admin/databases"))
        .bearer_auth(&token)
        .json(&json!({"name": "byhand", "roots": [{"scan_path": common::root("/mnt/h")}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status(), 201);
    let made: Value = made.json().await.unwrap();
    assert_eq!(made["managed_by"], Value::Null);
    let dbs = s.databases("pw").await;
    assert_eq!(entry(&dbs, "filed")["managed_by"], "seed");
    assert_eq!(entry(&dbs, "named")["managed_by"], "seed");
    assert_eq!(entry(&dbs, "both")["managed_by"], "env");
    assert_eq!(entry(&dbs, "envonly")["managed_by"], "env");
    assert_eq!(entry(&dbs, "byhand")["managed_by"], Value::Null);
}

#[tokio::test]
async fn a_schedule_is_managed_only_when_the_seed_states_it() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\n\
        [databases.plain]\n[[databases.plain.roots]]\nscan_path = '/mnt/p'\n\
        [databases.timed]\nschedule = 'every 6h'\n[[databases.timed.roots]]\nscan_path = '/mnt/t'\n\
        [databases.envtimed]\n[[databases.envtimed.roots]]\nscan_path = '/mnt/e'\n";
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_DATABASE_ENVTIMED_SCHEDULE", "every 1h".into()),
    ]);
    let s = start(ServerOptions::resolve(Some(&common::portable_roots(file)), &vars).unwrap())
        .await
        .unwrap();
    let dbs = s.databases("pw").await;
    assert_eq!(entry(&dbs, "plain")["schedule_managed_by"], Value::Null);
    assert_eq!(entry(&dbs, "plain")["managed_by"], "seed");
    assert_eq!(entry(&dbs, "timed")["schedule_managed_by"], "seed");
    assert_eq!(entry(&dbs, "envtimed")["schedule_managed_by"], "env");
    // the schedule variable alone does not make the definition env-managed
    assert_eq!(entry(&dbs, "envtimed")["managed_by"], "seed");
}

#[tokio::test]
async fn users_report_what_manages_each_of_their_settings() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\n\
        [users.seeded]\npassword = 'x'\n\
        [users.ruled]\nrules = []\ndisabled = true\n\
        [users.silent]\n";
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
    ]);
    let s = start(ServerOptions::resolve(Some(file), &vars).unwrap())
        .await
        .unwrap();
    let users = s.users("pw").await;
    let managed_of = |n: &str| entry(&users, n)["managed"].clone();
    assert_eq!(
        managed_of("admin"),
        json!({"password": "seed", "disabled": null, "rules": null, "exists": null})
    );
    assert_eq!(
        managed_of("seeded"),
        json!({"password": "seed", "disabled": null, "rules": null, "exists": "seed"})
    );
    assert_eq!(
        managed_of("ruled"),
        json!({"password": null, "disabled": "seed", "rules": "seed", "exists": "seed"})
    );
    assert_eq!(
        managed_of("silent"),
        json!({"password": null, "disabled": null, "rules": null, "exists": "seed"})
    );
}

#[tokio::test]
async fn an_environment_admin_password_is_reported_as_env() {
    let state = tempfile::tempdir().unwrap();
    let vars = env(&[
        ("LOCATE64_DATA_DIR", toml_path(state.path())),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
        ("LOCATE64_ADMIN_PASSWORD", "from-env".into()),
    ]);
    let s = start(ServerOptions::resolve(Some("admin_password = 'f'"), &vars).unwrap())
        .await
        .unwrap();
    assert_eq!(
        entry(&s.users("from-env").await, "admin")["managed"]["password"],
        "env"
    );
}

impl Running {
    async fn exclude(&self, password: &str) -> Value {
        let token = self.token(password).await;
        let r = self
            .http
            .get(self.url("/api/v1/admin/exclude"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn put_exclude(&self, password: &str, patterns: Value) -> (u16, Value) {
        let token = self.token(password).await;
        let r = self
            .http
            .put(self.url("/api/v1/admin/exclude"))
            .bearer_auth(token)
            .json(&json!({"patterns": patterns}))
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
}

fn exclude_vars(state: &Path, extra: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let mut pairs = vec![
        ("LOCATE64_DATA_DIR", toml_path(state)),
        ("LOCATE64_BIND", "127.0.0.1:0".into()),
    ];
    pairs.extend(extra.iter().map(|(k, v)| (*k, v.to_string())));
    env(&pairs)
}

#[tokio::test]
async fn the_global_exclusion_list_is_editable_until_the_seed_or_environment_manages_it() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\n";
    let s = start(ServerOptions::resolve(Some(file), &exclude_vars(state.path(), &[])).unwrap())
        .await
        .unwrap();
    assert_eq!(
        s.exclude("pw").await,
        json!({"patterns": [], "managed_by": null})
    );
    let (status, body) = s
        .put_exclude("pw", json!(["node_modules/", "/build"]))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"patterns": ["node_modules/", "/build"], "managed_by": null})
    );
    // an unmanaged list survives a restart
    drop(s);
    let s = start(ServerOptions::resolve(Some(file), &exclude_vars(state.path(), &[])).unwrap())
        .await
        .unwrap();
    assert_eq!(
        s.exclude("pw").await["patterns"],
        json!(["node_modules/", "/build"])
    );

    let (status, body) = s.put_exclude("pw", json!(["ok", "[", ""])).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_exclude");
    let errors = body["args"]["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0]["field"], "patterns[1]");
    assert!(errors[0]["problem"].as_str().unwrap().contains('['));
    assert_eq!(errors[1]["field"], "patterns[2]");
    // nothing was saved
    assert_eq!(
        s.exclude("pw").await["patterns"],
        json!(["node_modules/", "/build"])
    );
}

#[tokio::test]
async fn a_seeded_global_list_is_managed_by_the_seed_and_refuses_edits() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\nexclude = ['.git/', '*.tmp']\n";
    let s = start(ServerOptions::resolve(Some(file), &exclude_vars(state.path(), &[])).unwrap())
        .await
        .unwrap();
    assert_eq!(
        s.exclude("pw").await,
        json!({"patterns": [".git/", "*.tmp"], "managed_by": "seed"})
    );
    let (status, body) = s.put_exclude("pw", json!(["other"])).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "exclude_managed");
    assert_eq!(s.exclude("pw").await["patterns"], json!([".git/", "*.tmp"]));
    drop(s);

    // a managed list is overwritten on every start, and an empty one clears it
    let file = "admin_password = 'pw'\nexclude = []\n";
    let s = start(ServerOptions::resolve(Some(file), &exclude_vars(state.path(), &[])).unwrap())
        .await
        .unwrap();
    assert_eq!(
        s.exclude("pw").await,
        json!({"patterns": [], "managed_by": "seed"})
    );
}

#[tokio::test]
async fn the_environment_list_beats_the_seed_and_an_empty_variable_is_unset() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\nexclude = ['.git/']\n";
    let vars = exclude_vars(
        state.path(),
        &[("LOCATE64_EXCLUDE", " node_modules/ , /build ")],
    );
    let s = start(ServerOptions::resolve(Some(file), &vars).unwrap())
        .await
        .unwrap();
    assert_eq!(
        s.exclude("pw").await,
        json!({"patterns": ["node_modules/", "/build"], "managed_by": "env"})
    );
    assert_eq!(s.put_exclude("pw", json!([])).await.0, 409);
    drop(s);

    let vars = exclude_vars(state.path(), &[("LOCATE64_EXCLUDE", "")]);
    let s = start(ServerOptions::resolve(Some(file), &vars).unwrap())
        .await
        .unwrap();
    assert_eq!(
        s.exclude("pw").await,
        json!({"patterns": [".git/"], "managed_by": "seed"})
    );
}

#[tokio::test]
async fn an_environment_value_without_a_pattern_counts_as_unset() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\nexclude = ['.git/']\n";
    for blank in [",", " , "] {
        let vars = exclude_vars(state.path(), &[("LOCATE64_EXCLUDE", blank)]);
        let s = start(ServerOptions::resolve(Some(file), &vars).unwrap())
            .await
            .unwrap();
        assert_eq!(
            s.exclude("pw").await,
            json!({"patterns": [".git/"], "managed_by": "seed"})
        );
    }
}

#[test]
fn an_invalid_environment_pattern_stops_the_server_naming_it() {
    let state = tempfile::tempdir().unwrap();
    let vars = exclude_vars(state.path(), &[("LOCATE64_EXCLUDE", "ok,[")]);
    let Err(e) = ServerOptions::resolve(None, &vars) else {
        panic!("an invalid pattern must be refused");
    };
    let text = e.to_string();
    assert!(
        text.contains("global exclusion list") && text.contains('['),
        "{text}"
    );
}

#[tokio::test]
async fn a_seeded_root_can_opt_out_of_the_global_list() {
    let state = tempfile::tempdir().unwrap();
    let file = "admin_password = 'pw'\nexclude = ['.git/']\n\
        [databases.d]\n\
        [[databases.d.roots]]\nscan_path = '/mnt/a'\nglobal_exclude = false\n\
        [[databases.d.roots]]\nscan_path = '/mnt/b'\n";
    let s = start(
        ServerOptions::resolve(
            Some(&common::portable_roots(file)),
            &exclude_vars(state.path(), &[]),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let dbs = s.databases("pw").await;
    assert_eq!(entry(&dbs, "d")["roots"][0]["global_exclude"], false);
    assert_eq!(entry(&dbs, "d")["roots"][1]["global_exclude"], true);
}

#[tokio::test]
async fn with_debug_the_setup_flow_logs_no_password_and_no_token_beyond_its_own_line() {
    let state = tempfile::tempdir().unwrap();
    let s = start(options(state.path(), Seed::default())).await.unwrap();
    let token = setup_token(&s.log).expect("a setup token is logged");
    assert_eq!(
        s.set_admin_password("not-the-token", "wrong-pw")
            .await
            .status(),
        403
    );
    assert_eq!(
        s.set_admin_password(&token, "chosen-pw").await.status(),
        204
    );
    assert_eq!(s.sign_in("chosen-pw").await.status(), 200);
    s.log
        .line_containing("`admin` signed in with password")
        .await;

    let lines = s.log.lines();
    for secret in ["chosen-pw", "wrong-pw", "not-the-token"] {
        assert!(!lines.iter().any(|l| l.contains(secret)), "{lines:#?}");
    }
    // the setup token is printed once, on the line made for it
    let with_token = lines.iter().filter(|l| l.contains(&token)).count();
    assert_eq!(with_token, 1, "{lines:#?}");
}
