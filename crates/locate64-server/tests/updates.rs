//! Scheduled and manual Updates, the Update history and what searches see
//! while an Update runs, through `/api/v1`.
use crate::common;

use crate::support;
use crate::support::Gate;

use locate64_server::{
    ManualClock, Seed, SeedDatabase, SeedRoot, SeedUser, Server, ServerOptions, UpdateSettings,
};
use reqwest::Method;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// 2026-01-01 00:00:00 UTC.
const T0: u64 = 1_767_225_600;

#[test]
fn a_gate_dropped_by_a_failing_test_releases_the_held_updates() {
    let gate = Gate::closed();
    let hook = gate.hook();
    let (done, released) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        hook("main");
        let _ = done.send(());
    });
    // the hook is parked in the gate before the "test" fails
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while gate.entered().len() != 1 {
        assert!(std::time::Instant::now() < deadline, "the hook never ran");
        std::thread::yield_now();
    }
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _gate = gate;
        panic!("a test assertion failed while the Update was held");
    }));
    assert!(failed.is_err());
    released
        .recv_timeout(Duration::from_secs(10))
        .expect("the held Update was not released");
}

struct Harness {
    _server: locate64_server::RunningServer,
    state: tempfile::TempDir,
    fixtures: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
    clock: Arc<ManualClock>,
    ticks: Ticks,
    log: crate::test_log::LogCapture,
}

/// Counts the looks of the Server's scheduler at the clock.
#[derive(Clone)]
struct Ticks(Arc<tokio::sync::watch::Sender<usize>>);

impl Ticks {
    fn new() -> Ticks {
        Ticks(Arc::new(tokio::sync::watch::channel(0).0))
    }

    fn hook(&self) -> locate64_server::TickHook {
        let sender = self.0.clone();
        Arc::new(move || sender.send_modify(|n| *n += 1))
    }

    /// Waits until the scheduler has looked at the clock twice more. The
    /// first look may have started before the caller moved the clock, the
    /// second started after; so a schedule due by the clock has been taken
    /// by then, and "nothing was started" can be asserted.
    async fn a_few(&self) {
        let mut rx = self.0.subscribe();
        let target = *rx.borrow() + 2;
        tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|n| *n >= target))
            .await
            .expect("the scheduler did not tick")
            .expect("the Server is gone");
    }
}

struct Setup {
    /// (name, schedule) of the Databases; each scans `<fixtures>/<name>`
    /// (which holds `new.bin`) and starts with an Index holding `old.bin`.
    databases: Vec<(&'static str, Option<&'static str>)>,
    settings: UpdateSettings,
}

impl Setup {
    fn one() -> Setup {
        Setup {
            databases: vec![("main", None)],
            settings: fast_settings(),
        }
    }
}

fn fast_settings() -> UpdateSettings {
    UpdateSettings {
        scheduler_tick: Duration::from_millis(10),
        ..UpdateSettings::default()
    }
}

fn scan_dir(fixtures: &Path, name: &str) -> PathBuf {
    fixtures.join("scan").join(name)
}

