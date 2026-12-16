//! Audit records of sign-ins, User and Access-rule changes, API tokens and
//! Updates, and the Rule-set view cache metrics, through `/api/v1`.
use crate::common;

use crate::support;

use locate64_server::{
    ActorKind, AuditRecord, HeaderAuth, ManualClock, Outcome, SearchSettings, Seed, SeedDatabase,
    SeedRoot, Server, ServerOptions, TrustedProxies, UpdateSettings,
};
use reqwest::Method;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const T0: u64 = 1_767_225_600;
const ADMIN_PASSWORD: &str = "adm1n-p4ssw0rd-xyzzy";

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    scan: std::path::PathBuf,
    clock: Arc<ManualClock>,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
    log: crate::test_log::LogCapture,
    http: reqwest::Client,
    base: String,
}

struct Opts {
    view_cache_views: usize,
    trusted_proxies: &'static str,
    header: Option<&'static str>,
    schedule: Option<&'static str>,
    auto_create: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            view_cache_views: 8,
            trusted_proxies: "",
            header: None,
            schedule: None,
            auto_create: true,
        }
    }
}

async fn harness(view_cache_views: usize) -> Harness {
    harness_with(Opts {
        view_cache_views,
        ..Opts::default()
    })
    .await
}

async fn harness_with(opts: Opts) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    std::fs::write(scan.join("new.bin"), b"12345").unwrap();
    let index = fixtures.path().join("main.l64");
    std::fs::write(
        &index,
        common::bytes_of(
            vec![
                common::dir("/r", 1),
                common::dir("/r/a", 1),
                common::file("/r/a/a.bin", 1, 2),
                common::dir("/r/b", 1),
                common::file("/r/b/b.bin", 1, 2),
                common::dir("/r/c", 1),
                common::file("/r/c/c.bin", 1, 2),
            ],
            None,
        ),
    )
    .unwrap();
    let audit = Arc::new(Mutex::new(Vec::new()));
    let log = crate::test_log::LogCapture::install();
    let audit_sink = audit.clone();
    let clock = Arc::new(ManualClock::new(T0));
    let server = Server::start_with_clock(
        ServerOptions {
            audit: Some(Arc::new(move |r: &AuditRecord| {
                audit_sink.lock().unwrap().push(r.clone())
            })),
            search: SearchSettings {
                view_cache_views: opts.view_cache_views,
                ..SearchSettings::default()
            },
            updates: UpdateSettings {
                scheduler_tick: Duration::from_millis(10),
                ..UpdateSettings::default()
            },
            trusted_proxies: TrustedProxies::parse(opts.trusted_proxies).unwrap(),
            header_auth: HeaderAuth::new(opts.header, opts.auto_create).unwrap(),
            ..ServerOptions::new(
                state.path().to_path_buf(),
                Seed {
                    admin_password: Some(ADMIN_PASSWORD.into()),
                    databases: vec![SeedDatabase {
                        name: "main".into(),
                        index_source: Some(index),
                        roots: vec![SeedRoot {
                            scan_path: scan.clone(),
                            published_path: "/r".into(),
                            exclude: vec![],
                            global_exclude: true,
                        }],
                        schedule: opts.schedule.map(str::to_string),
                        ..SeedDatabase::default()
                    }],
                    users: vec![],
                    ..Seed::default()
                },
            )
        },
        clock.clone(),
    )
    .await
    .unwrap();
    let base = format!("http://{}", server.addr());
    Harness {
        _server: server,
        _dirs: (fixtures, state),
        scan,
        clock,
        audit,
        log,
        http: reqwest::Client::new(),
        base,
    }
}

impl Harness {
    async fn sign_in(&self, user: &str, password: &str) -> reqwest::Response {
        self.sign_in_via(user, password, None).await
    }

    /// A sign-in that carries `X-Forwarded-For`.
    async fn sign_in_via(
        &self,
        user: &str,
        password: &str,
        forwarded_for: Option<&str>,
    ) -> reqwest::Response {
        let mut r = self
            .http
            .post(format!("{}/api/v1/session", self.base))
            .json(&json!({"username": user, "password": password}));
        if let Some(f) = forwarded_for {
            r = r.header("x-forwarded-for", f);
        }
        r.send().await.unwrap()
    }

