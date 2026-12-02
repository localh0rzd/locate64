#![cfg(unix)]
//! Guest access over real HTTP: a request without credentials is served as
//! the Guest when `Seed::guest_access` is on, and sees only what the Guest's
//! Access rules grant. The test client connects from 127.0.0.1, which a proxy
//! list holding `127.0.0.0/8` makes a trusted proxy.
use crate::common;

use crate::support;

use locate64_server::{
    AuditRecord, Effect, EventSettings, HeaderAuth, ManualClock, Permission, Seed, SeedDatabase,
    SeedRoot, SeedRule, SeedUser, Server, ServerOptions, TrustedProxies, TrustedProxy,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use support::CSRF;

const HEADER: &str = "Remote-User";

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    http: reqwest::Client,
    base: String,
    admin: String,
    alice: String,
    /// The token of a User who happens to be called `guest`.
    guest_user: String,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
    clock: Arc<ManualClock>,
}

struct Opts {
    guest_access: Option<bool>,
    header: bool,
    /// Gives `alice` and `guest` the password `<name>-pw` (hashing is slow).
    passwords: bool,
    max_streams: usize,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            guest_access: None,
            header: false,
            passwords: false,
            max_streams: 8,
        }
    }
}

fn rule(path: Option<&str>, effect: Effect, permission: Permission) -> SeedRule {
    SeedRule {
        database: "main".into(),
        path: path.map(str::to_string),
        effect,
        permission,
    }
}

fn user(name: &str, passwords: bool, rules: Vec<SeedRule>) -> SeedUser {
    SeedUser {
        name: name.into(),
        password: passwords.then(|| format!("{name}-pw")),
        disabled: None,
        rules: Some(rules),
    }
}

async fn harness(opts: Opts) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(scan.join("pub")).unwrap();
    std::fs::write(scan.join("pub/a.bin"), b"hello").unwrap();
    std::fs::write(scan.join("top.bin"), b"top").unwrap();
    let index = fixtures.path().join("main.l64");
    std::fs::write(
        &index,
        common::bytes_of(
            vec![
                common::dir("/r", 1),
                common::file("/r/top.bin", 3, 2),
                common::dir("/r/pub", 1),
                common::file("/r/pub/a.bin", 5, 2),
            ],
            None,
        ),
    )
    .unwrap();
    let users = [
        user(
            "alice",
            opts.passwords,
            vec![rule(None, Effect::Allow, Permission::Content)],
        ),
        user(
            "guest",
            opts.passwords,
            vec![rule(
                Some("/r/top.bin"),
                Effect::Allow,
                Permission::Metadata,
            )],
        ),
    ];
    let (audit, sink) = support::audit_capture();
    let mut options = ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            databases: vec![SeedDatabase {
                name: "main".into(),
                index_source: Some(index),
                roots: vec![SeedRoot {
                    scan_path: scan,
                    published_path: "/r".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
                ..SeedDatabase::default()
            }],
            users: users.to_vec(),
            guest_access: opts.guest_access,
            ..Seed::default()
        },
    );
    options.audit = Some(sink);
    options.events = EventSettings {
        max_streams_per_user: opts.max_streams,
        ..EventSettings::default()
    };
    // the test client is a trusted proxy, so `X-Forwarded-For` sets the
    // client address
    options.trusted_proxies =
        TrustedProxies::new(vec![TrustedProxy::parse("127.0.0.0/8").unwrap()]);
    if opts.header {
        options.header_auth = HeaderAuth::new(Some(HEADER), false).unwrap();
    }
    let clock = Arc::new(ManualClock::new(1_800_000_000));
    let server = Server::start_with_clock(options, clock.clone())
        .await
        .unwrap();
    let support::ApiTokens {
        admin,
        users: [alice, guest_user],
    } = support::api_tokens_without_sign_in(state.path(), &users);
    Harness {
        base: format!("http://{}", server.addr()),
        _server: server,
        _dirs: (fixtures, state),
        http: reqwest::Client::new(),
        admin,
        alice,
        guest_user,
        audit,
        clock,
    }
}

fn on() -> Opts {
    Opts {
        guest_access: Some(true),
        ..Opts::default()
    }
}

impl Harness {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn search(&self, token: Option<&str>) -> reqwest::Response {
        let mut r = self
            .http
            .post(self.url("/api/v1/search"))
            .json(&json!({"query": "*"}));
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        r.send().await.unwrap()
    }