async fn harness(setup: Setup) -> Harness {
    let log = crate::test_log::LogCapture::install_debug();
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let databases = setup
        .databases
        .iter()
        .map(|(name, schedule)| {
            let scan = scan_dir(fixtures.path(), name);
            std::fs::create_dir_all(&scan).unwrap();
            std::fs::write(scan.join("new.bin"), b"12345").unwrap();
            let index = fixtures.path().join(format!("{name}.l64"));
            std::fs::write(
                &index,
                common::bytes_of_version(
                    vec![common::dir("/r", 1), common::file("/r/old.bin", 1, 2)],
                    11,
                ),
            )
            .unwrap();
            SeedDatabase {
                name: name.to_string(),
                index_source: Some(index),
                roots: vec![SeedRoot {
                    scan_path: scan,
                    published_path: "/r".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
                schedule: schedule.map(str::to_string),
                ..SeedDatabase::default()
            }
        })
        .collect();
    let clock = Arc::new(ManualClock::new(T0));
    let ticks = Ticks::new();
    let server = Server::start_with_clock(
        ServerOptions {
            updates: UpdateSettings {
                after_scheduler_tick: Some(ticks.hook()),
                ..setup.settings
            },
            ..ServerOptions::new(
                state.path().to_path_buf(),
                Seed {
                    admin_password: Some("pw".into()),
                    databases,
                    users: vec![SeedUser {
                        name: "kid".into(),
                        password: Some("kidpw".into()),
                        disabled: None,
                        rules: None,
                    }],
                    ..Seed::default()
                },
            )
        },
        clock.clone(),
    )
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let kid = support::api_token_for(&http, &base, "kid", "kidpw", "t").await;
    Harness {
        _server: server,
        state,
        fixtures,
        http,
        base,
        admin,
        kid,
        clock,
        ticks,
        log,
    }
}

impl Harness {
    async fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut r = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let status = r.status().as_u16();
        let text = r.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn admin_send(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let body = (!body.is_null()).then_some(body);
        self.send(method, path, &self.admin, body).await
    }

    async fn trigger(&self, token: &str, database: &str) -> (u16, Value) {
        self.send(
            Method::POST,
            &format!("/api/v1/admin/databases/{database}/update"),
            token,
            None,
        )
        .await
    }

    async fn stop(&self, token: &str, database: &str) -> (u16, Value) {
        self.send(
            Method::DELETE,
            &format!("/api/v1/admin/databases/{database}/update"),
            token,
            None,
        )
        .await
    }

    async fn history(&self, database: &str) -> Vec<Value> {
        let (s, v) = self
            .send(
                Method::GET,
                &format!("/api/v1/admin/databases/{database}/updates"),
                &self.admin,
                None,
            )
            .await;
        assert_eq!(s, 200, "{v}");
        v.as_array().unwrap().clone()
    }

    async fn listed(&self, token: &str, database: &str) -> Value {
        let (s, v) = self
            .send(Method::GET, "/api/v1/databases", token, None)
            .await;
        assert_eq!(s, 200);
        v.as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == database)
            .unwrap()
            .clone()
    }

    /// The sorted `update_state` of every Database, as the Admin sees them.
    async fn states(&self) -> Vec<String> {
        let (_, v) = self
            .send(Method::GET, "/api/v1/databases", &self.admin, None)
            .await;
        let mut states: Vec<String> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["update_state"].as_str().unwrap().to_string())
            .collect();
        states.sort();
        states
    }

    /// The first page of a kept result, by the Admin.
    async fn page(&self, id: &str) -> (u16, Value) {
        self.send(
            Method::GET,
            &format!("/api/v1/search/{id}?offset=0"),
            &self.admin,
            None,
        )
        .await
    }

    async fn search(&self, token: &str, query: &str) -> Value {
        let (s, v) = self
            .send(
                Method::POST,
                "/api/v1/search",
                token,
                Some(json!({"query": query})),
            )
            .await;
        assert_eq!(s, 200, "{v}");
        v
    }

    /// Published paths of the Hits of `query`.
    async fn hit_paths(&self, token: &str, query: &str) -> Vec<String> {
        self.search(token, query).await["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["path"].as_str().unwrap().to_string())
            .collect()
    }

    /// The Database has no Update queued or running: a schedule that was
    /// not due has not started one (history is only written at the end).
    async fn assert_idle(&self, database: &str) {
        let state = self.listed(&self.admin, database).await["update_state"].clone();
        assert!(state != "running" && state != "queued", "{state}");
    }

    /// Waits until the Database is no longer queued or running.
    async fn settled(&self, database: &str) {
        support::until("the Database is neither queued nor running", || async {
            let state = self.listed(&self.admin, database).await["update_state"].clone();
            state != "running" && state != "queued"
        })
        .await;
    }
}

#[tokio::test]
async fn the_admin_triggers_an_update_that_lands_in_the_history() {
    let h = harness(Setup::one()).await;
    h.clock.advance(Duration::from_secs(5));
    let (s, body) = h.trigger(&h.admin, "main").await;
    assert_eq!(s, 202, "{body}");
    h.settled("main").await;

    let history = h.history("main").await;
    assert_eq!(history.len(), 1);
    let u = &history[0];
    assert_eq!(u["state"], "succeeded");
    assert_eq!(u["trigger"], "manual");
    assert_eq!(u["started"], T0 + 5);
    // the scanned Root: the Root directory, `new.bin`
    assert_eq!(u["entries"], 2);
    assert_eq!(u["error_count"], 0);
    assert!(u["duration_ms"].is_u64());
    assert_eq!(u["errors"], json!([]));

    let listed = h.listed(&h.admin, "main").await;
    assert_eq!(listed["update_state"], "idle");
    assert_eq!(listed["last_updated"], T0 + 5);
    assert_ne!(listed["index_version"], 11);
}

#[tokio::test]
async fn only_the_admin_triggers_an_update_or_reads_the_history() {
    let h = harness(Setup::one()).await;
    let (s, body) = h.trigger(&h.kid, "main").await;
    assert_eq!((s, &body["code"]), (403, &json!("forbidden")));
    let (s, _) = h
        .send(
            Method::GET,
            "/api/v1/admin/databases/main/updates",
            &h.kid,
            None,
        )
        .await;
    assert_eq!(s, 403);
    let (s, _) = h.trigger("not-a-token", "main").await;
    assert_eq!(s, 401);
    let (s, _) = h.trigger(&h.admin, "ghost").await;
    assert_eq!(s, 404);
    // nothing ran
    assert!(h.history("main").await.is_empty());
}

#[tokio::test]
async fn a_trigger_during_a_running_update_reports_already_running() {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    assert_eq!(h.listed(&h.admin, "main").await["update_state"], "running");

    let (s, body) = h.trigger(&h.admin, "main").await;
    assert_eq!(s, 409);
    assert_eq!(body["code"], "update_already_running");
    assert_eq!(body["args"]["database"], "main");

    gate.allow(1);
    h.settled("main").await;
    // exactly one Update ran, and a new one is accepted again
    assert_eq!(h.history("main").await.len(), 1);
    gate.allow(1);
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    assert_eq!(h.history("main").await.len(), 2);
}

#[tokio::test]
async fn updates_of_different_databases_respect_the_global_limit() {
    let gate = Gate::closed();
    let h = harness(Setup {
        databases: vec![("a", None), ("b", None), ("c", None)],
        settings: UpdateSettings {
            max_concurrent: 2,
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
    })
    .await;
    for name in ["a", "b", "c"] {
        assert_eq!(h.trigger(&h.admin, name).await.0, 202);
    }
    support::until("gate.entered().len() == 2", || async {
        gate.entered().len() == 2
    })
    .await;
    assert_eq!(h.states().await, ["queued", "running", "running"]);
    // the third waits for a slot: nothing else got in
    assert_eq!(gate.entered().len(), 2);

    gate.allow(1);
    support::until("gate.entered().len() == 3", || async {
        gate.entered().len() == 3
    })
    .await;
    gate.allow(2);
    for name in ["a", "b", "c"] {
        h.settled(name).await;
        assert_eq!(h.history(name).await.len(), 1, "{name}");
    }
}

#[tokio::test]
async fn searches_during_an_update_see_the_old_index_and_afterwards_the_new() {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;

    assert_eq!(h.hit_paths(&h.admin, "bin").await, ["/r/old.bin"]);
    assert_eq!(h.listed(&h.admin, "main").await["index_version"], 11);

    gate.allow(1);
    h.settled("main").await;
    assert_eq!(h.hit_paths(&h.admin, "bin").await, ["/r/new.bin"]);
    assert_ne!(h.listed(&h.admin, "main").await["index_version"], 11);
}

#[tokio::test]
async fn paged_results_expire_when_an_update_swaps_in_a_new_index_version() {
    let h = harness(Setup::one()).await;
    let first = h.search(&h.admin, "bin").await;
    let id = first["result_id"].as_str().unwrap().to_string();
    assert_eq!(h.page(&id).await.0, 200);

    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    let (s, body) = h.page(&id).await;
    assert_eq!((s, &body["code"]), (410, &json!("result_expired")));
}

#[tokio::test]
async fn a_missing_root_fails_the_update_and_the_previous_index_keeps_serving() {
    let h = harness(Setup::one()).await;
    std::fs::remove_dir_all(scan_dir(h.fixtures.path(), "main")).unwrap();
    h.clock.advance(Duration::from_secs(7));
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;

    let history = h.history("main").await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["state"], "failed");
    // not applicable: the scan did not finish
    assert_eq!(history[0]["excluded_dirs"], Value::Null);
    assert_eq!(history[0]["started"], T0 + 7);
    assert_eq!(history[0]["entries"], Value::Null);
    assert!(!history[0]["failure"].as_str().unwrap().is_empty());

    let listed = h.listed(&h.admin, "main").await;
    assert_eq!(listed["update_state"], "failed");
    assert_eq!(listed["index_version"], 11);
    assert_eq!(h.hit_paths(&h.admin, "bin").await, ["/r/old.bin"]);
    // the failure message may name the Scan path: Users do not see it
    assert!(!listed.to_string().contains("scan"));

    // once the Root is back, the next Update succeeds and the state recovers
    std::fs::create_dir_all(scan_dir(h.fixtures.path(), "main")).unwrap();
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    assert_eq!(h.listed(&h.admin, "main").await["update_state"], "idle");
    assert_eq!(h.history("main").await.len(), 2);
    assert_eq!(h.history("main").await[0]["state"], "succeeded");
}

#[cfg(unix)]
#[tokio::test]
async fn unreadable_paths_are_counted_in_the_history_and_do_not_fail_the_update() {
    use std::os::unix::fs::PermissionsExt;
    let h = harness(Setup::one()).await;
    let locked = scan_dir(h.fixtures.path(), "main").join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // a superuser reads it anyway: then there is nothing to observe
    let readable = std::fs::read_dir(&locked).is_ok();

    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();

    let u = h.history("main").await.remove(0);
    assert_eq!(u["state"], "succeeded");
    if !readable {
        assert_eq!(u["error_count"], 1);
        let errors = u["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1);
        assert!(errors[0]["path"].as_str().unwrap().ends_with("locked"));
        assert!(errors[0]["message"].is_string());
    }
}

#[tokio::test]
async fn an_error_list_that_cannot_be_replaced_is_a_warning_and_the_update_succeeds() {
    let h = harness(Setup::one()).await;
    // a non-empty directory where the list goes: it can be neither written nor removed
    std::fs::create_dir_all(h.state.path().join("main.errors.zst/x")).unwrap();

    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;

    assert_eq!(h.history("main").await[0]["state"], "succeeded");
    let lines = h.log.lines();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("cannot replace the error list")),
        "{lines:?}"
    );
}