    fn rate_limited(&self) -> Vec<AuditRecord> {
        self.records("sign_in")
            .into_iter()
            .filter(|r| r.outcome == Outcome::RateLimited)
            .collect()
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut r = self.http.request(method, format!("{}{path}", self.base));
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let status = r.status().as_u16();
        let text = r.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn admin_token(&self) -> String {
        support::api_token_for(&self.http, &self.base, "admin", ADMIN_PASSWORD, "t").await
    }

    fn records(&self, action: &str) -> Vec<AuditRecord> {
        self.audit
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.action == action)
            .cloned()
            .collect()
    }

    /// Everything the Server wrote anywhere: audit lines, debug text of the
    /// records and the operational log.
    fn everything_logged(&self) -> String {
        let mut text = self.log.lines().join("\n");
        for r in self.audit.lock().unwrap().iter() {
            text.push('\n');
            text.push_str(&r.to_json_line());
            text.push('\n');
            text.push_str(&format!("{r:?}"));
        }
        text
    }

    async fn metrics(&self, token: &str) -> Value {
        let (s, v) = self
            .send(Method::GET, "/api/v1/admin/metrics", Some(token), None)
            .await;
        assert_eq!(s, 200, "{v}");
        v
    }
}

#[tokio::test]
async fn password_sign_ins_are_audited_with_actor_address_and_outcome_but_never_the_password() {
    let h = harness(8).await;
    let wrong = "wr0ng-p4ssw0rd-plugh";
    assert_eq!(h.sign_in("admin", wrong).await.status(), 401);
    assert_eq!(h.sign_in("admin", ADMIN_PASSWORD).await.status(), 200);

    let records = h.records("sign_in");
    assert_eq!(records.len(), 2, "{records:?}");
    let (failed, ok) = (&records[0], &records[1]);
    assert_eq!(failed.outcome, Outcome::Failure);
    assert_eq!(failed.actor, "admin", "the attempted username");
    assert_eq!(failed.actor_kind, ActorKind::Attempted);
    assert_eq!(ok.actor_kind, ActorKind::User);
    assert_eq!(failed.target, "password");
    assert_eq!(failed.client_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(failed.time, T0);
    assert_eq!(ok.outcome, Outcome::Success);
    assert_eq!(ok.actor, "admin");

    // a line is one JSON object with the four fields
    let line: Value = serde_json::from_str(&ok.to_json_line()).unwrap();
    assert_eq!(line["action"], "sign_in");
    assert_eq!(line["actor"], "admin");
    assert_eq!(line["actor_kind"], "user");
    assert_eq!(line["target"], "password");
    assert_eq!(line["outcome"], "success");

    let all = h.everything_logged();
    assert!(!all.contains(wrong), "{all}");
    assert!(!all.contains(ADMIN_PASSWORD), "{all}");
}

#[tokio::test]
async fn a_sign_in_for_an_unknown_user_is_audited_under_the_attempted_name() {
    let h = harness(8).await;
    assert_eq!(h.sign_in("nobody \"x\"\n", "pw").await.status(), 401);
    let records = h.records("sign_in");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].actor, "nobody \"x\"\n");
    // a newline in a name cannot forge a second line
    assert_eq!(records[0].to_json_line().lines().count(), 1);
}

#[tokio::test]
async fn attempts_blocked_by_the_rate_limit_are_audited_once_not_per_request() {
    let h = harness(8).await;
    for _ in 0..5 {
        assert_eq!(h.sign_in("admin", "bad").await.status(), 401);
    }
    for _ in 0..6 {
        assert_eq!(h.sign_in("admin", "bad").await.status(), 429);
    }
    let records = h.records("sign_in");
    let failures = records
        .iter()
        .filter(|r| r.outcome == Outcome::Failure)
        .count();
    let limited: Vec<_> = records
        .iter()
        .filter(|r| r.outcome == Outcome::RateLimited)
        .collect();
    assert_eq!(failures, 5);
    assert_eq!(limited.len(), 1, "{records:?}");
    assert_eq!(limited[0].client_ip.as_deref(), Some("127.0.0.1"));

    // once the failures have aged out, a new lock-out is reported again
    h.clock.advance(Duration::from_secs(61 * 60));
    for _ in 0..5 {
        assert_eq!(h.sign_in("admin", "bad").await.status(), 401);
    }
    assert_eq!(h.sign_in("admin", "bad").await.status(), 429);
    assert_eq!(
        h.records("sign_in")
            .iter()
            .filter(|r| r.outcome == Outcome::RateLimited)
            .count(),
        2
    );
}