    /// The paths of the Hits of an anonymous search, sorted.
    async fn guest_paths(&self) -> Vec<String> {
        let r = self.search(None).await;
        assert_eq!(r.status(), 200);
        let body: Value = r.json().await.unwrap();
        let mut paths: Vec<String> = body["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["path"].as_str().unwrap().to_string())
            .collect();
        paths.sort();
        paths
    }

    async fn admin_post(&self, path: &str, body: Value) -> reqwest::Response {
        self.http
            .post(self.url(path))
            .bearer_auth(&self.admin)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn allow_guest(&self, path: Option<&str>, permission: &str) {
        let r = self
            .admin_post(
                "/api/v1/guest/rules",
                json!({"database": "main", "path": path, "effect": "allow", "permission": permission}),
            )
            .await;
        assert_eq!(r.status(), 201);
    }

    async fn status(&self, method: reqwest::Method, path: &str) -> u16 {
        self.http
            .request(method, self.url(path))
            .header(CSRF, "1")
            .json(&json!({"name": "x"}))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }
}

#[tokio::test]
async fn with_guest_access_off_an_anonymous_search_is_401() {
    for guest_access in [None, Some(false)] {
        let h = harness(Opts {
            guest_access,
            ..Opts::default()
        })
        .await;
        assert_eq!(h.search(None).await.status(), 401);
        assert_eq!(
            h.status(reqwest::Method::GET, "/api/v1/databases").await,
            401
        );
    }
}

#[tokio::test]
async fn with_guest_access_on_and_no_guest_rules_the_guest_sees_nothing() {
    let h = harness(on()).await;
    assert!(h.guest_paths().await.is_empty());
    let r = h.http.get(h.url("/api/v1/databases")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!([]));
}

#[tokio::test]
async fn a_guest_subtree_rule_shows_exactly_that_subtree_and_no_ancestors() {
    let h = harness(on()).await;
    h.allow_guest(Some("/r/pub"), "metadata").await;
    assert_eq!(h.guest_paths().await, ["/r/pub", "/r/pub/a.bin"]);
    let r = h.http.get(h.url("/api/v1/databases")).send().await.unwrap();
    let names: Vec<String> = r
        .json::<Vec<Value>>()
        .await
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["main"]);
    // a rule change applies to the next request
    let r = h
        .http
        .get(h.url("/api/v1/guest/rules"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    let id = r.json::<Vec<Value>>().await.unwrap()[0]["id"]
        .as_i64()
        .unwrap();
    let r = h
        .http
        .delete(h.url(&format!("/api/v1/guest/rules/{id}")))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    assert!(h.guest_paths().await.is_empty());
}

#[tokio::test]
async fn content_endpoints_follow_the_guests_permission() {
    let h = harness(on()).await;
    h.allow_guest(Some("/r/pub"), "metadata").await;
    let get = |p: &'static str| {
        let h = &h;
        async move {
            h.http
                .get(h.url(&format!("/api/v1/databases/main/content?path={p}")))
                .send()
                .await
                .unwrap()
        }
    };
    assert_eq!(get("/r/pub/a.bin").await.status(), 403);
    // widen the same subtree to content
    h.allow_guest(Some("/r/pub"), "content").await;
    let r = get("/r/pub/a.bin").await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "hello");
    // outside the subtree stays hidden
    assert_eq!(get("/r/top.bin").await.status(), 404);
}

#[tokio::test]
async fn bad_credentials_never_fall_back_to_the_guest() {
    let h = harness(on()).await;
    h.allow_guest(None, "metadata").await;
    let r = h.search(Some("not-a-token")).await;
    assert_eq!(r.status(), 401);
    let r = h
        .http
        .post(h.url("/api/v1/search"))
        .header("cookie", "locate64_session=nope")
        .json(&json!({"query": "*"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // an empty bearer token is a failed attempt too
    // and so is any other scheme (no trusted header to take over here)
    for authorization in ["Bearer ", "Basic xyz"] {
        let r = h
            .http
            .post(h.url("/api/v1/search"))
            .header("authorization", authorization)
            .json(&json!({"query": "*"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{authorization}");
    }
}

#[tokio::test]
async fn tokens_saved_searches_and_admin_endpoints_answer_401_to_the_guest() {
    use reqwest::Method;
    let h = harness(on()).await;
    h.allow_guest(None, "content").await;
    for (method, path) in [
        (Method::GET, "/api/v1/tokens"),
        (Method::POST, "/api/v1/tokens"),
        (Method::GET, "/api/v1/saved-searches"),
        (Method::POST, "/api/v1/saved-searches"),
        (Method::GET, "/api/v1/users"),
        (Method::GET, "/api/v1/users/alice/rules"),
        (Method::GET, "/api/v1/guest/rules"),
        (Method::GET, "/api/v1/guest/effective-rules"),
        (Method::POST, "/api/v1/guest/rules"),
        (Method::GET, "/api/v1/admin/metrics"),
        (Method::DELETE, "/api/v1/session"),
    ] {
        assert_eq!(h.status(method.clone(), path).await, 401, "{method} {path}");
    }
}

#[tokio::test]
async fn the_current_user_endpoint_names_the_guest_and_marks_users() {
    let h = harness(on()).await;
    let r = h.http.get(h.url("/api/v1/user")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"guest": true}));
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .bearer_auth(&h.alice)
        .send()
        .await
        .unwrap();
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "alice");
    assert_eq!(body["guest"], false);
}

#[tokio::test]
async fn a_user_named_guest_keeps_their_own_rules_and_sign_in() {
    let h = harness(on()).await;
    h.allow_guest(Some("/r/pub"), "metadata").await;
    // the User's own token sees the User's rule (top.bin only), not the Guest's
    let r = h.search(Some(&h.guest_user)).await;
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    let paths: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["/r/top.bin"]);
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .bearer_auth(&h.guest_user)
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["username"], "guest");
    // and their rules are their own
    let r = h
        .http
        .get(h.url("/api/v1/users/guest/rules"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Vec<Value>>().await.unwrap().len(), 1);
    // the Guest is no User: it is not listed, and no User route reaches it
    let r = h
        .http
        .get(h.url("/api/v1/users"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    let names: Vec<String> = r
        .json::<Vec<Value>>()
        .await
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["admin", "alice", "guest"]);
    for path in [
        "/api/v1/users/%00guest/rules",
        "/api/v1/users/%00guest/effective-rules",
    ] {
        let r = h
            .http
            .get(h.url(path))
            .bearer_auth(&h.admin)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "{path}");
    }
    let r = h
        .http
        .delete(h.url("/api/v1/users/%00guest"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let r = h
        .admin_post(
            "/api/v1/users",
            json!({"name": "a\u{0}b", "password": "pw"}),
        )
        .await;
    assert_eq!(r.status(), 400);
}

#[tokio::test]
async fn the_guest_rules_api_works_for_the_admin_and_answers_403_to_other_users() {
    let h = harness(on()).await;
    h.allow_guest(Some("/r/pub"), "metadata").await;
    let r = h
        .http
        .get(h.url("/api/v1/guest/effective-rules"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body[0]["database"], "main");
    assert_eq!(body[0]["access"], "restricted");
    assert_eq!(body[0]["entries"], 2);
    let r = h
        .http
        .get(h.url("/api/v1/guest/rules"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    let rules: Vec<Value> = r.json().await.unwrap();
    assert_eq!(rules.len(), 1);
    let id = rules[0]["id"].as_i64().unwrap();
    // replace
    let r = h
        .http
        .put(h.url(&format!("/api/v1/guest/rules/{id}")))
        .bearer_auth(&h.admin)
        .json(&json!({"database": "main", "path": "/r/top.bin", "effect": "allow"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.guest_paths().await, ["/r/top.bin"]);
    // an unknown Database is refused
    let r = h
        .admin_post(
            "/api/v1/guest/rules",
            json!({"database": "nope", "effect": "allow"}),
        )
        .await;
    assert_eq!(r.status(), 400);
    for path in ["/api/v1/guest/rules", "/api/v1/guest/effective-rules"] {
        let r = h
            .http
            .get(h.url(path))
            .bearer_auth(&h.alice)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403, "{path}");
    }
}

#[tokio::test]
async fn trusted_header_a_missing_header_is_the_guest_only_when_guest_access_is_on() {
    let on = harness(Opts {
        header: true,
        ..on()
    })
    .await;
    on.allow_guest(None, "metadata").await;
    assert_eq!(on.guest_paths().await.len(), 4);
    // a header naming an unknown User stays 401
    let r = on
        .http
        .get(on.url("/api/v1/user"))
        .header(HEADER, "nobody")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = on
        .http
        .get(on.url("/api/v1/user"))
        .header(HEADER, "alice")
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["username"], "alice");
    let off = harness(Opts {
        header: true,
        ..Opts::default()
    })
    .await;
    assert_eq!(off.search(None).await.status(), 401);
}

#[tokio::test]
async fn audit_lines_of_guest_requests_carry_the_guest_flag_and_the_address() {
    let h = harness(on()).await;
    h.allow_guest(Some("/r/pub"), "content").await;
    h.audit.lock().unwrap().clear();
    // searches are not audited, for the Guest or anybody
    assert_eq!(h.guest_paths().await.len(), 2);
    assert!(h.audit.lock().unwrap().is_empty());
    let r = h
        .http
        .get(h.url("/api/v1/databases/main/content?path=/r/pub/a.bin"))
        .header("x-forwarded-for", "203.0.113.9")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let records = h.audit.lock().unwrap().clone();
    assert_eq!(records.len(), 1);
    let line: Value = serde_json::from_str(&records[0].to_json_line()).unwrap();
    assert_eq!(line["actor_kind"], "guest");
    assert_eq!(line["action"], "content.read");
    assert_eq!(line["user"], Value::Null);
    assert_eq!(line["guest"], true);
    assert_eq!(line["client_ip"], "203.0.113.9");
}

#[tokio::test]
async fn rule_changes_of_the_guest_are_audited_as_guest_targeted_not_as_a_user_name() {
    let h = harness(on()).await;
    h.audit.lock().unwrap().clear();
    h.allow_guest(None, "metadata").await;
    let records = h.audit.lock().unwrap().clone();
    let line: Value = serde_json::from_str(&records[0].to_json_line()).unwrap();
    assert_eq!(line["action"], "rule.add");
    assert_eq!(line["target_guest"], true);
    // a User's rule change has no such mark
    h.audit.lock().unwrap().clear();
    let r = h
        .admin_post(
            "/api/v1/users/alice/rules",
            json!({"database": "main", "effect": "deny"}),
        )
        .await;
    assert_eq!(r.status(), 201);
    let line: Value = serde_json::from_str(&h.audit.lock().unwrap()[0].to_json_line()).unwrap();
    assert_eq!(line["target"], "alice");
    assert!(line.get("target_guest").is_none());
}

#[tokio::test]
async fn guest_event_streams_are_limited_per_address_not_for_all_guests() {
    let h = harness(Opts {
        max_streams: 2,
        ..on()
    })
    .await;
    let open = |from: &'static str| {
        let r = h
            .http
            .get(h.url("/api/v1/events"))
            .header("x-forwarded-for", from)
            .send();
        async move { r.await.unwrap() }
    };
    let mut held = Vec::new();
    for _ in 0..2 {
        let r = open("198.51.100.1").await;
        assert_eq!(r.status(), 200);
        held.push(r);
    }
    assert_eq!(open("198.51.100.1").await.status(), 429);
    // other addresses are not locked out by it
    for from in ["198.51.100.2", "198.51.100.3", "198.51.100.4"] {
        let r = open(from).await;
        assert_eq!(r.status(), 200, "{from}");
        held.push(r);
    }
    // an IPv6 /64 is one address
    let r = open("2001:db8::1").await;
    assert_eq!(r.status(), 200);
    held.push(r);
    let r = open("2001:db8::2").await;
    assert_eq!(r.status(), 200);
    held.push(r);
    assert_eq!(open("2001:db8::3").await.status(), 429);
}

#[tokio::test]
async fn bad_credentials_of_every_kind_are_401_even_with_guest_access_on() {
    let h = harness(Opts {
        passwords: true,
        header: true,
        ..on()
    })
    .await;
    h.allow_guest(None, "metadata").await;
    let sign_in = |name: &'static str| {
        let r = h
            .http
            .post(h.url("/api/v1/session"))
            .json(&json!({"username": name, "password": format!("{name}-pw")}))
            .send();
        async move { r.await.unwrap() }
    };
    // a valid session without the CSRF header on an unsafe request is a 403
    // and never the Guest
    let alice = sign_in("alice").await;
    assert_eq!(alice.status(), 200);
    let cookie = support::cookie_pair(&alice);
    let r = h
        .http
        .post(h.url("/api/v1/search"))
        .header("cookie", &cookie)
        .json(&json!({"query": "*"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    // the same session, once expired, is a 401 and not the Guest
    h.clock.advance(std::time::Duration::from_secs(31 * 86_400));
    let r = h
        .http
        .post(h.url("/api/v1/search"))
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .json(&json!({"query": "*"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // a disabled User's token
    let r = h
        .http
        .patch(h.url("/api/v1/users/alice"))
        .bearer_auth(&h.admin)
        .json(&json!({"disabled": true}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    assert_eq!(h.search(Some(&h.alice)).await.status(), 401);
    // a trusted header with several values is refused, not the Guest
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .header(HEADER, "alice")
        .header(HEADER, "admin")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn setup_and_export_routes_answer_the_guest_without_guest_powers() {
    let h = harness(on()).await;
    h.allow_guest(None, "content").await;
    for (method, path) in [
        (reqwest::Method::GET, "/api/v1/databases/main/export"),
        (reqwest::Method::GET, "/api/v1/chunks/00ff"),
    ] {
        assert_eq!(h.status(method.clone(), path).await, 401, "{method} {path}");
    }
    let r = h
        .http
        .post(h.url("/api/v1/setup/admin-password"))
        .json(&json!({"token": "guess", "password": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
}

#[tokio::test]
async fn the_user_named_guest_signs_in_with_a_password_and_gets_their_own_rules() {
    let h = harness(Opts {
        passwords: true,
        ..on()
    })
    .await;
    h.allow_guest(Some("/r/pub"), "metadata").await;
    let r = h
        .http
        .post(h.url("/api/v1/session"))
        .json(&json!({"username": "guest", "password": "guest-pw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let cookie = support::cookie_pair(&r);
    let r = h
        .http
        .post(h.url("/api/v1/search"))
        .header("cookie", cookie)
        .header(CSRF, "1")
        .json(&json!({"query": "*"}))
        .send()
        .await
        .unwrap();
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["hits"].as_array().unwrap().len(), 1);
    assert_eq!(body["hits"][0]["path"], "/r/top.bin");
    // the reserved row cannot be signed in to, nor changed or linked
    let r = h
        .http
        .post(h.url("/api/v1/session"))
        .json(&json!({"username": "\u{0}guest", "password": ""}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = h
        .http
        .patch(h.url("/api/v1/users/%00guest"))
        .bearer_auth(&h.admin)
        .json(&json!({"disabled": false, "password": "pw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let r = h
        .http
        .post(h.url("/api/v1/users/%00guest/sign-in-link"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(h.guest_paths().await, ["/r/pub", "/r/pub/a.bin"]);
}

#[test]
fn guest_access_comes_from_the_variable_or_the_seed_file() {
    let resolve = |toml: Option<&str>, var: Option<&'static str>| {
        ServerOptions::resolve(toml, &move |k: &str| match k {
            "LOCATE64_GUEST_ACCESS" => var.map(str::to_string),
            "LOCATE64_DATA_DIR" => Some("/tmp/locate64-never-created".into()),
            _ => None,
        })
        .map(|o| o.seed.guest_access)
    };
    assert_eq!(resolve(None, None).unwrap(), None);
    assert_eq!(
        resolve(Some("guest_access = true"), None).unwrap(),
        Some(true)
    );
    assert_eq!(
        resolve(Some("guest_access = false"), None).unwrap(),
        Some(false)
    );
    assert_eq!(resolve(None, Some("on")).unwrap(), Some(true));
    assert_eq!(resolve(None, Some("off")).unwrap(), Some(false));
    // the variable wins over the file
    assert_eq!(
        resolve(Some("guest_access = true"), Some("off")).unwrap(),
        Some(false)
    );
    assert!(resolve(None, Some("maybe")).is_err());
    assert!(resolve(Some("guest_access = \"yes\""), None).is_err());
}

#[tokio::test]
async fn an_open_guest_stream_follows_a_rule_set_change() {
    let h = harness(on()).await;
    let mut stream = h.http.get(h.url("/api/v1/events")).send().await.unwrap();
    assert_eq!(stream.status(), 200);
    // nothing is visible to the Guest yet; the rule then lets the open
    // stream see this Database's events
    h.allow_guest(None, "metadata").await;
    let r = h
        .http
        .post(h.url("/api/v1/admin/databases/main/update"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let mut seen = String::new();
    let found = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !seen.contains("event: index_updated") {
            match stream.chunk().await.unwrap() {
                Some(c) => seen.push_str(&String::from_utf8_lossy(&c)),
                None => return false,
            }
        }
        true
    })
    .await;
    assert_eq!(found, Ok(true), "{seen}");
}