/// Runs an Update of `main` that cannot read the folder `name` in its Root.
/// Needs a user who is not a superuser, who reads it anyway.
#[cfg(unix)]
async fn update_with_unreadable(h: &Harness, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    let locked = scan_dir(h.fixtures.path(), "main").join(name);
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(
        std::fs::read_dir(&locked).is_err(),
        "run this test as a user who is not root"
    );
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_dir(&locked).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn the_admin_downloads_the_stored_error_list_as_it_is() {
    let h = harness(Setup::one()).await;
    update_with_unreadable(&h, "locked").await;

    let r = h
        .http
        .get(format!("{}/api/v1/admin/databases/main/errors", h.base))
        .bearer_auth(&h.admin)
        .header("accept-encoding", "gzip, br, zstd")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let header = |name: &str| {
        r.headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_owned())
    };
    assert_eq!(header("content-type").unwrap(), "application/zstd");
    assert_eq!(header("content-encoding"), None);
    assert_eq!(header("cache-control").unwrap(), "private, no-store");
    let version = header("x-locate64-index-version").unwrap();
    let listed = h.listed(&h.admin, "main").await;
    assert_eq!(version, listed["index_version"].to_string());

    let bytes = r.bytes().await.unwrap();
    let stored = std::fs::read(h.state.path().join("main.errors.zst")).unwrap();
    assert_eq!(bytes.as_ref(), stored.as_slice());
    let list = locate64_core::read_error_list(&bytes).unwrap();
    assert_eq!(list.index_version.to_string(), version);
    assert_eq!(list.errors.len(), 1);
    assert!(list.errors[0].path.ends_with("locked"));
    assert!(!list.errors[0].message.is_empty());
}

#[tokio::test]
async fn an_error_list_is_refused_to_users_and_missing_without_one() {
    let h = harness(Setup::one()).await;
    let get = async |database: &str, token: &str| {
        let path = format!("/api/v1/admin/databases/{database}/errors");
        let (s, v) = h.send(Method::GET, &path, token, None).await;
        (s, v["code"].as_str().unwrap_or_default().to_owned())
    };
    let answer = |s: u16, code: &str| (s, code.to_owned());

    assert_eq!(get("main", &h.admin).await, answer(404, "no_error_list"));
    // a User learns neither whether the list nor whether the Database exists
    assert_eq!(get("main", &h.kid).await, answer(403, "forbidden"));
    assert_eq!(get("ghost", &h.kid).await, answer(403, "forbidden"));
    assert_eq!(get("main", "not-a-token").await.0, 401);
    assert_eq!(get("ghost", &h.admin).await, answer(404, "not_found"));

    // a file outside the Server data directory is not reachable by name
    std::fs::write(h.fixtures.path().join("outside.errors.zst"), b"secret").unwrap();
    let up = h.fixtures.path().join("outside");
    let up = locate64_core::percent_encode_component(&format!("../../{}", up.display()));
    assert_eq!(get(&up, &h.admin).await, answer(404, "not_found"));
}

