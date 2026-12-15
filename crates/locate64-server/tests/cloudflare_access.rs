//! Cloudflare Access (ADR 0018) as the gate of the tunnel port and as a way
//! to sign in: the `Cf-Access-Jwt-Assertion` token is checked on every
//! request of the tunnel port, and its `email` names the User. The key set
//! of the team is served by a stub inside the test, signed with fixed RSA
//! test keys.
use crate::support;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use locate64_server::{
    AuditRecord, Clock, CloudflareAccessSettings, ManualClock, Seed, SeedUser, Server,
    ServerOptions, TunnelSettings,
};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::CSRF;
use support::oidc_stub::{KEY_A, KEY_B, NOW, b64, key_pair};

const TEAM: &str = "team.cloudflareaccess.com";
const AUD: &str = "0123456789abcdef-audience-tag";
const ADMIN_PASSWORD: &str = "adm1n-p4ssw0rd-xyzzy";
const TOKEN: &str = "tunnel-token-do-not-log-4f9a";
const HEADER: &str = "cf-access-jwt-assertion";

/// The team's key set endpoint.
struct Certs {
    keys: Mutex<Vec<(&'static str, RsaKeyPair)>>,
    down: AtomicBool,
    hits: AtomicUsize,
}

async fn certs(State(s): State<Arc<Certs>>) -> (axum::http::StatusCode, axum::Json<Value>) {
    s.hits.fetch_add(1, SeqCst);
    if s.down.load(SeqCst) {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(json!({})),
        );
    }
    let keys: Vec<Value> = s
        .keys
        .lock()
        .unwrap()
        .iter()
        .map(|(kid, pair)| {
            let parts: ring::rsa::PublicKeyComponents<Vec<u8>> = pair.public().into();
            json!({"kty": "RSA", "alg": "RS256", "use": "sig", "kid": kid,
                   "n": b64(&parts.n), "e": b64(&parts.e)})
        })
        .collect();
    (
        axum::http::StatusCode::OK,
        axum::Json(json!({"keys": keys, "public_cert": {"kid": "x", "cert": ""}})),
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Signer {
    Published,
    Other,
    NoneAlg,
    Hmac,
}

#[derive(Default)]
struct Opts {
    auto_create: bool,
    guest: bool,
    certs_down: bool,
}

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: tempfile::TempDir,
    certs: Arc<Certs>,
    _certs_task: tokio::task::JoinHandle<()>,
    clock: Arc<ManualClock>,
    http: reqwest::Client,
    base: String,
    tunnel: String,
    admin: String,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
}

fn user(name: &str, disabled: bool) -> SeedUser {
    SeedUser {
        name: name.into(),
        password: None,
        disabled: Some(disabled),
        rules: None,
    }
}

async fn harness(opts: Opts) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(NOW));
    let certs_state = Arc::new(Certs {
        keys: Mutex::new(vec![("k1", key_pair(KEY_A))]),
        down: AtomicBool::new(opts.certs_down),
        hits: AtomicUsize::new(0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let certs_url = format!(
        "http://{}/cdn-cgi/access/certs",
        listener.local_addr().unwrap()
    );
    let app = Router::new()
        .route("/cdn-cgi/access/certs", get(certs))
        .with_state(certs_state.clone());
    let certs_task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let audit = Arc::new(Mutex::new(Vec::new()));
    let sink = audit.clone();
    let state = dir.path().join("state");
    let server = Server::start_with_clock(
        ServerOptions {
            audit: Some(Arc::new(move |r: &AuditRecord| {
                sink.lock().unwrap().push(r.clone())
            })),
            tunnel: TunnelSettings {
                token: Some(TOKEN.into()),
                bind: "127.0.0.1:0".parse().unwrap(),
            },
            cloudflared: locate64_server::CloudflaredSettings {
                path: "/nonexistent/locate64-no-cloudflared".into(),
                ..Default::default()
            },
            cloudflare_access: Some(CloudflareAccessSettings {
                team: TEAM.into(),
                audience: AUD.into(),
                auto_create: opts.auto_create,
                certs_url: Some(certs_url),
            }),
            ..ServerOptions::new(
                state.clone(),
                Seed {
                    admin_password: Some(ADMIN_PASSWORD.into()),
                    users: vec![user("alice", false), user("dormant", true)],
                    guest_access: Some(opts.guest),
                    ..Seed::default()
                },
            )
        },
        clock.clone(),
    )
    .await
    .unwrap();
    let admin = support::api_tokens_without_sign_in(&state, &[]).admin;
    Harness {
        base: format!("http://{}", server.addr()),
        tunnel: format!("http://{}", server.tunnel_addr().unwrap()),
        _server: server,
        _dirs: dir,
        certs: certs_state,
        _certs_task: certs_task,
        clock,
        http: reqwest::Client::new(),
        admin,
        audit,
    }
}

impl Harness {
    /// A token as Cloudflare Access issues it; `tweak` edits the claims and
    /// the header before signing.
    fn mint(&self, signer: Signer, tweak: impl FnOnce(&mut Value, &mut Value)) -> String {
        let now = self.clock.now();
        let mut claims = json!({
            "iss": format!("https://{TEAM}"),
            "aud": [AUD],
            "exp": now + 300,
            "iat": now,
            "nbf": now,
            "email": "alice",
            "type": "app",
            "sub": "0000-1111",
        });
        let mut header = json!({"alg": "RS256", "typ": "JWT", "kid": "k1"});
        tweak(&mut claims, &mut header);
        if let Some(obj) = claims.as_object_mut() {
            obj.retain(|_, v| !v.is_null());
        }
        let input = format!(
            "{}.{}",
            b64(header.to_string().as_bytes()),
            b64(claims.to_string().as_bytes())
        );
        let signature = match signer {
            Signer::NoneAlg => Vec::new(),
            Signer::Hmac => {
                let parts: ring::rsa::PublicKeyComponents<Vec<u8>> =
                    key_pair(KEY_A).public().into();
                let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &parts.n);
                ring::hmac::sign(&key, input.as_bytes()).as_ref().to_vec()
            }
            Signer::Published | Signer::Other => {
                let pair = key_pair(if signer == Signer::Other {
                    KEY_B
                } else {
                    KEY_A
                });
                let mut sig = vec![0; pair.public().modulus_len()];
                pair.sign(
                    &RSA_PKCS1_SHA256,
                    &SystemRandom::new(),
                    input.as_bytes(),
                    &mut sig,
                )
                .unwrap();
                sig
            }
        };
        format!("{input}.{}", b64(&signature))
    }

    fn token(&self) -> String {
        self.mint(Signer::Published, |_, _| {})
    }

    fn token_for(&self, email: &str) -> String {
        self.mint(Signer::Published, |c, _| c["email"] = json!(email))
    }

    fn get(&self, path: &str, token: Option<&str>) -> reqwest::RequestBuilder {
        let r = self.http.get(format!("{}{path}", self.tunnel));
        match token {
            Some(t) => r.header(HEADER, t),
            None => r,
        }
    }

    async fn status(&self, path: &str, token: Option<&str>) -> u16 {
        self.get(path, token)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn user(&self, token: Option<&str>) -> (u16, Value) {
        let r = self.get("/api/v1/user", token).send().await.unwrap();
        let status = r.status().as_u16();
        (status, r.json().await.unwrap_or(Value::Null))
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

    fn advance(&self, secs: u64) {
        self.clock.advance(Duration::from_secs(secs));
    }

    /// The admin's password session cookie, signed in through the tunnel.
    async fn admin_session(&self, token: &str) -> String {
        let r = self
            .http
            .post(format!("{}/api/v1/session", self.tunnel))
            .header(HEADER, token)
            .json(&json!({"username": "admin", "password": ADMIN_PASSWORD}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        support::cookie_pair(&r)
    }
}

async fn assert_refused(r: reqwest::Response) {
    assert_eq!(r.status(), 403);
    assert_eq!(
        r.json::<Value>().await.unwrap()["code"],
        "cloudflare_access_required"
    );
}

fn resolve(vars: &[(&str, &str)]) -> Result<ServerOptions, locate64_server::StartError> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    ServerOptions::resolve(None, &|k| vars.get(k).cloned())
}

// ---- settings ----

#[test]
fn cloudflare_access_is_off_by_default() {
    assert!(resolve(&[]).unwrap().cloudflare_access.is_none());
}

#[test]
fn the_settings_come_from_the_variables() {
    let o = resolve(&[
        ("LOCATE64_CLOUDFLARE_ACCESS_TEAM", TEAM),
        ("LOCATE64_CLOUDFLARE_ACCESS_AUD", AUD),
    ])
    .unwrap()
    .cloudflare_access
    .unwrap();
    assert_eq!((o.team.as_str(), o.audience.as_str()), (TEAM, AUD));
    assert!(!o.auto_create, "off by default");
    let o = resolve(&[
        ("LOCATE64_CLOUDFLARE_ACCESS_TEAM", TEAM),
        ("LOCATE64_CLOUDFLARE_ACCESS_AUD", AUD),
        ("LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE", "true"),
    ])
    .unwrap()
    .cloudflare_access
    .unwrap();
    assert!(o.auto_create);
}

#[test]
fn team_and_audience_must_be_set_together() {
    assert!(resolve(&[("LOCATE64_CLOUDFLARE_ACCESS_TEAM", TEAM)]).is_err());
    assert!(resolve(&[("LOCATE64_CLOUDFLARE_ACCESS_AUD", AUD)]).is_err());
    // the auto-create switch alone only warns: Cloudflare Access stays off
    assert!(
        resolve(&[("LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE", "true")])
            .unwrap()
            .cloudflare_access
            .is_none()
    );
}

#[tokio::test]
async fn a_team_with_a_path_a_port_or_a_scheme_is_refused() {
    for team in [
        "http://team.cloudflareaccess.com",
        "https://team.cloudflareaccess.com",
        "team.cloudflareaccess.com/cdn-cgi",
        "team.cloudflareaccess.com/",
        "team.cloudflareaccess.com:8443",
        "team cloudflareaccess.com",
        "user@team.cloudflareaccess.com",
    ] {
        // the seed carries it, the start refuses it
        let o = resolve(&[
            ("LOCATE64_CLOUDFLARE_ACCESS_TEAM", team),
            ("LOCATE64_CLOUDFLARE_ACCESS_AUD", AUD),
        ])
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let started = Server::start(ServerOptions {
            tunnel: TunnelSettings {
                token: Some(TOKEN.into()),
                bind: "127.0.0.1:0".parse().unwrap(),
            },
            cloudflared: locate64_server::CloudflaredSettings {
                path: "/nonexistent/locate64-no-cloudflared".into(),
                ..Default::default()
            },
            cloudflare_access: o.cloudflare_access,
            ..ServerOptions::new(dir.path().join("state"), Seed::default())
        })
        .await;
        assert!(started.is_err(), "{team}");
    }
}

// ---- the gate ----

#[tokio::test]
async fn a_valid_token_passes_on_every_route_of_the_tunnel_port() {
    let h = harness(Opts::default()).await;
    let t = h.token();
    for path in ["/healthz", "/api/v1/server-info", "/", "/nowhere"] {
        let status = h.status(path, Some(&t)).await;
        assert_ne!(status, 403, "{path}");
    }
}

#[tokio::test]
async fn without_a_valid_token_every_route_of_the_tunnel_port_is_refused() {
    let h = harness(Opts::default()).await;
    let bad: Vec<(&str, Option<String>)> = vec![
        ("missing", None),
        ("garbage", Some("not.a.token".into())),
        (
            "expired",
            Some(h.mint(Signer::Published, |c, _| {
                c["exp"] = json!(NOW - 120);
            })),
        ),
        (
            "not yet valid",
            Some(h.mint(Signer::Published, |c, _| {
                c["nbf"] = json!(NOW + 120);
            })),
        ),
        ("forged", Some(h.mint(Signer::Other, |_, _| {}))),
        (
            "wrong issuer",
            Some(h.mint(Signer::Published, |c, _| {
                c["iss"] = json!("https://other.cloudflareaccess.com");
            })),
        ),
        (
            "wrong audience",
            Some(h.mint(Signer::Published, |c, _| c["aud"] = json!(["another-tag"]))),
        ),
        (
            "no audience",
            Some(h.mint(Signer::Published, |c, _| c["aud"] = Value::Null)),
        ),
        (
            "no expiry",
            Some(h.mint(Signer::Published, |c, _| c["exp"] = Value::Null)),
        ),
        (
            "alg none",
            Some(h.mint(Signer::NoneAlg, |_, hd| hd["alg"] = json!("none"))),
        ),
        (
            "hs256",
            Some(h.mint(Signer::Hmac, |_, hd| hd["alg"] = json!("HS256"))),
        ),
        (
            "rs384",
            Some(h.mint(Signer::Published, |_, hd| hd["alg"] = json!("RS384"))),
        ),
    ];
    for (what, token) in bad {
        for path in ["/healthz", "/api/v1/server-info", "/", "/api/v1/user"] {
            let r = h.get(path, token.as_deref()).send().await.unwrap();
            assert_eq!(r.status(), 403, "{what} {path}");
            assert_eq!(
                r.json::<Value>().await.unwrap()["code"],
                "cloudflare_access_required",
                "{what} {path}"
            );
        }
    }
}

#[tokio::test]
async fn a_repeated_header_is_refused() {
    let h = harness(Opts::default()).await;
    let t = h.token();
    let r = h
        .http
        .get(format!("{}/healthz", h.tunnel))
        .header(HEADER, &t)
        .header(HEADER, &t)
        .send()
        .await
        .unwrap();
    assert_refused(r).await;
}

#[tokio::test]
async fn the_token_clock_is_the_servers_clock_with_the_leeway() {
    let h = harness(Opts::default()).await;
    let t = h.token();
    assert_eq!(h.status("/healthz", Some(&t)).await, 200);
    // exp is 300 s ahead; the leeway is 60 s
    h.advance(300 + 59);
    assert_eq!(h.status("/healthz", Some(&t)).await, 200);
    h.advance(2);
    assert_eq!(h.status("/healthz", Some(&t)).await, 403);
    // a token valid from a moment ahead passes within the leeway
    let soon = h.mint(Signer::Published, |c, _| c["nbf"] = json!(NOW + 359 + 50));
    assert_eq!(h.status("/healthz", Some(&soon)).await, 200);
}

#[tokio::test]
async fn an_access_token_has_no_nonce_and_may_name_several_audiences() {
    let h = harness(Opts::default()).await;
    let t = h.mint(Signer::Published, |c, _| c["aud"] = json!(["first", AUD]));
    assert_eq!(h.status("/healthz", Some(&t)).await, 200);
}

#[tokio::test]
async fn the_normal_port_neither_needs_nor_believes_the_header() {
    let h = harness(Opts::default()).await;
    let r = h
        .http
        .get(format!("{}/healthz", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    // a valid token signs nobody in there
    let r = h
        .http
        .get(format!("{}/api/v1/user", h.base))
        .header(HEADER, h.token_for("alice"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // and a forged one is not even looked at
    let r = h
        .http
        .get(format!("{}/healthz", h.base))
        .header(HEADER, "forged")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn the_cloudflare_authorization_cookie_is_not_read() {
    let h = harness(Opts::default()).await;
    let r = h
        .http
        .get(format!("{}/healthz", h.tunnel))
        .header("cookie", format!("CF_Authorization={}", h.token()))
        .send()
        .await
        .unwrap();
    assert_refused(r).await;
}

// ---- keys ----

#[tokio::test]
async fn keys_are_cached_and_rotate_without_a_restart() {
    let h = harness(Opts::default()).await;
    let t = h.token();
    for _ in 0..5 {
        assert_eq!(h.status("/healthz", Some(&t)).await, 200);
    }
    assert_eq!(h.certs.hits.load(SeqCst), 1, "one fetch serves them all");
    // the team rotates: k1 is gone, k2 (the other key) signs from now on
    *h.certs.keys.lock().unwrap() = vec![("k2", key_pair(KEY_B))];
    let rotated = h.mint(Signer::Other, |_, hd| hd["kid"] = json!("k2"));
    // too soon after the last fetch: the unknown key id does not force one
    assert_eq!(h.status("/healthz", Some(&rotated)).await, 403);
    assert_eq!(h.certs.hits.load(SeqCst), 1);
    h.advance(31);
    let rotated = h.mint(Signer::Other, |_, hd| hd["kid"] = json!("k2"));
    assert_eq!(h.status("/healthz", Some(&rotated)).await, 200);
    // the old key no longer verifies
    let old = h.token();
    assert_eq!(h.status("/healthz", Some(&old)).await, 403);
}

#[tokio::test]
async fn unknown_key_ids_cannot_make_the_server_fetch_without_limit() {
    let h = harness(Opts::default()).await;
    assert_eq!(h.status("/healthz", Some(&h.token())).await, 200);
    for i in 0..30 {
        let t = h.mint(Signer::Published, |_, hd| {
            hd["kid"] = json!(format!("unknown-{i}"))
        });
        assert_eq!(h.status("/healthz", Some(&t)).await, 403);
    }
    assert_eq!(h.certs.hits.load(SeqCst), 1);
    h.advance(31);
    for i in 0..30 {
        let t = h.mint(Signer::Published, |_, hd| {
            hd["kid"] = json!(format!("more-{i}"))
        });
        assert_eq!(h.status("/healthz", Some(&t)).await, 403);
    }
    assert_eq!(h.certs.hits.load(SeqCst), 2, "one more per 30 seconds");
}

#[tokio::test]
async fn without_usable_keys_the_tunnel_port_refuses_and_recovers_by_itself() {
    let h = harness(Opts {
        certs_down: true,
        ..Opts::default()
    })
    .await;
    let t = h.token();
    for _ in 0..10 {
        assert_eq!(h.status("/healthz", Some(&t)).await, 403);
    }
    assert_eq!(
        h.certs.hits.load(SeqCst),
        1,
        "a down key set is not hammered"
    );
    // the normal port is unaffected
    let r = h
        .http
        .get(format!("{}/healthz", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    // it comes back, and so does the tunnel port, with no restart
    h.certs.down.store(false, SeqCst);
    h.advance(10);
    let t = h.token();
    assert_eq!(h.status("/healthz", Some(&t)).await, 200);
}

#[tokio::test]
async fn an_empty_key_set_is_no_usable_keys() {
    let h = harness(Opts::default()).await;
    h.certs.keys.lock().unwrap().clear();
    assert_eq!(h.status("/healthz", Some(&h.token())).await, 403);
    h.certs.keys.lock().unwrap().push(("k1", key_pair(KEY_A)));
    h.advance(10);
    assert_eq!(h.status("/healthz", Some(&h.token())).await, 200);
}

// ---- who the request is ----

#[tokio::test]
async fn the_email_signs_the_user_in() {
    let h = harness(Opts::default()).await;
    let (status, body) = h.user(Some(&h.token_for("alice"))).await;
    assert_eq!(status, 200);
    assert_eq!(body["username"], "alice");
    assert_eq!(body["is_admin"], false);
    assert_eq!(body["sign_in"], "cloudflare_access");
}

#[tokio::test]
async fn a_bearer_token_comes_first_and_a_bad_one_is_a_401() {
    let h = harness(Opts::default()).await;
    let t = h.token_for("alice");
    let r = h
        .get("/api/v1/user", Some(&t))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "admin");
    let r = h
        .get("/api/v1/user", Some(&t))
        .bearer_auth("wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_valid_session_comes_before_the_email() {
    let h = harness(Opts::default()).await;
    let t = h.token_for("alice");
    let cookie = h.admin_session(&t).await;
    let r = h
        .get("/api/v1/user", Some(&t))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "admin");
    assert_eq!(body["sign_in"], "session");
}

#[tokio::test]
async fn a_stale_session_cookie_does_not_block_the_email() {
    let h = harness(Opts::default()).await;
    let r = h
        .get("/api/v1/user", Some(&h.token_for("alice")))
        .header("cookie", "locate64_session=deadbeef")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["username"], "alice");
}

#[tokio::test]
async fn a_stale_session_cookie_without_a_user_is_a_401_never_the_guest() {
    let h = harness(Opts {
        guest: true,
        ..Opts::default()
    })
    .await;
    let r = h
        .get("/api/v1/user", Some(&h.token_for("nobody")))
        .header("cookie", "locate64_session=deadbeef")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // and so is it without any cookie: a named e-mail is never the Guest
    assert_eq!(h.user(Some(&h.token_for("nobody"))).await.0, 401);
    for name in ["admin", "dormant"] {
        assert_eq!(h.user(Some(&h.token_for(name))).await.0, 401, "{name}");
    }
}

#[tokio::test]
async fn a_token_without_email_may_fall_through_to_the_guest() {
    let h = harness(Opts {
        guest: true,
        ..Opts::default()
    })
    .await;
    let t = h.mint(Signer::Published, |c, _| c["email"] = Value::Null);
    let (status, body) = h.user(Some(&t)).await;
    assert_eq!(status, 200);
    assert_eq!(body["guest"], true);
}

#[tokio::test]
async fn without_a_user_and_without_guest_access_it_is_a_401() {
    let h = harness(Opts::default()).await;
    assert_eq!(h.user(Some(&h.token_for("nobody"))).await.0, 401);
}

#[tokio::test]
async fn the_admin_and_disabled_users_are_never_signed_in_by_email() {
    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    for name in ["admin", "ADMIN", "dormant"] {
        assert_eq!(h.user(Some(&h.token_for(name))).await.0, 401, "{name}");
    }
}

#[tokio::test]
async fn a_token_without_email_passes_the_gate_and_names_nobody() {
    let h = harness(Opts::default()).await;
    let t = h.mint(Signer::Published, |c, _| c["email"] = Value::Null);
    assert_eq!(h.status("/healthz", Some(&t)).await, 200);
    assert_eq!(h.user(Some(&t)).await.0, 401);
    // an Admin's own password works through the tunnel all the same
    assert!(!h.admin_session(&t).await.is_empty());
}

#[tokio::test]
async fn auto_create_is_off_by_default_and_creates_the_user_when_on() {
    let off = harness(Opts::default()).await;
    assert_eq!(
        off.user(Some(&off.token_for("new@example.test"))).await.0,
        401
    );
    assert!(off.records("user.create").is_empty());

    let on = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    let t = on.token_for("new@example.test");
    let (status, body) = on.user(Some(&t)).await;
    assert_eq!(status, 200);
    assert_eq!(body["username"], "new@example.test");
    on.user(Some(&t)).await;
    let created = on.records("user.create");
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].actor_kind.as_str(), "cloudflare_access");
    assert_eq!(created[0].target, "new@example.test");
    // a name no User may have is not created
    assert_eq!(on.user(Some(&on.token_for("bad name\n"))).await.0, 401);
}

#[tokio::test]
async fn unsafe_requests_signed_in_by_the_email_need_the_csrf_header() {
    let h = harness(Opts::default()).await;
    let t = h.token_for("alice");
    let url = format!("{}/api/v1/tokens", h.tunnel);
    let r = h
        .http
        .post(&url)
        .header(HEADER, &t)
        .json(&json!({"name": "mine"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    assert_eq!(
        r.json::<Value>().await.unwrap()["code"],
        "csrf_header_required"
    );
    let r = h
        .http
        .post(&url)
        .header(HEADER, &t)
        .header(CSRF, "1")
        .json(&json!({"name": "mine"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
}

// ---- audit ----

#[tokio::test]
async fn actions_of_a_user_signed_in_by_the_email_say_so() {
    let h = harness(Opts::default()).await;
    let r = h
        .http
        .post(format!("{}/api/v1/tokens", h.tunnel))
        .header(HEADER, h.token_for("alice"))
        .header(CSRF, "1")
        .json(&json!({"name": "mine"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let records = h.records("token.create");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].actor, "alice");
    assert_eq!(records[0].via, Some("cloudflare_access"));
    assert!(
        records[0]
            .to_json_line()
            .contains("\"via\":\"cloudflare_access\"")
    );
}

#[tokio::test]
async fn refusals_are_audited_and_throttled_per_client() {
    let h = harness(Opts::default()).await;
    for _ in 0..5 {
        let r = h
            .http
            .get(format!("{}/healthz", h.tunnel))
            .header("cf-connecting-ip", "203.0.113.7")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403);
    }
    let records = h.records("sign_in");
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(r.target, "cloudflare_access");
    assert_eq!(r.outcome.as_str(), "failure");
    assert_eq!(r.client_ip.as_deref(), Some("203.0.113.7"));
    // another client has its own
    h.http
        .get(format!("{}/healthz", h.tunnel))
        .header("cf-connecting-ip", "203.0.113.8")
        .send()
        .await
        .unwrap();
    assert_eq!(h.records("sign_in").len(), 2);
    // and a quiet minute later the first is recorded again
    h.advance(61);
    h.http
        .get(format!("{}/healthz", h.tunnel))
        .header("cf-connecting-ip", "203.0.113.7")
        .send()
        .await
        .unwrap();
    assert_eq!(h.records("sign_in").len(), 3);
}

#[tokio::test]
async fn a_name_that_may_not_sign_in_is_audited_once_a_minute() {
    let h = harness(Opts::default()).await;
    let t = h.token_for("dormant");
    for _ in 0..4 {
        assert_eq!(h.user(Some(&t)).await.0, 401);
    }
    let records = h.records("sign_in");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].actor_kind.as_str(), "cloudflare_access");
    assert_eq!(records[0].actor, "dormant");
    assert_eq!(records[0].outcome.as_str(), "failure");
    h.advance(61);
    let t = h.token_for("dormant");
    h.user(Some(&t)).await;
    assert_eq!(h.records("sign_in").len(), 2);
}

#[tokio::test]
async fn tokens_and_keys_never_reach_the_audit_records() {
    let h = harness(Opts::default()).await;
    let t = h.token_for("dormant");
    h.user(Some(&t)).await;
    h.status("/healthz", Some("bogus.token.value")).await;
    let all = format!("{:?}", h.audit.lock().unwrap());
    assert!(!all.contains(&t));
    assert!(!all.contains("bogus.token.value"));
}