#[tokio::test]
async fn token_creation_and_revocation_are_audited_without_the_token_value() {
    let h = harness(8).await;
    let r = h.sign_in("admin", ADMIN_PASSWORD).await;
    let cookie = support::cookie_pair(&r);
    let created: Value = h
        .http
        .post(format!("{}/api/v1/tokens", h.base))
        .header("cookie", &cookie)
        .header(support::CSRF, "1")
        .json(&json!({"name": "laptop"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let value = created["token"].as_str().unwrap().to_string();
    let id = created["id"].as_i64().unwrap();
    let (s, _) = h
        .send(
            Method::DELETE,
            &format!("/api/v1/tokens/{id}"),
            Some(&value),
            None,
        )
        .await;
    assert_eq!(s, 204);

    let made = h.records("token.create");
    assert_eq!(
        (made.len(), made[0].actor.as_str(), made[0].target.as_str()),
        (1, "admin", "laptop")
    );
    let revoked = h.records("token.revoke");
    assert_eq!(revoked.len(), 1);
    assert_eq!(revoked[0].actor, "admin");
    assert_eq!(revoked[0].target, id.to_string());
    assert_eq!(revoked[0].outcome, Outcome::Success);

    let all = h.everything_logged();
    assert!(!all.contains(&value), "{all}");
    let session = cookie.split_once('=').unwrap().1;
    assert!(!all.contains(session), "the session cookie is not logged");
}

#[tokio::test]
async fn user_and_access_rule_changes_are_audited_without_passwords() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    let secret = "kid-s3cret-pw-frobnicate";
    let new_secret = "n3w-s3cret-pw-wibble";
    let call = |m: Method, p: String, b: Option<Value>| {
        let (h, admin) = (&h, admin.clone());
        async move { h.send(m, &p, Some(&admin), b).await }
    };
    let (s, _) = call(
        Method::POST,
        "/api/v1/users".into(),
        Some(json!({"name": "kid", "password": secret})),
    )
    .await;
    assert_eq!(s, 201);
    let (s, _) = call(
        Method::PATCH,
        "/api/v1/users/kid".into(),
        Some(json!({"password": new_secret, "disabled": true})),
    )
    .await;
    assert_eq!(s, 200);
    let (s, rule) = call(
        Method::POST,
        "/api/v1/users/kid/rules".into(),
        Some(json!({"database": "main", "path": "/r/a", "effect": "allow"})),
    )
    .await;
    assert_eq!(s, 201);
    let id = rule["id"].as_i64().unwrap();
    let (s, _) = call(
        Method::PUT,
        format!("/api/v1/users/kid/rules/{id}"),
        Some(json!({"database": "main", "path": "/r/b", "effect": "deny"})),
    )
    .await;
    assert_eq!(s, 200);
    let (s, _) = call(
        Method::DELETE,
        format!("/api/v1/users/kid/rules/{id}"),
        None,
    )
    .await;
    assert_eq!(s, 204);
    let (s, _) = call(Method::DELETE, "/api/v1/users/kid".into(), None).await;
    assert_eq!(s, 204);

    let one = |action: &str| {
        let r = h.records(action);
        assert_eq!(r.len(), 1, "{action}: {r:?}");
        assert_eq!(r[0].actor, "admin", "{action}");
        assert_eq!(r[0].client_ip.as_deref(), Some("127.0.0.1"), "{action}");
        assert_eq!(r[0].outcome, Outcome::Success, "{action}");
        r[0].clone()
    };
    assert_eq!(one("user.create").target, "kid");
    let updated = one("user.change");
    assert_eq!(updated.target, "kid");
    let detail = updated.detail.unwrap();
    assert!(
        detail.contains("password") && detail.contains("disabled"),
        "{detail}"
    );
    let added = one("rule.add");
    assert_eq!(added.target, "kid");
    let detail = added.detail.unwrap();
    assert!(
        detail.contains("main") && detail.contains("/r/a") && detail.contains("allow"),
        "{detail}"
    );
    let replaced = one("rule.replace");
    assert!(replaced.detail.unwrap().contains("deny"));
    let deleted = one("rule.delete");
    assert_eq!(deleted.target, "kid");
    let detail = deleted.detail.unwrap();
    assert!(
        detail.contains("/r/b") && detail.contains("deny"),
        "the deleted rule: {detail}"
    );
    assert_eq!(one("user.delete").target, "kid");

    let all = h.everything_logged();
    assert!(!all.contains(secret), "{all}");
    assert!(!all.contains(new_secret), "{all}");
    assert!(!all.contains(&admin), "the bearer token is not logged");
}

#[tokio::test]
async fn updates_are_audited_from_start_to_finish_and_failure() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    let (s, _) = h
        .send(
            Method::POST,
            "/api/v1/admin/databases/main/update",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, 202);
    support::until("!h.records(\"update.finish\").is_empty()", || async {
        !h.records("update.finish").is_empty()
    })
    .await;
    let start = h.records("update.start");
    assert_eq!(start.len(), 1);
    assert_eq!(
        (start[0].actor.as_str(), start[0].target.as_str()),
        ("admin", "main")
    );
    assert!(start[0].detail.as_deref().unwrap().contains("manual"));
    assert_eq!(h.records("update.finish")[0].outcome, Outcome::Success);

    std::fs::remove_dir_all(&h.scan).unwrap();
    // `update.finish` is written before the Database's reservation is let
    // go, so the next Update may still be refused for a moment
    support::until("the second Update was accepted", || async {
        let (s, body) = h
            .send(
                Method::POST,
                "/api/v1/admin/databases/main/update",
                Some(&admin),
                None,
            )
            .await;
        match s {
            202 => true,
            409 => {
                assert_eq!(body["code"], "update_already_running", "{body}");
                false
            }
            _ => panic!("unexpected status {s}: {body}"),
        }
    })
    .await;
    support::until("!h.records(\"update.fail\").is_empty()", || async {
        !h.records("update.fail").is_empty()
    })
    .await;
    let failed = h.records("update.fail");
    assert_eq!(failed[0].target, "main");
    assert_eq!(failed[0].outcome, Outcome::Failure);
    assert!(!failed[0].detail.as_deref().unwrap().is_empty());
}

#[tokio::test]
async fn wrong_setup_tokens_are_audited_once_per_minute_and_never_logged() {
    let h = harness(8).await;
    for token in ["guess-token-zzz", "guess-token-yyy"] {
        let (s, _) = h
            .send(
                Method::POST,
                "/api/v1/setup/admin-password",
                None,
                Some(json!({"token": token, "password": "pw-guess-zzz"})),
            )
            .await;
        assert_eq!(s, 403);
    }
    let records = h.records("admin_password.set");
    assert_eq!(records.len(), 1, "the second guess is in the same minute");
    assert_eq!(records[0].outcome, Outcome::Failure);
    assert_eq!(records[0].actor_kind, ActorKind::Anonymous);
    assert_eq!(records[0].client_ip.as_deref(), Some("127.0.0.1"));
    h.clock.advance(Duration::from_secs(61));
    h.send(
        Method::POST,
        "/api/v1/setup/admin-password",
        None,
        Some(json!({"token": "guess-token-xxx", "password": "pw-guess-zzz"})),
    )
    .await;
    assert_eq!(h.records("admin_password.set").len(), 2);
    let all = h.everything_logged();
    for secret in [
        "guess-token-zzz",
        "guess-token-yyy",
        "guess-token-xxx",
        "pw-guess-zzz",
    ] {
        assert!(!all.contains(secret), "{all}");
    }
}

#[tokio::test]
async fn a_user_probing_admin_routes_is_audited_once_a_minute() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    h.send(
        Method::POST,
        "/api/v1/users",
        Some(&admin),
        Some(json!({"name": "kid", "password": "kidpw"})),
    )
    .await;
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kidpw", "t").await;
    for _ in 0..3 {
        let (s, _) = h
            .send(Method::GET, "/api/v1/admin/metrics?x=1", Some(&kid), None)
            .await;
        assert_eq!(s, 403);
    }
    let records = h.records("forbidden");
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].actor, "kid");
    assert_eq!(records[0].actor_kind, ActorKind::User);
    assert_eq!(
        records[0].target, "/api/v1/admin/metrics",
        "the path, not the query"
    );
    assert_eq!(records[0].outcome, Outcome::Failure);
    assert_eq!(records[0].client_ip.as_deref(), Some("127.0.0.1"));
}