#[cfg(unix)]
#[tokio::test]
async fn the_client_gets_the_error_list_none_or_the_refusal() {
    let h = harness(Setup::one()).await;
    let client = locate64_client::Client::new(&h.base, locate64_client::Trust::System).unwrap();
    let get = async |database: &str, token: &str| {
        client
            .error_list(database, Some(token))
            .await
            .map_err(|e| e.to_string())
    };

    assert_eq!(get("main", &h.admin).await, Ok(None));
    update_with_unreadable(&h, "locked").await;
    let list = get("main", &h.admin).await.unwrap().unwrap();
    assert_eq!(
        list.index_version,
        h.listed(&h.admin, "main").await["index_version"]
    );
    assert!(list.errors[0].path.ends_with("locked"));

    let refused = |status: &str| Err(format!("the Server answered {status}"));
    assert_eq!(get("main", &h.kid).await, refused("403 (forbidden)"));
    assert_eq!(get("ghost", &h.admin).await, refused("404 (not_found)"));
    assert_eq!(
        get("main", "not-a-token").await,
        refused("401 (unauthenticated)")
    );

    std::fs::write(h.state.path().join("main.errors.zst"), b"damaged").unwrap();
    assert_eq!(get("main", &h.admin).await, Ok(None));
}

/// The history's `error_list` marks, newest record first.
async fn error_list_marks(h: &Harness) -> Vec<Value> {
    let history = h.history("main").await;
    history.iter().map(|u| u["error_list"].clone()).collect()
}

#[cfg(unix)]
#[tokio::test]
async fn the_history_marks_only_the_record_of_the_stored_error_list() {
    let h = harness(Setup::one()).await;
    let list = h.state.path().join("main.errors.zst");
    let (no, yes) = (Value::Null, json!(true));

    update_with_unreadable(&h, "first").await;
    let first = std::fs::read(&list).unwrap();
    update_with_unreadable(&h, "second").await;
    assert_eq!(error_list_marks(&h).await, [yes.clone(), no.clone()]);

    // a failed Update keeps the list, and the record it belongs to the mark
    let scan = scan_dir(h.fixtures.path(), "main");
    let away = scan.with_extension("away");
    std::fs::rename(&scan, &away).unwrap();
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    std::fs::rename(&away, &scan).unwrap();
    assert_eq!(h.history("main").await[0]["state"], "failed");
    assert_eq!(
        error_list_marks(&h).await,
        [no.clone(), yes.clone(), no.clone()]
    );

    // a crash between the Index and the list leaves an older list: the mark
    // follows the list, not the Index
    std::fs::write(&list, &first).unwrap();
    assert_eq!(
        error_list_marks(&h).await,
        [no.clone(), no.clone(), yes.clone()]
    );

    // an Update without errors leaves no list, so no mark
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    assert_eq!(error_list_marks(&h).await, vec![no; 4]);
}

#[tokio::test]
async fn a_damaged_error_list_marks_no_record_and_is_a_warning() {
    let h = harness(Setup::one()).await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    let warned = |h: &Harness| {
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("error list of `main`"))
    };

    // no list at all is nothing to warn about
    assert_eq!(error_list_marks(&h).await, [Value::Null]);
    assert!(!warned(&h), "{:?}", h.log.lines());

    std::fs::write(h.state.path().join("main.errors.zst"), b"damaged").unwrap();
    assert_eq!(error_list_marks(&h).await, [Value::Null]);
    assert!(warned(&h), "{:?}", h.log.lines());
}

const MINUTE: Duration = Duration::from_secs(60);

fn definition(h: &Harness, name: &str, schedule: Value) -> Value {
    json!({
        "schedule": schedule,
        "roots": [{"scan_path": scan_dir(h.fixtures.path(), name), "published_path": "/r"}],
    })
}

#[tokio::test]
async fn an_interval_schedule_fires_an_update_when_the_clock_reaches_it() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    h.clock.advance(59 * MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert!(h.history("main").await.is_empty());

    h.clock.advance(MINUTE);
    support::until("h.history(\"main\").await.len() == 1", || async {
        h.history("main").await.len() == 1
    })
    .await;
    let u = &h.history("main").await[0];
    assert_eq!(u["trigger"], "schedule");
    assert_eq!(u["state"], "succeeded");
    assert_eq!(u["started"], T0 + 3600);
    assert_eq!(h.hit_paths(&h.admin, "bin").await, ["/r/new.bin"]);

    // and again an hour after that, not before
    h.settled("main").await;
    h.clock.advance(59 * MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert_eq!(h.history("main").await.len(), 1);
    h.clock.advance(MINUTE);
    support::until("h.history(\"main\").await.len() == 2", || async {
        h.history("main").await.len() == 2
    })
    .await;
}

#[tokio::test]
async fn a_clock_that_jumps_over_many_periods_fires_one_update() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    h.clock.advance(10 * 60 * MINUTE);
    support::until("!h.history(\"main\").await.is_empty()", || async {
        !h.history("main").await.is_empty()
    })
    .await;
    h.settled("main").await;
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert_eq!(h.history("main").await.len(), 1);
}

