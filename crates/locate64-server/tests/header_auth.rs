//! Forward-auth: a trusted header from trusted proxies, seen only over HTTP.
//! The test client connects from 127.0.0.1, so a proxy list holding
//! `127.0.0.0/8` makes it a trusted proxy and `10.0.0.0/8` an untrusted peer.
use crate::common;

use crate::support;

use locate64_server::{
    Effect, EventSettings, HeaderAuth, ManualClock, Permission, Seed, SeedDatabase, SeedRule,
    SeedUser, Server, ServerOptions, TrustedProxies, TrustedProxy,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use support::CSRF;

const HEADER: &str = "Remote-User";

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    http: reqwest::Client,
    base: String,
    admin: String,
    clock: Arc<ManualClock>,
}

fn proxies(list: &[&str]) -> TrustedProxies {
    TrustedProxies::new(
        list.iter()
            .map(|p| TrustedProxy::parse(p).unwrap())
            .collect(),
    )
}

fn allow_pub() -> Vec<SeedRule> {
    vec![SeedRule {
        database: "main".into(),
        path: Some("/r/pub".into()),
        effect: Effect::Allow,
        permission: Permission::Metadata,
    }]
}

fn user(name: &str, disabled: bool) -> SeedUser {
    SeedUser {
        name: name.into(),
        password: None,
        disabled: Some(disabled),
        rules: Some(allow_pub()),
    }
}

async fn harness(trusted: &[&str], auto_create: bool) -> Harness {
    harness_with(Some(HEADER), trusted, auto_create).await
}

