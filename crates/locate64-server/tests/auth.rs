//! Sessions, API tokens, sign-out, rate limiting and CSRF, seen only over
//! HTTP. Time is driven by a manual clock, never by sleeping.
use crate::common;

use crate::support;

use locate64_server::{ManualClock, RunningServer, Seed, SeedDatabase, Server, ServerOptions};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use support::{CSRF, cookie_pair};

const PASSWORD: &str = "correct horse battery staple";

struct Harness {
    server: RunningServer,
    clock: Arc<ManualClock>,
    http: reqwest::Client,
    _dirs: Vec<tempfile::TempDir>,
}

impl Harness {
    /// Starts the Server; a test that reads its log installs a capture first.
    async fn start() -> Harness {
        let fixtures = tempfile::tempdir().unwrap();
        let sample = fixtures.path().join("sample.l64");
        std::fs::write(&sample, common::bytes_of(common::sample_tree(), None)).unwrap();
        let state = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let server = Server::start_with_clock(
            ServerOptions::new(
                state.path().join("server"),
                Seed {
                    admin_password: Some(PASSWORD.into()),
                    databases: vec![SeedDatabase {
                        name: "main".into(),
                        index_source: Some(sample),
                        ..SeedDatabase::default()
                    }],
                    ..Seed::default()
                },
            ),
            clock.clone(),
        )
        .await
        .unwrap();
        Harness {
            server,
            clock,
            http: reqwest::Client::new(),
            _dirs: vec![fixtures, state],
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr())
    }

    async fn sign_in_as(&self, username: &str, password: &str) -> reqwest::Response {
        self.http
            .post(self.url("/api/v1/session"))
            .json(&json!({"username": username, "password": password}))
            .send()
            .await
            .unwrap()
    }

    async fn sign_in(&self, password: &str) -> reqwest::Response {
        self.sign_in_as("admin", password).await
    }

    /// Signs in and returns the `name=value` cookie pair to send back.
    async fn cookie(&self) -> String {
        let r = self.sign_in(PASSWORD).await;
        assert_eq!(r.status(), 200);
        cookie_pair(&r)
    }

    /// Creates an API token for the admin through a cookie session.
    async fn api_token(&self, name: &str) -> String {
        support::api_token_for(&self.http, &self.url(""), "admin", PASSWORD, name).await
    }

    fn search(&self) -> reqwest::RequestBuilder {
        self.http
            .post(self.url("/api/v1/search"))
            .json(&json!({"query": "report"}))
    }
}

fn set_cookie(r: &reqwest::Response) -> String {
    r.headers()["set-cookie"].to_str().unwrap().to_string()
}

#[tokio::test]
async fn sign_in_sets_a_strict_http_only_session_cookie_that_works_for_search() {
    let h = Harness::start().await;
    let r = h.sign_in(PASSWORD).await;
    assert_eq!(r.status(), 200);
    let attrs = set_cookie(&r).to_ascii_lowercase();
    assert!(attrs.contains("httponly"), "{attrs}");
    assert!(attrs.contains("samesite=strict"), "{attrs}");
    assert!(attrs.contains("path=/"), "{attrs}");
    // plain HTTP in this test: not Secure
    assert!(!attrs.contains("secure"), "{attrs}");
    let cookie = cookie_pair(&r);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "admin");
    assert!(body.get("token").is_none(), "{body}");

    let r = h
        .search()
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["total"], 3);
}