#[tokio::test]
async fn a_cron_schedule_fires_at_its_utc_time() {
    let h = harness(Setup::one()).await;
    // 03:30 every day; the clock starts at 00:00 UTC
    let (s, body) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/databases/main",
            definition(&h, "main", json!("30  3 * * *")),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["schedule"], "30 3 * * *");

    h.clock.advance(209 * MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert!(h.history("main").await.is_empty());
    h.clock.advance(MINUTE);
    support::until("h.history(\"main\").await.len() == 1", || async {
        h.history("main").await.len() == 1
    })
    .await;
    assert_eq!(h.history("main").await[0]["started"], T0 + 210 * 60);

    // the next one is the following day
    h.settled("main").await;
    h.clock.advance(24 * 60 * MINUTE - MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert_eq!(h.history("main").await.len(), 1);
    h.clock.advance(MINUTE);
    support::until("h.history(\"main\").await.len() == 2", || async {
        h.history("main").await.len() == 2
    })
    .await;
}

#[tokio::test]
async fn cron_day_of_week_and_month_fields_are_honoured() {
    let h = harness(Setup::one()).await;
    // 2026-01-01 is a Thursday. Mondays (1) at 12:00 in January, February
    // or March: the first is 2026-01-05.
    let (s, body) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/databases/main",
            definition(&h, "main", json!("0 12 * 1-3 1")),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    // 2026-01-05 11:59
    h.clock
        .advance(Duration::from_secs(4 * 86_400 + 11 * 3600 + 59 * 60));
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert!(h.history("main").await.is_empty());
    h.clock.advance(MINUTE);
    support::until("h.history(\"main\").await.len() == 1", || async {
        h.history("main").await.len() == 1
    })
    .await;
    assert_eq!(
        h.history("main").await[0]["started"],
        T0 + 4 * 86_400 + 12 * 3600
    );
}

#[tokio::test]
async fn changing_or_removing_a_schedule_takes_effect_without_a_restart() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    // moved to every 2 hours at 00:00: not due after one hour
    let (s, _) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/databases/main",
            definition(&h, "main", json!("every 2h")),
        )
        .await;
    assert_eq!(s, 200);
    h.clock.advance(119 * MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert!(h.history("main").await.is_empty());
    h.clock.advance(MINUTE);
    support::until("h.history(\"main\").await.len() == 1", || async {
        h.history("main").await.len() == 1
    })
    .await;
    h.settled("main").await;

    // removed: nothing fires any more
    let (s, _) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/databases/main",
            definition(&h, "main", Value::Null),
        )
        .await;
    assert_eq!(s, 200);
    h.clock.advance(100 * 60 * MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert_eq!(h.history("main").await.len(), 1);
}

#[tokio::test]
async fn a_due_schedule_skips_a_database_whose_update_is_still_running() {
    let gate = Gate::closed();
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    h.clock.advance(60 * MINUTE);
    h.ticks.a_few().await;
    // the schedule was due but not queued behind the running Update
    gate.allow(1);
    h.settled("main").await;
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert_eq!(h.history("main").await.len(), 1);
    assert_eq!(gate.entered().len(), 1);
}

#[tokio::test]
async fn invalid_schedules_are_field_errors() {
    let h = harness(Setup::one()).await;
    for bad in [
        "whenever",
        "* * *",
        "* * * * * *",
        "60 * * * *",
        "* 24 * * *",
        "* * 0 * *",
        "* * * 13 *",
        "* * * * 8",
        "*/0 * * * *",
        "5-1 * * * *",
        "a * * * *",
        "0 0 31 2 *",
        "every 0m",
    ] {
        let (s, body) = h
            .admin_send(
                Method::PUT,
                "/api/v1/admin/databases/main",
                definition(&h, "main", json!(bad)),
            )
            .await;
        assert_eq!(s, 400, "{bad}: {body}");
        assert_eq!(body["args"]["errors"][0]["field"], "schedule", "{bad}");
    }
    for good in [
        "*/15 * * * *",
        "0 0 1,15 * *",
        "0 9-17/2 * * 1-5",
        "0 0 * * 7",
    ] {
        let (s, body) = h
            .admin_send(
                Method::PUT,
                "/api/v1/admin/databases/main",
                definition(&h, "main", json!(good)),
            )
            .await;
        assert_eq!(s, 200, "{good}: {body}");
    }
}

#[tokio::test]
async fn a_database_cannot_be_deleted_while_its_update_runs() {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    let (s, body) = h
        .admin_send(Method::DELETE, "/api/v1/admin/databases/main", Value::Null)
        .await;
    assert_eq!((s, &body["code"]), (409, &json!("update_already_running")));
    gate.allow(1);
    h.settled("main").await;
    let (s, _) = h
        .admin_send(Method::DELETE, "/api/v1/admin/databases/main", Value::Null)
        .await;
    assert_eq!(s, 204);
}

fn env_of<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |k| {
        vars.iter()
            .find(|(name, _)| *name == k)
            .map(|(_, v)| v.to_string())
    }
}

#[test]
fn schedules_and_the_update_limit_are_seeded_from_the_file_or_variables() {
    let file = r#"
max_concurrent_updates = 3
[databases.main]
schedule = "30  3 * * *"
roots = [{ scan_path = "/data", published_path = "/d" }]
[databases.other]
roots = [{ scan_path = "/other" }]
"#;
    let options = ServerOptions::resolve(
        Some(&common::portable_roots(file)),
        &env_of(&[("LOCATE64_DATA_DIR", "/x")]),
    )
    .unwrap();
    assert_eq!(options.updates.max_concurrent, 3);
    let schedule = |options: &ServerOptions, name: &str| {
        options
            .seed
            .databases
            .iter()
            .find(|d| d.name == name)
            .unwrap()
            .schedule
            .clone()
    };
    assert_eq!(schedule(&options, "main").as_deref(), Some("30 3 * * *"));
    assert_eq!(schedule(&options, "other"), None);

    // a variable wins over the file, and can define a Database by itself
    let extra_root = common::root("/e");
    let vars = [
        ("LOCATE64_DATA_DIR", "/x"),
        ("LOCATE64_MAX_CONCURRENT_UPDATES", "1"),
        ("LOCATE64_DATABASES", "main,extra"),
        ("LOCATE64_DATABASE_MAIN_SCHEDULE", "every 6h"),
        ("LOCATE64_DATABASE_EXTRA_ROOTS", extra_root.as_str()),
        ("LOCATE64_DATABASE_EXTRA_SCHEDULE", "0 4 * * 1"),
    ];
    let options =
        ServerOptions::resolve(Some(&common::portable_roots(file)), &env_of(&vars)).unwrap();
    assert_eq!(options.updates.max_concurrent, 1);
    assert_eq!(schedule(&options, "main").as_deref(), Some("every 6h"));
    assert_eq!(schedule(&options, "extra").as_deref(), Some("0 4 * * 1"));
}