#[tokio::test]
async fn an_empty_user_patch_leaves_no_record() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    h.send(
        Method::POST,
        "/api/v1/users",
        Some(&admin),
        Some(json!({"name": "kid", "password": "kidpw"})),
    )
    .await;
    let (s, _) = h
        .send(
            Method::PATCH,
            "/api/v1/users/kid",
            Some(&admin),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, 200);
    assert!(h.records("user.change").is_empty());
}

#[tokio::test]
async fn database_and_root_changes_are_audited() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    let call = |m: Method, p: &'static str, b: Option<Value>| {
        let (h, admin) = (&h, admin.clone());
        async move { h.send(m, p, Some(&admin), b).await }
    };
    let root = json!({"scan_path": common::root("/data/x"), "published_path": "/x"});
    let (s, v) = call(
        Method::POST,
        "/api/v1/admin/databases",
        Some(json!({"name": "extra", "roots": [root.clone()]})),
    )
    .await;
    assert_eq!(s, 201, "{v}");
    let second = json!({"scan_path": common::root("/data/y"), "published_path": "/y"});
    let (s, _) = call(
        Method::POST,
        "/api/v1/admin/databases/extra/roots",
        Some(second),
    )
    .await;
    assert_eq!(s, 201);
    let third = json!({"scan_path": common::root("/data/z"), "published_path": "/z"});
    let (s, _) = call(
        Method::PUT,
        "/api/v1/admin/databases/extra/roots/1",
        Some(third),
    )
    .await;
    assert_eq!(s, 200);
    let (s, _) = call(
        Method::DELETE,
        "/api/v1/admin/databases/extra/roots/1",
        None,
    )
    .await;
    assert_eq!(s, 200);
    let (s, _) = call(
        Method::PUT,
        "/api/v1/admin/databases/extra",
        Some(json!({"roots": [root]})),
    )
    .await;
    assert_eq!(s, 200);
    let (s, _) = call(Method::DELETE, "/api/v1/admin/databases/extra", None).await;
    assert_eq!(s, 204);
    for action in [
        "database.create",
        "root.add",
        "root.replace",
        "root.delete",
        "database.change",
        "database.delete",
    ] {
        let r = h.records(action);
        assert_eq!(r.len(), 1, "{action}: {r:?}");
        assert_eq!(
            (r[0].actor.as_str(), r[0].target.as_str()),
            ("admin", "extra"),
            "{action}"
        );
        assert_eq!(r[0].client_ip.as_deref(), Some("127.0.0.1"), "{action}");
    }
    assert_eq!(
        h.records("root.replace")[0].detail.as_deref(),
        Some("root 1")
    );
}

