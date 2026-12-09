//! An Admin's view of any User's API tokens and sessions, and one-time
//! sign-in links, through `/api/v1/users/{name}/...`. Time is driven by a
//! manual clock.
use crate::common;

use crate::support;

use locate64_server::{
    AuditRecord, ManualClock, Outcome, Seed, SeedDatabase, Server, ServerOptions,
};
use reqwest::Method;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use support::cookie_pair;

const ADMIN_PASSWORD: &str = "adm1n-p4ssw0rd-xyzzy";
const KID_PASSWORD: &str = "kid-p4ssw0rd-plugh";

struct Harness {
    server: locate64_server::RunningServer,
    clock: Arc<ManualClock>,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
    log: crate::test_log::LogCapture,
    http: reqwest::Client,
    admin: String,
    _dirs: Vec<tempfile::TempDir>,
}

impl Harness {
    /// A Server with an Admin and a User `kid`; `admin` is the Admin's
    /// bearer token.
    async fn start() -> Harness {
        let fixtures = tempfile::tempdir().unwrap();
        let sample = fixtures.path().join("sample.l64");
        std::fs::write(&sample, common::bytes_of(common::sample_tree(), None)).unwrap();
        let state = tempfile::tempdir().unwrap();
        let audit = Arc::new(Mutex::new(Vec::new()));
        let log = crate::test_log::LogCapture::install_debug();
        let audit_sink = audit.clone();
        let clock = Arc::new(ManualClock::new(1_800_000_000));
        let server = Server::start_with_clock(
            ServerOptions {
                audit: Some(Arc::new(move |r: &AuditRecord| {
                    audit_sink.lock().unwrap().push(r.clone())
                })),
                ..ServerOptions::new(
                    state.path().join("server"),
                    Seed {
                        admin_password: Some(ADMIN_PASSWORD.into()),
                        databases: vec![SeedDatabase {
                            name: "main".into(),
                            index_source: Some(sample),
                            ..SeedDatabase::default()
                        }],
                        ..Seed::default()
                    },
                )
            },
            clock.clone(),
        )
        .await
        .unwrap();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let base = format!("http://{}", server.addr());
        let admin = support::api_token_for(&http, &base, "admin", ADMIN_PASSWORD, "t").await;
        let h = Harness {
            server,
            clock,
            audit,
            log,
            http,
            admin,
            _dirs: vec![fixtures, state],
        };
        let (s, _) = h
            .send(
                Method::POST,
                "/api/v1/users",
                Some(&h.admin),
                Some(json!({"name": "kid", "password": KID_PASSWORD})),
            )
            .await;
        assert_eq!(s, 201);
        h
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr())
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut r = self.http.request(method, self.url(path));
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

    /// As the Admin.
    async fn admin(&self, method: Method, path: &str) -> (u16, Value) {
        self.send(method, path, Some(&self.admin), None).await
    }

    /// `kid`'s bearer token.
    async fn kid_token(&self, name: &str) -> String {
        support::api_token_for(&self.http, &self.url(""), "kid", KID_PASSWORD, name).await
    }