#[test]
fn an_invalid_seeded_schedule_is_a_startup_error_naming_the_database() {
    let bad = r#"
[databases.main]
schedule = "sometimes"
roots = [{ scan_path = "/data" }]
"#;
    let err = ServerOptions::resolve(Some(bad), &env_of(&[("LOCATE64_DATA_DIR", "/x")]))
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("database `main`") && err.contains("schedule"),
        "{err}"
    );

    let vars = [
        ("LOCATE64_DATA_DIR", "/x"),
        ("LOCATE64_DATABASES", "main"),
        ("LOCATE64_DATABASE_MAIN_ROOTS", "/data"),
        ("LOCATE64_DATABASE_MAIN_SCHEDULE", "61 * * * *"),
    ];
    let err = ServerOptions::resolve(None, &env_of(&vars))
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("database `main`") && err.contains("minute"),
        "{err}"
    );

    let zero = [
        ("LOCATE64_DATA_DIR", "/x"),
        ("LOCATE64_MAX_CONCURRENT_UPDATES", "0"),
    ];
    assert!(ServerOptions::resolve(None, &env_of(&zero)).is_err());
}

#[tokio::test]
async fn a_seeded_schedule_shows_in_the_definition_and_an_absent_one_leaves_the_stored_one() {
    let h = harness(Setup {
        databases: vec![("main", Some("  every   6h "))],
        ..Setup::one()
    })
    .await;
    let (s, body) = h
        .admin_send(Method::GET, "/api/v1/admin/databases/main", Value::Null)
        .await;
    assert_eq!(s, 200);
    assert_eq!(body["schedule"], "every 6h");
    // the Admin changes it; a seed that states none (the next start, here
    // another Server on the same data) keeps the stored one
    let (s, _) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/databases/main",
            definition(&h, "main", json!("every 2d")),
        )
        .await;
    assert_eq!(s, 200);
    let restarted = Server::start(ServerOptions::new(
        h.state.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            databases: vec![SeedDatabase {
                name: "main".into(),
                roots: vec![SeedRoot {
                    scan_path: scan_dir(h.fixtures.path(), "main"),
                    published_path: "/r".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
                ..SeedDatabase::default()
            }],
            ..Seed::default()
        },
    ))
    .await
    .unwrap();
    let (s, body) = h
        .http
        .get(format!(
            "http://{}/api/v1/admin/databases/main",
            restarted.addr()
        ))
        .bearer_auth(&h.admin)
        .send()
        .await
        .map(|r| (r.status().as_u16(), r))
        .unwrap();
    assert_eq!(s, 200);
    assert_eq!(body.json::<Value>().await.unwrap()["schedule"], "every 2d");
}

/// Starts a second Server on the first one's data, with its own clock.
async fn restarted(h: &Harness, clock_at: u64) -> (locate64_server::RunningServer, Ticks) {
    let ticks = Ticks::new();
    let server = Server::start_with_clock(
        ServerOptions {
            updates: UpdateSettings {
                after_scheduler_tick: Some(ticks.hook()),
                ..fast_settings()
            },
            ..ServerOptions::new(
                h.state.path().to_path_buf(),
                Seed {
                    admin_password: Some("pw".into()),
                    databases: vec![SeedDatabase {
                        name: "main".into(),
                        roots: vec![SeedRoot {
                            scan_path: scan_dir(h.fixtures.path(), "main"),
                            published_path: "/r".into(),
                            exclude: vec![],
                            global_exclude: true,
                        }],
                        schedule: Some("every 1h".into()),
                        ..SeedDatabase::default()
                    }],
                    ..Seed::default()
                },
            )
        },
        Arc::new(ManualClock::new(clock_at)),
    )
    .await
    .unwrap();
    (server, ticks)
}

async fn assert_idle_at(h: &Harness, server: &locate64_server::RunningServer) {
    let list: Vec<Value> = h
        .http
        .get(format!("http://{}/api/v1/databases", server.addr()))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let state = list.iter().find(|d| d["name"] == "main").unwrap()["update_state"].clone();
    assert!(state != "running" && state != "queued", "{state}");
}

async fn history_at(h: &Harness, server: &locate64_server::RunningServer) -> Vec<Value> {
    h.http
        .get(format!(
            "http://{}/api/v1/admin/databases/main/updates",
            server.addr()
        ))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap()
        .json::<Vec<Value>>()
        .await
        .unwrap()
}

#[tokio::test]
async fn an_interval_schedule_counts_from_the_last_scheduled_update_across_a_restart() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    h.clock.advance(60 * MINUTE);
    support::until("h.history(\"main\").await.len() == 1", || async {
        h.history("main").await.len() == 1
    })
    .await;
    h.settled("main").await;

    // the Server restarts two hours after that Update: the next one is
    // overdue and runs once, not another hour after the start
    let (server, ticks) = restarted(&h, T0 + 3600 + 7200).await;
    support::until("history_at(&h, &server).await.len() == 2", || async {
        history_at(&h, &server).await.len() == 2
    })
    .await;
    ticks.a_few().await;
    assert_idle_at(&h, &server).await;
    let history = history_at(&h, &server).await;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["trigger"], "schedule");
    assert_eq!(history[0]["started"], T0 + 3600 + 7200);
}

#[tokio::test]
async fn a_manual_update_does_not_move_the_schedule_across_a_restart() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    // no scheduled Update has run, so the schedule counts from the start
    // (as it does in a running Server), not from the manual one
    let (server, ticks) = restarted(&h, T0 + 7200).await;
    ticks.a_few().await;
    assert_idle_at(&h, &server).await;
    assert_eq!(history_at(&h, &server).await.len(), 1);
}

#[test]
fn the_update_limit_is_capped() {
    for (vars, named) in [
        (
            vec![
                ("LOCATE64_DATA_DIR", "/x"),
                ("LOCATE64_MAX_CONCURRENT_UPDATES", "65"),
            ],
            "LOCATE64_MAX_CONCURRENT_UPDATES",
        ),
        (
            vec![
                ("LOCATE64_DATA_DIR", "/x"),
                ("LOCATE64_MAX_CONCURRENT_UPDATES", "99999999999999"),
            ],
            "LOCATE64_MAX_CONCURRENT_UPDATES",
        ),
    ] {
        let err = ServerOptions::resolve(None, &env_of(&vars))
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains(named) && err.contains("64"), "{err}");
    }
    let err = ServerOptions::resolve(
        Some("max_concurrent_updates = 1000"),
        &env_of(&[("LOCATE64_DATA_DIR", "/x")]),
    )
    .err()
    .unwrap()
    .to_string();
    assert!(err.contains("max_concurrent_updates"), "{err}");
    let ok = [
        ("LOCATE64_DATA_DIR", "/x"),
        ("LOCATE64_MAX_CONCURRENT_UPDATES", "64"),
    ];
    assert_eq!(
        ServerOptions::resolve(None, &env_of(&ok))
            .unwrap()
            .updates
            .max_concurrent,
        64
    );
}