#[tokio::test]
async fn global_exclusion_changes_are_audited() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    let (s, _) = h
        .send(
            Method::PUT,
            "/api/v1/admin/exclude",
            Some(&admin),
            Some(json!({"patterns": ["node_modules/"]})),
        )
        .await;
    assert_eq!(s, 200);
    // a refused change leaves no record
    let (s, _) = h
        .send(
            Method::PUT,
            "/api/v1/admin/exclude",
            Some(&admin),
            Some(json!({"patterns": ["["]})),
        )
        .await;
    assert_eq!(s, 400);
    let r = h.records("exclude.change");
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].actor, "admin");
    assert_eq!(r[0].client_ip.as_deref(), Some("127.0.0.1"));
}

#[tokio::test]
async fn a_scheduled_update_is_audited_under_the_scheduler_not_a_user() {
    let h = harness_with(Opts {
        schedule: Some("every 1m"),
        ..Opts::default()
    })
    .await;
    h.clock.advance(Duration::from_secs(61));
    support::until("an Update finished or failed", || async {
        !h.records("update.finish").is_empty() || !h.records("update.fail").is_empty()
    })
    .await;
    let start = h.records("update.start");
    assert_eq!(start.len(), 1, "{start:?}");
    assert_eq!(start[0].actor_kind, ActorKind::System);
    assert_eq!(start[0].actor, "scheduler");
    assert!(start[0].client_ip.is_none());
    assert!(start[0].detail.as_deref().unwrap().contains("schedule"));
}