async fn harness_with(header: Option<&str>, trusted: &[&str], auto_create: bool) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let index = fixtures.path().join("main.l64");
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    std::fs::write(
        &index,
        common::bytes_of(
            vec![
                common::dir("/r", 1),
                common::file("/r/top.bin", 1, 2),
                common::dir("/r/pub", 1),
                common::file("/r/pub/a.bin", 10, 2),
            ],
            None,
        ),
    )
    .unwrap();
    let clock = Arc::new(ManualClock::new(1_800_000_000));
    let server = Server::start_with_clock(
        ServerOptions {
            events: EventSettings::default(),
            header_auth: HeaderAuth::new(header, auto_create).unwrap(),
            trusted_proxies: proxies(trusted),
            ..ServerOptions::new(
                state.path().to_path_buf(),
                Seed {
                    admin_password: Some("pw".into()),
                    databases: vec![SeedDatabase {
                        name: "main".into(),
                        index_source: Some(index),
                        roots: vec![locate64_server::SeedRoot {
                            scan_path: scan,
                            published_path: "/r".into(),
                            exclude: vec![],
                            global_exclude: true,
                        }],
                        ..SeedDatabase::default()
                    }],
                    users: vec![user("alice", false), user("dormant", true)],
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
    Harness {
        _server: server,
        _dirs: (fixtures, state),
        http,
        base,
        admin,
        clock,
    }
}

impl Harness {
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.http.get(format!("{}{path}", self.base))
    }

    async fn whoami(&self, header: Option<&str>) -> reqwest::Response {
        let mut r = self.get("/api/v1/user");
        if let Some(h) = header {
            r = r.header(HEADER, h);
        }
        r.send().await.unwrap()
    }

    async fn search_as(&self, header: &str) -> Value {
        let r = self
            .http
            .post(format!("{}/api/v1/search", self.base))
            .header(HEADER, header)
            .header(CSRF, "1")
            .json(&json!({"query": "bin"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn users(&self) -> Value {
        self.get("/api/v1/users")
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn the_header_from_a_trusted_proxy_authenticates_the_user() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let r = h.whoami(Some("alice")).await;
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "alice");
    assert_eq!(body["is_admin"], false);
}

#[tokio::test]
async fn the_header_from_any_other_address_is_ignored() {
    let h = harness(&["10.0.0.0/8"], true).await;
    assert_eq!(h.whoami(Some("alice")).await.status(), 401);
    // not even auto-creation happens
    assert_eq!(h.whoami(Some("newbie")).await.status(), 401);
    assert!(!h.users().await.to_string().contains("newbie"));
    // and another credential still decides who the request is
    let r = h
        .get("/api/v1/user")
        .header(HEADER, "alice")
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["username"], "admin");
}

#[tokio::test]
async fn without_a_configured_header_name_a_trusted_peers_header_is_not_read() {
    let h = harness_with(None, &["127.0.0.0/8"], true).await;
    assert_eq!(h.whoami(Some("alice")).await.status(), 401);
    assert_eq!(h.whoami(Some("newbie")).await.status(), 401);
    assert!(!h.users().await.to_string().contains("newbie"));
}

#[tokio::test]
async fn only_the_configured_header_name_counts() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let r = h
        .get("/api/v1/user")
        .header("X-Other-User", "alice")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_non_bearer_authorization_does_not_block_the_header_where_it_applies() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let basic = |r: reqwest::RequestBuilder| r.header("authorization", "Basic YTpi");
    let r = basic(h.get("/api/v1/user").header(HEADER, "alice"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    // a bearer token still wins over the header
    let r = h
        .get("/api/v1/user")
        .header(HEADER, "alice")
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["username"], "admin");
    // without the header, or from an untrusted peer, it stays a 401
    assert_eq!(
        basic(h.get("/api/v1/user")).send().await.unwrap().status(),
        401
    );
    let h = harness(&["10.0.0.0/8"], false).await;
    let r = basic(h.get("/api/v1/user").header(HEADER, "alice"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn unicode_user_names_work_including_auto_creation() {
    let h = harness(&["127.0.0.0/8"], true).await;
    let name = "Zoë-山田";
    let value = reqwest::header::HeaderValue::from_bytes(name.as_bytes()).unwrap();
    let r = h
        .get("/api/v1/user")
        .header(HEADER, value.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["username"], name);
    assert!(h.users().await.to_string().contains(name));
}

#[tokio::test]
async fn a_user_created_on_first_sign_in_tells_the_admin_their_users_changed() {
    let h = harness(&["127.0.0.0/8"], true).await;
    let mut stream = h
        .get("/api/v1/events")
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), 200);
    assert_eq!(h.whoami(Some("newbie")).await.status(), 200);
    let mut seen = String::new();
    let found = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(chunk) = stream.chunk().await.unwrap() {
            seen.push_str(&String::from_utf8_lossy(&chunk));
            if seen.contains("event: config_changed") && seen.contains(r#""part":"users""#) {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(found, Ok(true), "{seen}");
}

#[tokio::test]
async fn an_unknown_user_is_created_on_first_sign_in_when_allowed() {
    let h = harness(&["127.0.0.0/8"], true).await;
    assert_eq!(h.whoami(Some("newbie")).await.status(), 200);
    let users = h.users().await;
    let newbie = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == "newbie")
        .expect("created");
    assert_eq!(newbie["is_admin"], false);
    assert_eq!(newbie["disabled"], false);
    // a second request finds the same User
    assert_eq!(h.whoami(Some("newbie")).await.status(), 200);
}

#[tokio::test]
async fn an_unknown_user_is_refused_when_auto_creation_is_off() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let r = h.whoami(Some("newbie")).await;
    assert_eq!(r.status(), 401);
    assert!(!h.users().await.to_string().contains("newbie"));
}

#[tokio::test]
async fn a_disabled_user_is_refused_even_when_auto_creation_is_on() {
    let h = harness(&["127.0.0.0/8"], true).await;
    assert_eq!(h.whoami(Some("dormant")).await.status(), 401);
}

#[tokio::test]
async fn header_values_that_are_not_user_names_are_refused() {
    let h = harness(&["127.0.0.0/8"], true).await;
    let long = "x".repeat(201);
    assert_eq!(h.whoami(Some(&long)).await.status(), 401);
    // not text
    let r = h
        .get("/api/v1/user")
        .header(
            HEADER,
            reqwest::header::HeaderValue::from_bytes(b"al\xffice").unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // an empty value is the same as no header
    assert_eq!(h.whoami(Some("")).await.status(), 401);
    // two values are ambiguous
    let r = h
        .get("/api/v1/user")
        .header(HEADER, "alice")
        .header(HEADER, "admin")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    assert!(!h.users().await.to_string().contains("xxxxx"));
}

#[tokio::test]
async fn header_users_are_subject_to_their_access_rules() {
    let h = harness(&["127.0.0.0/8"], true).await;
    let alice = h.search_as("alice").await;
    let paths: Vec<_> = alice["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["/r/pub/a.bin"]);
    // an auto-created User has no rules, so sees nothing, until given some
    assert_eq!(h.search_as("newbie").await["total"], 0);
    let r = h
        .http
        .post(format!("{}/api/v1/users/newbie/rules", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"database": "main", "path": "/r", "effect": "allow"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    assert_eq!(h.search_as("newbie").await["total"], 2);
}

#[tokio::test]
async fn a_header_authenticated_mutation_needs_the_csrf_header() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let post = || {
        h.http
            .post(format!("{}/api/v1/tokens", h.base))
            .header(HEADER, "alice")
            .json(&json!({"name": "t"}))
    };
    let r = post().send().await.unwrap();
    assert_eq!(r.status(), 403);
    assert_eq!(
        r.json::<Value>().await.unwrap()["code"],
        "csrf_header_required"
    );
    assert_eq!(post().header(CSRF, "1").send().await.unwrap().status(), 201);
}

async fn open_stream(h: &Harness, name: &str) -> reqwest::Response {
    let r = tokio::time::timeout(
        Duration::from_secs(5),
        h.get("/api/v1/events").header(HEADER, name).send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(r.status(), 200);
    r
}

async fn next_chunk(r: &mut reqwest::Response) -> Option<String> {
    let c = tokio::time::timeout(Duration::from_secs(5), r.chunk())
        .await
        .expect("a chunk or the end in time");
    c.ok().flatten().map(|c| String::from_utf8_lossy(&c).into())
}

#[tokio::test]
async fn a_header_users_event_stream_stays_open_and_ends_when_they_are_disabled() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let mut stream = open_stream(&h, "alice").await;
    // open: no keepalive before the interval has passed, so an Update run
    // after 14 s is announced ahead of any comment
    h.clock.advance(Duration::from_secs(14));
    let r = h
        .http
        .post(format!("{}/api/v1/admin/databases/main/update", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let mut seen = String::new();
    while !seen.contains("index_updated") {
        seen += &next_chunk(&mut stream)
            .await
            .expect("the stream stays open");
    }
    assert!(!seen.contains(": keepalive"), "{seen}");
    // and a keepalive arrives once the interval has passed
    h.clock.advance(Duration::from_secs(15));
    assert!(next_chunk(&mut stream).await.unwrap().starts_with(':'));

    let r = h
        .http
        .patch(format!("{}/api/v1/users/alice", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"disabled": true}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    h.clock.advance(Duration::from_secs(15));
    // the next wake-up finds the User disabled and closes the stream
    loop {
        match next_chunk(&mut stream).await {
            None => break,
            Some(c) => assert!(!c.contains("event:"), "{c}"),
        }
    }
}

#[tokio::test]
async fn a_header_users_event_stream_ends_when_they_are_deleted() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let mut stream = open_stream(&h, "alice").await;
    let r = h
        .http
        .delete(format!("{}/api/v1/users/alice", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    h.clock.advance(Duration::from_secs(15));
    while next_chunk(&mut stream).await.is_some() {}
}

/// Failed sign-ins from different clients behind one trusted proxy.
async fn failures(h: &Harness, forwarded: &[&str], names: usize, offset: usize) -> Vec<u16> {
    let mut out = Vec::new();
    for i in 0..names {
        let mut r = h
            .http
            .post(format!("{}/api/v1/session", h.base))
            .json(&json!({"username": format!("ghost{}", i + offset), "password": "x"}));
        for f in forwarded {
            r = r.header("x-forwarded-for", *f);
        }
        out.push(r.send().await.unwrap().status().as_u16());
    }
    out
}

#[tokio::test]
async fn the_rate_limiter_keys_on_the_client_address_behind_a_trusted_proxy() {
    let h = harness(&["127.0.0.0/8"], false).await;
    // 10 failures from client A fill A's budget, not the proxy's
    assert_eq!(failures(&h, &["203.0.113.7"], 10, 0).await, [401; 10]);
    assert_eq!(failures(&h, &["203.0.113.7"], 1, 10).await, [429]);
    assert_eq!(failures(&h, &["203.0.113.8"], 1, 11).await, [401]);
}

#[tokio::test]
async fn the_rate_limiter_walks_forwarded_for_right_to_left_past_trusted_hops() {
    let h = harness(&["127.0.0.0/8", "192.0.2.0/24"], false).await;
    // the left-most entry is client-supplied and may be forged: the client
    // is the first address from the right that is not a trusted proxy
    for i in 0..10 {
        let chain = format!("198.51.100.{i}, 203.0.113.7, 192.0.2.5");
        assert_eq!(failures(&h, &[chain.as_str()], 1, i).await, [401]);
    }
    assert_eq!(
        failures(&h, &["198.51.100.99, 203.0.113.7, 192.0.2.5"], 1, 10).await,
        [429]
    );
}

#[tokio::test]
async fn forwarded_for_is_ignored_from_an_untrusted_peer() {
    let h = harness(&["10.0.0.0/8"], false).await;
    for i in 0..10 {
        let ip = format!("203.0.113.{i}");
        assert_eq!(failures(&h, &[ip.as_str()], 1, i).await, [401]);
    }
    // all ten counted against the peer's own address
    assert_eq!(failures(&h, &["203.0.113.200"], 1, 10).await, [429]);
}

/// The `Set-Cookie` of a password sign-in as the admin with these headers.
async fn sign_in_cookie(h: &Harness, headers: &[(&str, &str)]) -> String {
    let mut r = h
        .http
        .post(format!("{}/api/v1/session", h.base))
        .json(&json!({"username": "admin", "password": "pw"}));
    for (k, v) in headers {
        r = r.header(*k, *v);
    }
    let r = r.send().await.unwrap();
    assert_eq!(r.status(), 200);
    r.headers()["set-cookie"].to_str().unwrap().to_string()
}

#[tokio::test]
async fn cookies_are_secure_when_a_trusted_proxy_says_the_client_used_https() {
    let h = harness(&["127.0.0.0/8"], false).await;
    let https = sign_in_cookie(&h, &[("x-forwarded-proto", "https")]).await;
    assert!(https.ends_with("; Secure"), "{https}");
    assert_eq!(https.matches("Secure").count(), 1, "{https}");
    // the first value is the client's side of the nearest proxy
    let chain = sign_in_cookie(&h, &[("x-forwarded-proto", "HTTPS, http")]).await;
    assert!(chain.contains("; Secure"), "{chain}");
    for plain in [&[][..], &[("x-forwarded-proto", "http")][..]] {
        let cookie = sign_in_cookie(&h, plain).await;
        assert!(!cookie.contains("Secure"), "{cookie}");
    }
    // so is the cookie that ends the session
    let pair = https.split(';').next().unwrap().to_string();
    let r = h
        .http
        .delete(format!("{}/api/v1/session", h.base))
        .header("cookie", pair)
        .header(support::CSRF, "1")
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let cleared = r.headers()["set-cookie"].to_str().unwrap();
    assert!(
        cleared.contains("Max-Age=0") && cleared.contains("; Secure"),
        "{cleared}"
    );
}

#[tokio::test]
async fn an_untrusted_peer_cannot_claim_https() {
    let h = harness(&["10.0.0.0/8"], false).await;
    let cookie = sign_in_cookie(&h, &[("x-forwarded-proto", "https")]).await;
    assert!(!cookie.contains("Secure"), "{cookie}");
}

/// A password sign-in as the admin from a client behind the trusted proxy.
async fn admin_sign_in(h: &Harness, client: &str, password: &str) -> u16 {
    h.http
        .post(format!("{}/api/v1/session", h.base))
        .header("x-forwarded-for", client)
        .json(&json!({"username": "admin", "password": password}))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn failures_from_elsewhere_do_not_lock_a_user_out_of_an_address_they_signed_in_from() {
    let h = harness(&["127.0.0.0/8"], false).await;
    assert_eq!(admin_sign_in(&h, "198.51.100.1", "pw").await, 200);
    // an attacker keeps the admin's name at its per-username limit
    for _ in 0..5 {
        assert_eq!(admin_sign_in(&h, "203.0.113.66", "wrong").await, 401);
    }
    assert_eq!(admin_sign_in(&h, "203.0.113.66", "pw").await, 429);
    assert_eq!(admin_sign_in(&h, "192.0.2.9", "pw").await, 429);
    // the admin's own address still gets in
    assert_eq!(admin_sign_in(&h, "198.51.100.1", "pw").await, 200);
    // and a known address is still held to the per-address limit
    for _ in 0..10 {
        assert_eq!(admin_sign_in(&h, "198.51.100.1", "wrong").await, 401);
    }
    assert_eq!(admin_sign_in(&h, "198.51.100.1", "pw").await, 429);
    // the exemption lapses after 30 days without a sign-in from there
    h.clock.advance(Duration::from_secs(30 * 24 * 60 * 60));
    for _ in 0..5 {
        assert_eq!(admin_sign_in(&h, "203.0.113.66", "wrong").await, 401);
    }
    assert_eq!(admin_sign_in(&h, "198.51.100.1", "pw").await, 429);
}

#[tokio::test]
async fn ipv6_clients_share_one_limit_per_slash_64() {
    let h = harness(&["127.0.0.0/8"], false).await;
    for i in 0..10 {
        let ip = format!("2001:db8:1:2::{:x}", i + 1);
        assert_eq!(failures(&h, &[ip.as_str()], 1, i).await, [401]);
    }
    assert_eq!(failures(&h, &["2001:db8:1:2:ffff::1"], 1, 10).await, [429]);
    // another /64 is another client
    assert_eq!(failures(&h, &["2001:db8:1:3::1"], 1, 11).await, [401]);
}

#[test]
fn trusted_proxies_and_the_header_are_configured_by_seed_and_variables() {
    let none = |_: &str| None;
    let o = ServerOptions::resolve(None, &none).unwrap();
    assert_eq!(o.header_auth.header_name(), None);
    assert!(!o.header_auth.auto_create());

    let file = "trusted_header = \"Remote-User\"\n\
                trusted_proxies = \"10.0.0.0/8, fd00::/8, 192.168.1.1\"\n\
                trusted_header_auto_create = true\n";
    let o = ServerOptions::resolve(Some(file), &none).unwrap();
    assert_eq!(o.header_auth.header_name(), Some("remote-user"));
    assert_eq!(o.trusted_proxies.len(), 3);
    assert!(o.header_auth.auto_create());

    let env = |k: &str| match k {
        "LOCATE64_TRUSTED_HEADER" => Some("X-Auth".to_string()),
        "LOCATE64_TRUSTED_PROXIES" => Some("172.16.0.0/12".to_string()),
        "LOCATE64_TRUSTED_HEADER_AUTO_CREATE" => Some("false".to_string()),
        _ => None,
    };
    let o = ServerOptions::resolve(Some(file), &env).unwrap();
    assert_eq!(o.header_auth.header_name(), Some("x-auth"));
    assert_eq!(o.trusted_proxies.len(), 1);
    assert!(!o.header_auth.auto_create());

    // the Docker default alone does not turn the feature on
    let docker = |k: &str| (k == "LOCATE64_TRUSTED_PROXIES").then(|| "172.16.0.0/12".to_string());
    assert_eq!(
        ServerOptions::resolve(None, &docker)
            .unwrap()
            .header_auth
            .header_name(),
        None
    );
}

#[test]
fn bad_proxy_lists_and_header_names_are_refused_at_start() {
    for bad in [
        "10.0.0.0/33",
        "10.0.0.1/8",
        "fd00::/129",
        "not-an-ip",
        "10.0.0.0/",
        "10.0.0.0/-1",
        "10.0.0.0/8/8",
        "::ffff:10.0.0.0/104",
        "10.0.0.0/8,,",
        "10.0.0.0/8, ",
        ",10.0.0.0/8",
    ] {
        let env = |k: &str| (k == "LOCATE64_TRUSTED_PROXIES").then(|| bad.to_string());
        assert!(ServerOptions::resolve(None, &env).is_err(), "{bad}");
    }
    for bad in [
        "bad name",
        "Authorization",
        "Cookie",
        "X-Forwarded-For",
        "X-Locate64-CSRF",
    ] {
        let env = |k: &str| (k == "LOCATE64_TRUSTED_HEADER").then(|| bad.to_string());
        assert!(ServerOptions::resolve(None, &env).is_err(), "{bad}");
    }
    let env = |k: &str| (k == "LOCATE64_TRUSTED_HEADER_AUTO_CREATE").then(|| "maybe".to_string());
    assert!(ServerOptions::resolve(None, &env).is_err());
}

#[test]
fn an_empty_or_blank_proxy_list_trusts_nobody() {
    let image_default = |k: &str| (k == "LOCATE64_TRUSTED_PROXIES").then(|| "172.16.0.0/12".into());
    assert_eq!(
        ServerOptions::resolve(None, &image_default)
            .unwrap()
            .trusted_proxies
            .len(),
        1
    );
    for blank in ["", "  ", " \t"] {
        let env = |k: &str| (k == "LOCATE64_TRUSTED_PROXIES").then(|| blank.to_string());
        let o = ServerOptions::resolve(Some("trusted_proxies = \"10.0.0.0/8\"\n"), &env);
        // an empty variable counts as unset (so the file's list stays), a blank one empties it
        let expect = if blank.is_empty() { 1 } else { 0 };
        assert_eq!(o.unwrap().trusted_proxies.len(), expect, "{blank:?}");
    }
    let o = ServerOptions::resolve(Some("trusted_proxies = \"\"\n"), &|_: &str| None).unwrap();
    assert!(o.trusted_proxies.is_empty());
}

#[test]
fn a_blank_trusted_header_means_off() {
    let env = |k: &str| (k == "LOCATE64_TRUSTED_HEADER").then(|| "  ".to_string());
    let o = ServerOptions::resolve(Some("trusted_header = \"Remote-User\"\n"), &env).unwrap();
    assert_eq!(o.header_auth.header_name(), None);
    let o = ServerOptions::resolve(Some("trusted_header = \" \"\n"), &|_: &str| None).unwrap();
    assert_eq!(o.header_auth.header_name(), None);
}

#[tokio::test]
async fn a_header_without_trusted_proxies_is_warned_about_at_start() {
    let state = tempfile::tempdir().unwrap();
    let lines = crate::test_log::LogCapture::install();
    let _server = Server::start(ServerOptions {
        header_auth: HeaderAuth::new(Some(HEADER), false).unwrap(),
        ..ServerOptions::new(state.path().to_path_buf(), Seed::default())
    })
    .await
    .unwrap();
    assert!(lines.lines().iter().any(|l| l.contains("inert")));
}

#[tokio::test]
async fn with_debug_the_first_header_sign_in_of_a_user_is_logged_once_with_its_method() {
    let log = crate::test_log::LogCapture::install_debug();
    let h = harness(&["127.0.0.0/8"], false).await;
    assert_eq!(h.whoami(Some("alice")).await.status(), 200);
    assert_eq!(h.whoami(Some("alice")).await.status(), 200);
    let line = log.line_containing("`alice` signed in").await;
    assert!(line.contains("auth header"), "{line}");
    let lines = log.lines();
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.contains("`alice` signed in"))
            .count(),
        1,
        "{lines:#?}"
    );
}

#[tokio::test]
async fn with_debug_a_guests_first_request_is_logged_as_a_guest_sign_in() {
    let log = crate::test_log::LogCapture::install_debug();
    let state = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            guest_access: Some(true),
            ..Seed::default()
        },
    ))
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let search = || {
        http.post(format!("http://{}/api/v1/search", server.addr()))
            .json(&json!({"query": "bin"}))
            .send()
    };
    assert_eq!(search().await.unwrap().status(), 200);
    assert_eq!(search().await.unwrap().status(), 200);
    let line = log.line_containing("Guest request from").await;
    assert!(line.contains("127.0.0.1"), "{line}");
    let lines = log.lines();
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.contains("Guest request from"))
            .count(),
        1,
        "{lines:#?}"
    );
}