#[tokio::test]
async fn after_sign_out_the_cookie_is_rejected() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    let r = h
        .http
        .delete(h.url("/api/v1/session"))
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let cleared = set_cookie(&r).to_ascii_lowercase();
    assert!(cleared.contains("max-age=0"), "{cleared}");
    let r = h
        .search()
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn sign_out_ends_only_its_own_session() {
    let h = Harness::start().await;
    let first = h.cookie().await;
    let second = h.cookie().await;
    assert_ne!(first, second);
    h.http
        .delete(h.url("/api/v1/session"))
        .header("cookie", &first)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    let r = h
        .search()
        .header("cookie", &second)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn sign_out_without_a_session_is_a_401() {
    let h = Harness::start().await;
    let r = h
        .http
        .delete(h.url("/api/v1/session"))
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_session_expires_after_thirty_days() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    h.clock.advance(Duration::from_secs(29 * 86_400));
    let r = h
        .search()
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    h.clock.advance(Duration::from_secs(2 * 86_400));
    let r = h
        .search()
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn the_current_user_endpoint_returns_the_signed_in_user() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"username": "admin", "is_admin": true, "guest": false, "sign_in": "session"})
    );
    let token = h.api_token("cli").await;
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["username"], "admin");
    let r = h.http.get(h.url("/api/v1/user")).send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_created_token_works_as_a_bearer_and_a_revoked_one_gets_401() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    let created: Value = h
        .http
        .post(h.url("/api/v1/tokens"))
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .json(&json!({"name": "laptop"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = created["token"].as_str().unwrap();
    assert_eq!(created["name"], "laptop");
    let id = created["id"].as_u64().unwrap();
    let r = h.search().bearer_auth(token).send().await.unwrap();
    assert_eq!(r.status(), 200);

    let r = h
        .http
        .delete(h.url(&format!("/api/v1/tokens/{id}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let r = h.search().bearer_auth(token).send().await.unwrap();
    assert_eq!(r.status(), 401);
    // revoking it again: gone
    let r = h
        .http
        .delete(h.url(&format!("/api/v1/tokens/{id}")))
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn the_token_list_never_shows_token_values_after_creation() {
    let h = Harness::start().await;
    let first = h.api_token("laptop").await;
    let second = h.api_token("phone").await;
    let r = h
        .http
        .get(h.url("/api/v1/tokens"))
        .bearer_auth(&first)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let text = r.text().await.unwrap();
    assert!(!text.contains(&first) && !text.contains(&second), "{text}");
    let list: Value = serde_json::from_str(&text).unwrap();
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["laptop", "phone"]);
    for t in list.as_array().unwrap() {
        assert!(t["id"].is_u64() && t["created"].is_u64(), "{t}");
        assert!(t.get("token").is_none(), "{t}");
    }
}

#[tokio::test]
async fn a_token_needs_a_name_and_each_token_value_is_distinct() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    for body in [json!({"name": ""}), json!({"name": "   "}), json!({})] {
        let r = h
            .http
            .post(h.url("/api/v1/tokens"))
            .header("cookie", &cookie)
            .header(CSRF, "1")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{body}");
    }
    assert_ne!(h.api_token("a").await, h.api_token("a").await);
}

#[tokio::test]
async fn an_invalid_bearer_is_rejected_even_when_a_valid_cookie_is_sent() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    let r = h
        .search()
        .bearer_auth("not-a-token")
        .header("cookie", cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn repeated_failed_sign_ins_for_a_user_are_rate_limited_and_recover_with_the_clock() {
    let h = Harness::start().await;
    for _ in 0..5 {
        assert_eq!(h.sign_in("wrong").await.status(), 401);
    }
    // locked out, even with the right password
    let r = h.sign_in(PASSWORD).await;
    assert_eq!(r.status(), 429);
    let retry: u64 = r.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    // the first lockout is a minute, not long enough to shut a User out
    assert!(retry > 0 && retry <= 60, "{retry}");
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["code"], "too_many_attempts");
    assert_eq!(body["status"], 429);

    h.clock.advance(Duration::from_secs(59));
    assert_eq!(h.sign_in(PASSWORD).await.status(), 429);
    h.clock.advance(Duration::from_secs(2));
    assert_eq!(h.sign_in(PASSWORD).await.status(), 200);
}

#[tokio::test]
async fn each_further_failed_sign_in_doubles_the_lockout() {
    let h = Harness::start().await;
    for _ in 0..5 {
        assert_eq!(h.sign_in("wrong").await.status(), 401);
    }
    h.clock.advance(Duration::from_secs(61));
    assert_eq!(h.sign_in("wrong").await.status(), 401);
    // the sixth failure costs two minutes
    h.clock.advance(Duration::from_secs(119));
    assert_eq!(h.sign_in(PASSWORD).await.status(), 429);
    h.clock.advance(Duration::from_secs(2));
    assert_eq!(h.sign_in(PASSWORD).await.status(), 200);
}

#[tokio::test]
async fn failures_against_many_usernames_trip_the_per_address_limit() {
    let h = Harness::start().await;
    for i in 0..10 {
        let r = h.sign_in_as(&format!("ghost{i}"), "wrong").await;
        assert_eq!(r.status(), 401);
    }
    assert_eq!(h.sign_in(PASSWORD).await.status(), 429);
    h.clock.advance(Duration::from_secs(61));
    assert_eq!(h.sign_in(PASSWORD).await.status(), 200);
}

#[tokio::test]
async fn a_successful_sign_in_leaves_other_failures_counted_below_the_limit() {
    let h = Harness::start().await;
    for _ in 0..4 {
        h.sign_in("wrong").await;
    }
    assert_eq!(h.sign_in(PASSWORD).await.status(), 200);
    // this address is now exempt from the per-username limit (see
    // header_auth), but six more failures are its tenth within the window
    for _ in 0..6 {
        assert_eq!(h.sign_in("wrong").await.status(), 401);
    }
    assert_eq!(h.sign_in(PASSWORD).await.status(), 429);
}

#[tokio::test]
async fn a_cookie_authenticated_mutation_needs_the_csrf_header() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    let without = h
        .http
        .post(h.url("/api/v1/tokens"))
        .header("cookie", &cookie)
        .json(&json!({"name": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(without.status(), 403);
    assert_eq!(
        without.json::<Value>().await.unwrap(),
        json!({"code": "csrf_header_required", "message_id": "error-csrf-header-required", "args": {}, "status": 403})
    );
    // the rejected request created nothing
    let list: Value = h
        .http
        .get(h.url("/api/v1/tokens"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list, json!([]));
    let with = h
        .http
        .post(h.url("/api/v1/tokens"))
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .json(&json!({"name": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(with.status(), 201);
    // an empty header value does not count
    let empty = h
        .http
        .post(h.url("/api/v1/tokens"))
        .header("cookie", &cookie)
        .header(CSRF, "")
        .json(&json!({"name": "y"}))
        .send()
        .await
        .unwrap();
    assert_eq!(empty.status(), 403);
}

#[tokio::test]
async fn sign_out_and_search_with_a_cookie_also_need_the_csrf_header() {
    let h = Harness::start().await;
    let cookie = h.cookie().await;
    let r = h.search().header("cookie", &cookie).send().await.unwrap();
    assert_eq!(r.status(), 403);
    let r = h
        .http
        .delete(h.url("/api/v1/session"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    // still signed in: reading needs no header
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn bearer_mutations_do_not_need_the_csrf_header() {
    let h = Harness::start().await;
    let token = h.api_token("cli").await;
    let r = h
        .http
        .post(h.url("/api/v1/tokens"))
        .bearer_auth(&token)
        .json(&json!({"name": "second"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
}

#[tokio::test]
async fn unauthenticated_requests_get_401_not_a_csrf_error() {
    let h = Harness::start().await;
    let r = h
        .http
        .post(h.url("/api/v1/tokens"))
        .json(&json!({"name": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn sign_out_with_a_bearer_credential_is_a_400() {
    let h = Harness::start().await;
    let token = h.api_token("cli").await;
    let r = h
        .http
        .delete(h.url("/api/v1/session"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap()["code"], "invalid_request");
    // the token was not touched
    assert_eq!(
        h.search().bearer_auth(token).send().await.unwrap().status(),
        200
    );
}

#[tokio::test]
async fn usernames_and_token_names_are_capped_at_200_characters() {
    let h = Harness::start().await;
    let r = h.sign_in_as(&"u".repeat(201), "x").await;
    assert_eq!(r.status(), 400);
    assert_eq!(h.sign_in_as(&"u".repeat(200), "x").await.status(), 401);
    let cookie = h.cookie().await;
    let create = |name: String| {
        h.http
            .post(h.url("/api/v1/tokens"))
            .header("cookie", &cookie)
            .header(CSRF, "1")
            .json(&json!({"name": name}))
            .send()
    };
    assert_eq!(create("n".repeat(201)).await.unwrap().status(), 400);
    assert_eq!(create("n".repeat(200)).await.unwrap().status(), 201);
    // characters, not bytes
    assert_eq!(create("é".repeat(200)).await.unwrap().status(), 201);
}

#[tokio::test]
async fn with_debug_a_password_sign_in_logs_the_user_and_the_method_and_never_the_password() {
    let log = crate::test_log::LogCapture::install_debug();
    let h = Harness::start().await;
    assert_eq!(h.sign_in("wrong password").await.status(), 401);
    assert_eq!(h.sign_in(PASSWORD).await.status(), 200);
    let line = log.line_containing("`admin` signed in").await;
    assert!(line.contains("password"), "{line}");
    let lines = log.lines();
    assert_eq!(
        lines.iter().filter(|l| l.contains("signed in")).count(),
        1,
        "{lines:#?}"
    );
    for secret in [PASSWORD, "wrong password"] {
        assert!(!lines.iter().any(|l| l.contains(secret)), "{lines:#?}");
    }
}

#[tokio::test]
async fn without_debug_a_password_sign_in_logs_nothing() {
    let log = crate::test_log::LogCapture::install();
    let h = Harness::start().await;
    assert_eq!(h.sign_in(PASSWORD).await.status(), 200);
    let lines = log.lines();
    assert!(!lines.iter().any(|l| l.contains("admin")), "{lines:#?}");
}