#[tokio::test]
async fn a_user_named_scheduler_cannot_pass_for_the_scheduler() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    h.send(
        Method::POST,
        "/api/v1/users",
        Some(&admin),
        Some(json!({"name": "scheduler", "password": "pw"})),
    )
    .await;
    assert_eq!(h.sign_in("scheduler", "pw").await.status(), 200);
    let r = &h.records("sign_in")[1];
    assert_eq!(
        (r.actor.as_str(), r.actor_kind),
        ("scheduler", ActorKind::User)
    );
}

#[tokio::test]
async fn the_client_address_follows_a_trusted_proxy_and_ignores_an_untrusted_peer() {
    let h = harness_with(Opts {
        trusted_proxies: "127.0.0.0/8",
        ..Opts::default()
    })
    .await;
    h.sign_in_via("admin", "bad", Some("198.51.100.7, 127.0.0.1"))
        .await;
    h.sign_in_via("admin", "bad", Some("2001:db8::5")).await;
    let ips: Vec<_> = h
        .records("sign_in")
        .iter()
        .map(|r| r.client_ip.clone().unwrap())
        .collect();
    assert_eq!(ips, ["198.51.100.7", "2001:db8::5"]);

    // the peer is not a trusted proxy here: the header is a claim, not a fact
    let h = harness(8).await;
    h.sign_in_via("admin", "bad", Some("198.51.100.7")).await;
    assert_eq!(
        h.records("sign_in")[0].client_ip.as_deref(),
        Some("127.0.0.1")
    );
}

#[tokio::test]
async fn one_address_blocked_by_many_names_is_audited_once() {
    let h = harness(8).await;
    for i in 0..10 {
        assert_eq!(h.sign_in(&format!("guess{i}"), "bad").await.status(), 401);
    }
    for i in 10..40 {
        assert_eq!(h.sign_in(&format!("guess{i}"), "bad").await.status(), 429);
    }
    assert_eq!(h.rate_limited().len(), 1);
}

#[tokio::test]
async fn addresses_rotating_inside_one_ipv6_64_are_audited_once() {
    let h = harness_with(Opts {
        trusted_proxies: "127.0.0.0/8",
        ..Opts::default()
    })
    .await;
    for i in 0..10 {
        let ip = format!("2001:db8:0:1::{i:x}");
        let r = h.sign_in_via(&format!("guess{i}"), "bad", Some(&ip)).await;
        assert_eq!(r.status(), 401);
    }
    for i in 10..40 {
        let ip = format!("2001:db8:0:1::{i:x}");
        let r = h.sign_in_via(&format!("guess{i}"), "bad", Some(&ip)).await;
        assert_eq!(r.status(), 429);
    }
    assert_eq!(h.rate_limited().len(), 1);
}

#[tokio::test]
async fn one_name_blocked_across_many_addresses_is_audited_once() {
    let h = harness_with(Opts {
        trusted_proxies: "127.0.0.0/8",
        ..Opts::default()
    })
    .await;
    for i in 1..=5 {
        let r = h
            .sign_in_via("admin", "bad", Some(&format!("203.0.113.{i}")))
            .await;
        assert_eq!(r.status(), 401);
    }
    for i in 50..70 {
        let r = h
            .sign_in_via("admin", "bad", Some(&format!("203.0.113.{i}")))
            .await;
        assert_eq!(r.status(), 429);
    }
    assert_eq!(h.rate_limited().len(), 1);
}