    /// Signs `kid` in with a password; the cookie pair.
    async fn kid_cookie(&self) -> String {
        let r = self
            .http
            .post(self.url("/api/v1/session"))
            .json(&json!({"username": "kid", "password": KID_PASSWORD}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        cookie_pair(&r)
    }

    async fn whoami_with_cookie(&self, cookie: &str) -> u16 {
        self.http
            .get(self.url("/api/v1/user"))
            .header("cookie", cookie)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn whoami_with_token(&self, token: &str) -> u16 {
        self.http
            .get(self.url("/api/v1/user"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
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
}

#[tokio::test]
async fn admin_lists_and_revokes_a_users_tokens() {
    let h = Harness::start().await;
    let value = h.kid_token("phone").await;
    let (s, list) = h.admin(Method::GET, "/api/v1/users/kid/tokens").await;
    assert_eq!(s, 200);
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "phone");
    assert!(list[0]["created"].is_u64());
    assert!(!list[0].to_string().contains(&value));
    assert_eq!(list[0].as_object().unwrap().len(), 3, "{}", list[0]);

    assert_eq!(h.whoami_with_token(&value).await, 200);
    let id = list[0]["id"].as_i64().unwrap();
    let (s, _) = h
        .admin(Method::DELETE, &format!("/api/v1/users/kid/tokens/{id}"))
        .await;
    assert_eq!(s, 204);
    assert_eq!(h.whoami_with_token(&value).await, 401);
    let (_, list) = h.admin(Method::GET, "/api/v1/users/kid/tokens").await;
    assert!(list.as_array().unwrap().is_empty());

    let revoked = h.records("user.token.revoke");
    assert_eq!(revoked.len(), 1);
    assert_eq!(
        (revoked[0].actor.as_str(), revoked[0].target.as_str()),
        ("admin", "kid")
    );
    assert_eq!(revoked[0].outcome, Outcome::Success);
    assert!(!h.everything_logged().contains(&value));
}

#[tokio::test]
async fn revoking_a_token_of_another_user_or_an_unknown_one_is_404() {
    let h = Harness::start().await;
    let (_, admin_tokens) = h.admin(Method::GET, "/api/v1/tokens").await;
    let admins = admin_tokens[0]["id"].as_i64().unwrap();
    let (s, _) = h
        .admin(
            Method::DELETE,
            &format!("/api/v1/users/kid/tokens/{admins}"),
        )
        .await;
    assert_eq!(s, 404);
    let (s, _) = h
        .admin(Method::DELETE, "/api/v1/users/kid/tokens/9999")
        .await;
    assert_eq!(s, 404);
    assert!(h.records("user.token.revoke").is_empty());
}

#[tokio::test]
async fn a_non_admin_gets_403_and_an_unknown_user_404_on_each_route() {
    let h = Harness::start().await;
    let kid = h.kid_token("t").await;
    let routes = [
        (Method::GET, "/api/v1/users/kid/tokens"),
        (Method::DELETE, "/api/v1/users/kid/tokens/1"),
        (Method::GET, "/api/v1/users/kid/sessions"),
        (Method::DELETE, "/api/v1/users/kid/sessions/1"),
        (Method::POST, "/api/v1/users/kid/sign-in-link"),
    ];
    for (method, path) in routes {
        let (s, _) = h.send(method.clone(), path, Some(&kid), None).await;
        assert_eq!(s, 403, "{method} {path}");
        let unknown = path.replace("/kid/", "/nobody/");
        let (s, _) = h.admin(method.clone(), &unknown).await;
        assert_eq!(s, 404, "{method} {unknown}");
    }
}

#[tokio::test]
async fn admin_lists_and_ends_a_users_sessions() {
    let h = Harness::start().await;
    let cookie = h.kid_cookie().await;
    let other = h.kid_cookie().await;
    let secret = cookie.split_once('=').unwrap().1;

    let (s, list) = h.admin(Method::GET, "/api/v1/users/kid/sessions").await;
    assert_eq!(s, 200);
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    for session in list {
        assert!(session["id"].is_i64());
        assert!(session["expires"].as_u64().unwrap() > 1_800_000_000);
        assert_eq!(session.as_object().unwrap().len(), 2, "{session}");
    }
    assert!(!Value::Array(list.clone()).to_string().contains(secret));

    let id = list[0]["id"].as_i64().unwrap();
    let (s, _) = h
        .admin(Method::DELETE, &format!("/api/v1/users/kid/sessions/{id}"))
        .await;
    assert_eq!(s, 204);
    // exactly one of the two cookies stopped working
    let statuses = [
        h.whoami_with_cookie(&cookie).await,
        h.whoami_with_cookie(&other).await,
    ];
    assert!(
        statuses.contains(&200) && statuses.contains(&401),
        "{statuses:?}"
    );
    let (_, list) = h.admin(Method::GET, "/api/v1/users/kid/sessions").await;
    assert_eq!(list.as_array().unwrap().len(), 1);

    let (s, _) = h
        .admin(Method::DELETE, &format!("/api/v1/users/kid/sessions/{id}"))
        .await;
    assert_eq!(s, 404, "already ended");

    let ended = h.records("user.session.end");
    assert_eq!(ended.len(), 1);
    assert_eq!(
        (ended[0].actor.as_str(), ended[0].target.as_str()),
        ("admin", "kid")
    );
    let all = h.everything_logged();
    assert!(!all.contains(secret) && !all.contains(other.split_once('=').unwrap().1));
}

#[tokio::test]
async fn an_expired_session_is_not_listed() {
    let h = Harness::start().await;
    h.kid_cookie().await;
    h.clock.advance(std::time::Duration::from_secs(31 * 86_400));
    let (_, list) = h.admin(Method::GET, "/api/v1/users/kid/sessions").await;
    assert!(list.as_array().unwrap().is_empty());
}

const LINK_TTL: u64 = 15 * 60;

impl Harness {
    async fn make_link(&self, user: &str) -> String {
        let (s, body) = self
            .admin(Method::POST, &format!("/api/v1/users/{user}/sign-in-link"))
            .await;
        assert_eq!(s, 201, "{body}");
        assert!(body["expires"].as_u64().unwrap() > 1_800_000_000);
        body["path"].as_str().unwrap().to_string()
    }

    async fn redeem(&self, link: &str) -> reqwest::Response {
        self.http.get(self.url(link)).send().await.unwrap()
    }
}

#[tokio::test]
async fn a_sign_in_link_signs_the_user_in_once() {
    let h = Harness::start().await;
    let link = h.make_link("kid").await;

    let r = h.redeem(&link).await;
    assert!(r.status().is_redirection(), "{}", r.status());
    let attrs = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .to_ascii_lowercase();
    assert!(
        attrs.contains("httponly") && attrs.contains("samesite=strict"),
        "{attrs}"
    );
    let cookie = cookie_pair(&r);
    assert_eq!(h.whoami_with_cookie(&cookie).await, 200);
    // a cookie session and nothing else
    let (_, tokens) = h.admin(Method::GET, "/api/v1/users/kid/tokens").await;
    assert!(tokens.as_array().unwrap().is_empty());
    let (_, sessions) = h.admin(Method::GET, "/api/v1/users/kid/sessions").await;
    assert_eq!(sessions.as_array().unwrap().len(), 1);

    let again = h.redeem(&link).await;
    assert_eq!(again.status(), 401);
    assert!(again.headers().get("set-cookie").is_none());
}

#[tokio::test]
async fn a_sign_in_link_expires_after_its_ttl() {
    let h = Harness::start().await;
    let link = h.make_link("kid").await;
    h.clock.advance(std::time::Duration::from_secs(LINK_TTL));
    assert_eq!(h.redeem(&link).await.status(), 401);

    let link = h.make_link("kid").await;
    h.clock
        .advance(std::time::Duration::from_secs(LINK_TTL - 1));
    assert!(h.redeem(&link).await.status().is_redirection());
}

#[tokio::test]
async fn an_unknown_link_and_a_disabled_users_link_do_not_sign_in() {
    let h = Harness::start().await;
    assert_eq!(h.redeem("/api/v1/sign-in/nonsense").await.status(), 401);
    let link = h.make_link("kid").await;
    let (s, _) = h
        .send(
            Method::PATCH,
            "/api/v1/users/kid",
            Some(&h.admin),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(h.redeem(&link).await.status(), 401);
}

#[tokio::test]
async fn no_sign_in_link_for_the_admin_account() {
    let h = Harness::start().await;
    let (s, body) = h
        .admin(Method::POST, "/api/v1/users/admin/sign-in-link")
        .await;
    assert_eq!(s, 409, "{body}");
    assert_eq!(body["code"], "admin_protected");
    assert!(h.records("user.sign_in_link.create").is_empty());
}

#[tokio::test]
async fn creating_and_redeeming_a_link_are_audited_without_its_value() {
    let h = Harness::start().await;
    let link = h.make_link("kid").await;
    let value = link.rsplit('/').next().unwrap().to_string();
    let made = h.records("user.sign_in_link.create");
    assert_eq!(made.len(), 1);
    assert_eq!(
        (
            made[0].actor.as_str(),
            made[0].target.as_str(),
            made[0].outcome
        ),
        ("admin", "kid", Outcome::Success)
    );
    let r = h.redeem(&link).await;
    let secret = cookie_pair(&r).split_once('=').unwrap().1.to_string();
    let used: Vec<_> = h
        .records("sign_in")
        .into_iter()
        .filter(|r| r.target == "link")
        .collect();
    assert_eq!(used.len(), 1);
    assert_eq!(
        (used[0].actor.as_str(), used[0].outcome),
        ("kid", Outcome::Success)
    );
    let all = h.everything_logged();
    assert!(!all.contains(&value) && !all.contains(&secret), "{all}");
}

#[tokio::test]
async fn a_session_id_is_never_handed_out_again() {
    let h = Harness::start().await;
    h.kid_cookie().await;
    let (_, list) = h.admin(Method::GET, "/api/v1/users/kid/sessions").await;
    let id = list[0]["id"].as_i64().unwrap();
    let (s, _) = h
        .admin(Method::DELETE, &format!("/api/v1/users/kid/sessions/{id}"))
        .await;
    assert_eq!(s, 204);
    h.kid_cookie().await;
    let (_, list) = h.admin(Method::GET, "/api/v1/users/kid/sessions").await;
    assert!(list[0]["id"].as_i64().unwrap() > id);
}

#[tokio::test]
async fn a_failed_redemption_is_audited_once_a_minute_without_the_link() {
    let h = Harness::start().await;
    for _ in 0..3 {
        assert_eq!(h.redeem("/api/v1/sign-in/secret-guess").await.status(), 401);
    }
    let failed: Vec<_> = h
        .records("sign_in")
        .into_iter()
        .filter(|r| r.target == "link")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].outcome, Outcome::Failure);
    assert!(!h.everything_logged().contains("secret-guess"));
}

#[tokio::test]
async fn with_debug_a_sign_in_link_logs_the_user_and_the_method_but_not_the_link() {
    let h = Harness::start().await;
    let link = h.make_link("kid").await;
    assert!(h.redeem(&link).await.status().is_redirection());
    let line = h.log.line_containing("`kid` signed in").await;
    assert!(line.contains("sign-in link"), "{line}");
    let token = link.rsplit(['/', '=']).next().unwrap().to_string();
    assert!(!h.everything_logged().contains(&token));
}