#[tokio::test]
async fn stopping_a_running_update_records_cancelled_and_keeps_the_previous_index() {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;

    let (s, body) = h.stop(&h.admin, "main").await;
    assert_eq!(s, 202, "{body}");
    gate.allow(1);
    h.settled("main").await;

    let history = h.history("main").await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["state"], "cancelled");
    assert_eq!(history[0]["failure"], Value::Null);
    assert_eq!(h.listed(&h.admin, "main").await["index_version"], 11);
    assert_eq!(h.hit_paths(&h.admin, "bin").await, ["/r/old.bin"]);
    // a cancelled Update is not a failure
    assert_eq!(h.listed(&h.admin, "main").await["update_state"], "idle");
    // a new Update is accepted afterwards
    gate.allow(1);
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
}

#[tokio::test]
async fn stopping_a_queued_update_removes_it_without_running() {
    let gate = Gate::closed();
    let h = harness(Setup {
        databases: vec![("a", None), ("b", None)],
        settings: UpdateSettings {
            max_concurrent: 1,
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "a").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "b").await.0, 202);
    assert_eq!(h.listed(&h.admin, "b").await["update_state"], "queued");

    assert_eq!(h.stop(&h.admin, "b").await.0, 202);
    h.settled("b").await;
    assert_eq!(h.history("b").await[0]["state"], "cancelled");
    gate.allow(1);
    h.settled("a").await;
    assert_eq!(h.history("a").await[0]["state"], "succeeded");
    // b never reached the scan
    assert_eq!(gate.entered(), ["a"]);
}

#[tokio::test]
async fn stopping_needs_an_admin_and_a_running_update() {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    let (s, body) = h.stop(&h.admin, "main").await;
    assert_eq!((s, &body["code"]), (409, &json!("not_running")));
    assert_eq!(h.stop(&h.admin, "ghost").await.0, 404);
    assert_eq!(h.stop("not-a-token", "main").await.0, 401);

    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    let (s, body) = h.stop(&h.kid, "main").await;
    assert_eq!((s, &body["code"]), (403, &json!("forbidden")));
    // the Update was not stopped
    gate.allow(1);
    h.settled("main").await;
    assert_eq!(h.history("main").await[0]["state"], "succeeded");
}

#[tokio::test]
async fn a_cancelled_scheduled_update_does_not_run_again_before_its_next_tick() {
    let gate = Gate::closed();
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
    })
    .await;
    h.clock.advance(60 * MINUTE);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    assert_eq!(h.stop(&h.admin, "main").await.0, 202);
    gate.allow(1);
    h.settled("main").await;
    let history = h.history("main").await;
    assert_eq!(history[0]["state"], "cancelled");
    assert_eq!(history[0]["trigger"], "schedule");

    h.clock.advance(59 * MINUTE);
    h.ticks.a_few().await;
    h.assert_idle("main").await;
    assert_eq!(h.history("main").await.len(), 1);
    assert_eq!(gate.entered().len(), 1);
    h.clock.advance(MINUTE);
    gate.allow(1);
    support::until("h.history(\"main\").await.len() == 2", || async {
        h.history("main").await.len() == 2
    })
    .await;
}

#[tokio::test]
async fn an_update_stopped_during_the_scan_keeps_the_previous_index() {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            during_scan: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    // the scan is under way: it is held at its first progress snapshot
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    assert_eq!(h.stop(&h.admin, "main").await.0, 202);
    gate.allow(1);
    h.settled("main").await;

    assert_eq!(h.history("main").await[0]["state"], "cancelled");
    assert_eq!(h.listed(&h.admin, "main").await["index_version"], 11);
    assert_eq!(h.hit_paths(&h.admin, "bin").await, ["/r/old.bin"]);
    // nothing left to stop
    let (s, body) = h.stop(&h.admin, "main").await;
    assert_eq!((s, &body["code"]), (409, &json!("not_running")));
}

#[tokio::test]
async fn a_server_update_skips_the_global_list_unless_the_root_opts_out() {
    let h = harness(Setup {
        databases: vec![("main", None), ("other", None)],
        settings: fast_settings(),
    })
    .await;
    for name in ["main", "other"] {
        let scan = scan_dir(h.fixtures.path(), name);
        std::fs::create_dir_all(scan.join("deep/node_modules")).unwrap();
        std::fs::write(scan.join("deep/node_modules/inner.bin"), b"1").unwrap();
        std::fs::write(scan.join("deep/keep.bin"), b"1").unwrap();
    }
    let scan = scan_dir(h.fixtures.path(), "main");
    let (s, body) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/exclude",
            json!({"patterns": ["node_modules/"]}),
        )
        .await;
    assert_eq!(s, 200, "{body}");

    for name in ["main", "other"] {
        assert_eq!(h.trigger(&h.admin, name).await.0, 202);
        h.settled(name).await;
    }
    // every Database skips it: both Indexes hold only the two kept files
    let mut paths = h.hit_paths(&h.admin, "bin").await;
    paths.sort();
    assert_eq!(
        paths,
        [
            "/r/deep/keep.bin",
            "/r/deep/keep.bin",
            "/r/new.bin",
            "/r/new.bin"
        ]
    );
    assert_eq!(
        h.hit_paths(&h.admin, "node_modules").await,
        Vec::<String>::new()
    );

    // the Root opts out
    let (s, body) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/databases/main/roots/0",
            json!({"scan_path": scan.display().to_string(), "published_path": "/r", "global_exclude": false}),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["roots"][0]["global_exclude"], false);
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;
    let mut paths = h.hit_paths(&h.admin, "bin").await;
    paths.sort();
    // `other` still skips it, `main` no longer does
    assert_eq!(
        paths,
        [
            "/r/deep/keep.bin",
            "/r/deep/keep.bin",
            "/r/deep/node_modules/inner.bin",
            "/r/new.bin",
            "/r/new.bin"
        ]
    );
}