#[tokio::test]
async fn a_user_created_by_the_trusted_header_is_audited_once() {
    let h = harness_with(Opts {
        trusted_proxies: "127.0.0.0/8",
        header: Some("x-remote-user"),
        ..Opts::default()
    })
    .await;
    for _ in 0..2 {
        let r = h
            .http
            .get(format!("{}/api/v1/user", h.base))
            .header("x-remote-user", "newbie")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
    }
    let created = h.records("user.create");
    assert_eq!(created.len(), 1, "{created:?}");
    assert_eq!(created[0].actor_kind, ActorKind::TrustedHeader);
    assert_eq!(created[0].target, "newbie");
    assert_eq!(created[0].client_ip.as_deref(), Some("127.0.0.1"));
    // an action of that User says how they were signed in
    let r = h
        .http
        .post(format!("{}/api/v1/tokens", h.base))
        .header("x-remote-user", "newbie")
        .header("x-locate64-csrf", "1")
        .json(&json!({"name": "mine"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let made = h.records("token.create");
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(
        made[0]
            .to_json_line()
            .contains("\"via\":\"trusted_header\"")
    );
}

#[tokio::test]
async fn metrics_are_admin_only() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    let (s, body) = h
        .send(Method::GET, "/api/v1/admin/metrics", None, None)
        .await;
    assert_eq!((s, &body["code"]), (401, &json!("unauthenticated")));
    let (s, _) = h
        .send(
            Method::POST,
            "/api/v1/users",
            Some(&admin),
            Some(json!({"name": "kid", "password": "kidpw"})),
        )
        .await;
    assert_eq!(s, 201);
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kidpw", "t").await;
    let (s, body) = h
        .send(Method::GET, "/api/v1/admin/metrics", Some(&kid), None)
        .await;
    assert_eq!((s, &body["code"]), (403, &json!("forbidden")));
}

#[tokio::test]
async fn view_cache_metrics_follow_searches_and_evictions() {
    let h = harness(2).await;
    let admin = h.admin_token().await;
    let m = h.metrics(&admin).await;
    let cache = &m["view_cache"];
    assert_eq!(
        (
            cache["capacity"].as_u64(),
            cache["entries"].as_u64(),
            cache["bytes"].as_u64()
        ),
        (Some(2), Some(0), Some(0))
    );
    assert_eq!(cache["evictions"], 0);

    // three Users with three different Rule sets
    let mut tokens = Vec::new();
    for (name, dir) in [("u1", "a"), ("u2", "b"), ("u3", "c")] {
        let (s, _) = h
            .send(
                Method::POST,
                "/api/v1/users",
                Some(&admin),
                Some(json!({"name": name, "password": "pw"})),
            )
            .await;
        assert_eq!(s, 201);
        let (s, _) = h
            .send(
                Method::POST,
                &format!("/api/v1/users/{name}/rules"),
                Some(&admin),
                Some(json!({"database": "main", "path": format!("/r/{dir}"), "effect": "allow"})),
            )
            .await;
        assert_eq!(s, 201);
        tokens.push(support::api_token_for(&h.http, &h.base, name, "pw", "t").await);
    }
    let search = |t: &str| {
        let t = t.to_string();
        let h = &h;
        async move {
            let (s, v) = h
                .send(
                    Method::POST,
                    "/api/v1/search",
                    Some(&t),
                    Some(json!({"query": "bin"})),
                )
                .await;
            assert_eq!(s, 200, "{v}");
        }
    };

    search(&tokens[0]).await;
    let one = h.metrics(&admin).await["view_cache"].clone();
    assert_eq!(
        (
            one["entries"].as_u64(),
            one["misses"].as_u64(),
            one["evictions"].as_u64()
        ),
        (Some(1), Some(1), Some(0))
    );
    let bytes_one = one["bytes"].as_u64().unwrap();
    assert!(bytes_one > 0);

    search(&tokens[0]).await;
    let again = h.metrics(&admin).await["view_cache"].clone();
    assert_eq!(
        (again["hits"].as_u64(), again["misses"].as_u64()),
        (Some(1), Some(1))
    );

    search(&tokens[1]).await;
    let two = h.metrics(&admin).await["view_cache"].clone();
    assert_eq!(two["entries"], 2);
    assert!(two["bytes"].as_u64().unwrap() > bytes_one);

    search(&tokens[2]).await; // over capacity: one eviction
    let three = h.metrics(&admin).await["view_cache"].clone();
    assert_eq!(
        (three["entries"].as_u64(), three["evictions"].as_u64()),
        (Some(2), Some(1))
    );
    assert!(three["bytes"].as_u64().unwrap() > 0);
}

#[test]
fn the_view_cache_size_comes_from_the_variables_and_the_seed_file() {
    fn resolve(file: Option<&str>, vars: &'static [(&'static str, &'static str)]) -> usize {
        let env = move |k: &str| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        };
        ServerOptions::resolve(file, &env)
            .unwrap()
            .search
            .view_cache_views
    }
    static BASE: [(&str, &str); 1] = [("LOCATE64_DATA_DIR", "/tmp/l64-x")];
    assert_eq!(resolve(None, &BASE), 64);
    assert_eq!(resolve(Some("view_cache_views = 5\n"), &BASE), 5);
    static VARS: [(&str, &str); 2] = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_VIEW_CACHE_VIEWS", "9"),
    ];
    assert_eq!(resolve(Some("view_cache_views = 5\n"), &VARS), 9);
}

#[test]
fn the_export_cache_cap_retention_and_grace_come_from_the_variables_and_the_seed_file() {
    fn resolve(
        file: Option<&str>,
        vars: &'static [(&'static str, &'static str)],
    ) -> (u64, usize, u64) {
        let env = move |k: &str| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        };
        let s = ServerOptions::resolve(file, &env).unwrap().search;
        (
            s.export_cache_bytes,
            s.export_retained_versions,
            s.export_gc_grace.as_secs(),
        )
    }
    static BASE: [(&str, &str); 1] = [("LOCATE64_DATA_DIR", "/tmp/l64-x")];
    assert_eq!(resolve(None, &BASE), (2 << 30, 3, 3600));
    assert_eq!(
        resolve(
            Some(
                "export_cache_bytes = 1000\nexport_retained_versions = 5\nexport_gc_grace_seconds = 0\n"
            ),
            &BASE
        ),
        (1000, 5, 0)
    );
    static VARS: [(&str, &str); 4] = [
        ("LOCATE64_DATA_DIR", "/tmp/l64-x"),
        ("LOCATE64_EXPORT_CACHE_BYTES", "2000"),
        ("LOCATE64_EXPORT_RETAINED_VERSIONS", "2"),
        ("LOCATE64_EXPORT_GC_GRACE_SECONDS", "60"),
    ];
    assert_eq!(
        resolve(Some("export_cache_bytes = 1000\n"), &VARS),
        (2000, 2, 60)
    );
}

#[tokio::test]
async fn a_header_naming_nobody_who_may_sign_in_is_audited_once_per_name() {
    let h = harness_with(Opts {
        trusted_proxies: "127.0.0.0/8",
        header: Some("x-remote-user"),
        auto_create: false,
        ..Opts::default()
    })
    .await;
    for _ in 0..3 {
        let r = h
            .http
            .get(format!("{}/api/v1/user", h.base))
            .header("x-remote-user", "ghost")
            .header("x-forwarded-for", "198.51.100.4")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
    }
    h.http
        .get(format!("{}/api/v1/user", h.base))
        .header("x-remote-user", "phantom")
        .send()
        .await
        .unwrap();
    let records = h.records("sign_in");
    assert_eq!(records.len(), 2, "{records:?}");
    assert_eq!(records[0].actor_kind, ActorKind::TrustedHeader);
    assert_eq!(records[0].actor, "ghost");
    assert_eq!(records[0].target, "trusted_header");
    assert_eq!(records[0].outcome, Outcome::Failure);
    assert_eq!(records[0].client_ip.as_deref(), Some("198.51.100.4"));
    assert_eq!(records[1].actor, "phantom");
    assert!(h.records("user.create").is_empty());
}

#[tokio::test]
async fn browsing_a_server_folder_is_audited_with_its_path_and_failures_too() {
    let h = harness(8).await;
    let admin = h.admin_token().await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_string();
    let (s, v) = h
        .send(
            Method::GET,
            &support::browse_url(dir.path()),
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, 200, "{v}");
    let records = h.records("folder.browse");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].target, path);
    assert_eq!(records[0].outcome, Outcome::Success);
    // a missing or relative path is a refused call, recorded as a failure
    let (s, _) = h
        .send(
            Method::GET,
            "/api/v1/admin/browse?path=rel/dir",
            Some(&admin),
            None,
        )
        .await;
    assert_eq!(s, 400);
    let (s, _) = h
        .send(Method::GET, "/api/v1/admin/browse", Some(&admin), None)
        .await;
    assert_eq!(s, 400);
    let records = h.records("folder.browse");
    assert_eq!(records.len(), 3);
    assert_eq!(records[1].target, "rel/dir");
    assert_eq!(records[1].outcome, Outcome::Failure);
    assert_eq!(records[2].outcome, Outcome::Failure);
}