#[tokio::test]
async fn the_update_history_records_how_many_directories_the_exclusions_skipped() {
    let h = harness(Setup::one()).await;
    let scan = scan_dir(h.fixtures.path(), "main");
    std::fs::create_dir_all(scan.join("a/node_modules/deep")).unwrap();
    std::fs::create_dir_all(scan.join("node_modules")).unwrap();
    let (s, body) = h
        .admin_send(
            Method::PUT,
            "/api/v1/admin/exclude",
            json!({"patterns": ["node_modules/"]}),
        )
        .await;
    assert_eq!(s, 200, "{body}");

    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    h.settled("main").await;

    let history = h.history("main").await;
    // two excluded directories; the one inside is not counted again
    assert_eq!(history[0]["excluded_dirs"], 2);
}

/// An Update whose history entry is written and which is held there, before
/// it lets go of the Database.
async fn held_after_record() -> (Harness, Gate) {
    let gate = Gate::closed();
    let h = harness(Setup {
        settings: UpdateSettings {
            after_record: Some(gate.hook()),
            ..fast_settings()
        },
        ..Setup::one()
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    assert_eq!(h.history("main").await.len(), 1);
    (h, gate)
}

#[tokio::test]
async fn a_trigger_sent_once_the_history_shows_an_update_waits_for_the_release_and_is_accepted() {
    let (h, gate) = held_after_record().await;
    let mut pending = Box::pin(h.trigger(&h.admin, "main"));
    // still waiting for the Database while the Update holds it
    assert!(
        tokio::time::timeout(Duration::from_millis(200), pending.as_mut())
            .await
            .is_err()
    );
    gate.allow(1);
    let (s, body) = pending.await;
    assert_eq!(s, 202, "{body}");
    gate.allow(1);
    support::until("the second Update is in the history", || async {
        h.history("main").await.len() == 2
    })
    .await;
    h.settled("main").await;
}

#[tokio::test]
async fn a_due_schedule_waits_for_a_database_whose_update_is_being_recorded() {
    let gate = Gate::closed();
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        settings: UpdateSettings {
            after_record: Some(gate.hook()),
            ..fast_settings()
        },
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    assert_eq!(h.history("main").await.len(), 1);
    h.clock.advance(60 * MINUTE);
    h.ticks.a_few().await;
    // the schedule was due while the Database was finishing: it is not lost
    gate.allow(1);
    support::until("the scheduled Update reaches the gate", || async {
        gate.entered().len() == 2
    })
    .await;
    gate.allow(1);
    support::until("the scheduled Update is in the history", || async {
        h.history("main").await.len() == 2
    })
    .await;
    assert_eq!(h.history("main").await[0]["trigger"], "schedule");
    h.settled("main").await;
}

#[tokio::test]
async fn a_stop_after_the_history_shows_an_update_is_not_running() {
    let (h, gate) = held_after_record().await;
    let (s, body) = h.stop(&h.admin, "main").await;
    assert_eq!((s, &body["code"]), (409, &json!("not_running")));
    gate.allow(1);
    h.settled("main").await;
    assert_eq!(h.history("main").await[0]["state"], "succeeded");
}

/// The index of the first line that contains `text`, after the `from`th.
fn line_at(lines: &[String], from: usize, text: &str) -> usize {
    from + lines[from..]
        .iter()
        .position(|l| l.contains(text))
        .unwrap_or_else(|| panic!("no line with `{text}` after {from}; got {lines:#?}"))
}

#[tokio::test]
async fn a_scheduled_update_logs_why_it_started_and_each_roots_progress_in_order() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    h.clock.advance(59 * MINUTE);
    h.ticks.a_few().await;
    let skipped = h.log.line_containing("`main` not due").await;
    assert!(skipped.contains("every 1h"), "{skipped}");

    h.clock.advance(MINUTE);
    h.log.line_containing("update of `main` finished").await;
    let lines = h.log.lines();
    let decision = line_at(&lines, 0, "`main` is due");
    assert!(lines[decision].contains("every 1h"), "{lines:#?}");
    let started = line_at(&lines, decision, "update of `main` started");
    let root_start = line_at(&lines, started, "Root /r started");
    let root_end = line_at(&lines, root_start, "Root /r finished");
    assert!(lines[root_end].contains("2 Entries"), "{lines:#?}");
    assert!(lines[root_end].contains(" ms"), "{lines:#?}");
    line_at(&lines, root_end, "update of `main` finished");
}

#[tokio::test]
async fn a_due_schedule_logs_why_it_skipped_a_running_database() {
    let gate = Gate::closed();
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        settings: UpdateSettings {
            before_scan: Some(gate.hook()),
            ..fast_settings()
        },
    })
    .await;
    assert_eq!(h.trigger(&h.admin, "main").await.0, 202);
    support::until("gate.entered().len() == 1", || async {
        gate.entered().len() == 1
    })
    .await;
    h.clock.advance(60 * MINUTE);
    let line = h
        .log
        .line_containing("scheduled update of `main` skipped")
        .await;
    assert!(line.contains("already in progress"), "{line}");
    gate.allow(1);
    h.settled("main").await;
}

#[tokio::test]
async fn a_schedule_that_is_not_due_is_logged_once_with_its_next_time_in_utc() {
    let h = harness(Setup {
        databases: vec![("main", Some("every 1h"))],
        ..Setup::one()
    })
    .await;
    h.ticks.a_few().await;
    h.clock.advance(MINUTE);
    h.ticks.a_few().await;
    let lines = h.log.lines();
    let not_due: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("`main` not due"))
        .collect();
    assert_eq!(not_due.len(), 1, "{lines:#?}");
    assert!(
        not_due[0].contains("2026-01-01 01:00:00 UTC"),
        "{}",
        not_due[0]
    );
}
