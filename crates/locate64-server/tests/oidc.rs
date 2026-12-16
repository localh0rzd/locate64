//! OIDC sign-in against a stub provider running inside the test: discovery,
//! JWKS, authorization (simulated by the test acting as the browser) and
//! token endpoints. The provider's RSA keys are fixed PKCS#1 DER test fixtures (base64).
use crate::common;

use crate::support;

use axum::Router;
use axum::routing::get;
use locate64_server::{
    Effect, ManualClock, OidcSettings, Permission, Seed, SeedDatabase, SeedRule, SeedUser, Server,
    ServerOptions,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use support::CSRF;
use support::oidc_stub::*;

fn with_query(url: &str, pairs: &[(&str, &str)]) -> String {
    let mut url = url::Url::parse(url).unwrap();
    url.query_pairs_mut().extend_pairs(pairs);
    url.to_string()
}

/// A self-signed certificate for 127.0.0.1, as PEM (certificate, key).
fn self_signed() -> (String, String) {
    let generated = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    (generated.cert.pem(), generated.signing_key.serialize_pem())
}

async fn serve_tls(listener: tokio::net::TcpListener, app: Router, (cert, key): (String, String)) {
    use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    use tokio_rustls::rustls::{ServerConfig, crypto::ring};
    let certs: Vec<_> = CertificateDer::pem_slice_iter(cert.as_bytes())
        .collect::<Result<_, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            return;
        };
        let (acceptor, app) = (acceptor.clone(), app.clone());
        tokio::spawn(async move {
            let Ok(tls) = acceptor.accept(tcp).await else {
                return;
            };
            let _ =
                hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
                    .serve_connection(
                        hyper_util::rt::TokioIo::new(tls),
                        hyper_util::service::TowerToHyperService::new(app),
                    )
                    .await;
        });
    }
}

async fn start_stub(
    clock: Arc<ManualClock>,
    expected_redirect: String,
    client_secret: Option<&'static str>,
    tls: Option<(String, String)>,
) -> (Stub, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let scheme = if tls.is_some() { "https" } else { "http" };
    let issuer = format!("{scheme}://{}/realms/home", listener.local_addr().unwrap());
    let state = new_state(clock, issuer.clone(), expected_redirect, client_secret);
    let app = router(state.clone());
    let task = tokio::spawn(async move {
        match tls {
            Some(pair) => serve_tls(listener, app, pair).await,
            None => axum::serve(listener, app).await.unwrap(),
        }
    });
    (Stub { state, task }, issuer)
}

fn allow_pub() -> Vec<SeedRule> {
    vec![SeedRule {
        database: "main".into(),
        path: Some("/r/pub".into()),
        effect: Effect::Allow,
        permission: Permission::Metadata,
    }]
}

/// How the stub provider is served.
#[derive(Clone, Copy, PartialEq)]
enum Https {
    No,
    /// Over TLS with a self-signed certificate the Server is told to trust.
    WithCaFile,
    /// The same, with the Server not told.
    WithoutCaFile,
}

struct Opts {
    trust_proxy: bool,
    https: Https,
    scopes: &'static [&'static str],
    auto_create: bool,
    claim: &'static str,
    admin_group: &'static str,
    /// The Admin has no password yet.
    setup_pending: bool,
    secret: Option<&'static str>,
    base_path: &'static str,
    /// The tunnel port is on, and the settings name no external address.
    tunnel: bool,
    provider_logout: bool,
    /// The Public URL the Server is told (also the callback's root).
    public_url: Option<&'static str>,
    /// A complete redirect URL setting.
    redirect_url: Option<&'static str>,
    /// The old external URL setting is given (ignored with `tunnel`).
    external_url: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            trust_proxy: true,
            https: Https::No,
            scopes: &[],
            auto_create: false,
            claim: "",
            admin_group: "",
            setup_pending: false,
            secret: Some(SECRET),
            base_path: "",
            tunnel: false,
            provider_logout: true,
            public_url: None,
            redirect_url: None,
            external_url: true,
        }
    }
}

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    stub: Stub,
    clock: Arc<ManualClock>,
    log: crate::test_log::LogCapture,
    audit: Arc<Mutex<Vec<locate64_server::AuditRecord>>>,
    http: reqwest::Client,
    base: String,
    base_path: &'static str,
    admin: String,
    tunnel_base: Option<String>,
}

async fn harness(opts: Opts) -> Harness {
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
    let clock = Arc::new(ManualClock::new(NOW));
    let certificate = (opts.https != Https::No).then(self_signed);
    let ca_file = (opts.https == Https::WithCaFile).then(|| {
        let path = fixtures.path().join("ca.pem");
        std::fs::write(&path, &certificate.as_ref().unwrap().0).unwrap();
        path
    });
    let (stub, issuer) = start_stub(
        clock.clone(),
        format!(
            "https://files.example.test{}/api/v1/oidc/callback",
            opts.base_path
        ),
        opts.secret,
        certificate,
    )
    .await;
    let log = crate::test_log::LogCapture::install_debug();
    let audit = Arc::new(Mutex::new(Vec::new()));
    let audit_sink = audit.clone();
    let server = Server::start_with_clock(
        ServerOptions {
            audit: Some(Arc::new(move |r: &locate64_server::AuditRecord| {
                audit_sink.lock().unwrap().push(r.clone())
            })),
            base_path: locate64_server::BasePath::parse(opts.base_path).unwrap(),
            tunnel: locate64_server::TunnelSettings {
                token: opts.tunnel.then(|| "tunnel-token".to_string()),
                bind: "127.0.0.1:0".parse().unwrap(),
            },
            oidc: Some(OidcSettings {
                issuer,
                client_id: CLIENT_ID.into(),
                client_secret: opts.secret.map(str::to_string),
                external_url: (!opts.tunnel && opts.external_url).then(|| "https://files.example.test/".into()),
                user_claim: opts.claim.into(),
                admin_group: opts.admin_group.into(),
                auto_create: opts.auto_create,
                scopes: opts.scopes.iter().map(|s| s.to_string()).collect(),
                ca_file,
                provider_logout: opts.provider_logout,
                redirect_url: opts.redirect_url.map(str::to_string),
                ..OidcSettings::default()
            }),
            trusted_proxies: locate64_server::TrustedProxies::parse(if opts.trust_proxy {
                "127.0.0.0/8"
            } else {
                ""
            })
            .unwrap(),
            ..ServerOptions::new(
                state.path().to_path_buf(),
                Seed {
                    public_url: opts.public_url.map(str::to_string),
                    admin_password: (!opts.setup_pending).then(|| "pw".into()),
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
                    users: vec![
                        SeedUser {
                            name: "alice".into(),
                            password: None,
                            disabled: Some(false),
                            rules: Some(allow_pub()),
                        },
                        SeedUser {
                            name: "dormant".into(),
                            password: None,
                            disabled: Some(true),
                            rules: Some(allow_pub()),
                        },
                    ],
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
    let tunnel_base = server.tunnel_addr().map(|a| format!("http://{a}"));
    // only the Admin calls the API with a token; alice and dormant come in through OIDC
    let admin = support::api_tokens_without_sign_in(state.path(), &[]).admin;
    Harness {
        _server: server,
        _dirs: (fixtures, state),
        stub,
        clock,
        log,
        audit,
        http,
        base,
        base_path: opts.base_path,
        admin,
        tunnel_base,
    }
}

/// One login the "browser" has begun and the provider has approved.
struct Login {
    state: String,
    code: String,
    /// The `name=value` of the binding cookie.
    binder: String,
    authorize: url::Url,
}

impl Harness {
    fn url(&self, path: &str) -> String {
        format!("{}{}{path}", self.base, self.base_path)
    }

    fn set(&self, f: impl FnOnce(&mut Tweak)) {
        f(&mut self.stub.state.tweak.lock().unwrap());
    }

    fn claims(&self, claims: Value) {
        self.set(|t| t.claims = claims.as_object().unwrap().clone());
    }

    /// Visits the login route and, as the provider would, approves it.
    async fn begin(&self, return_path: Option<&str>) -> Login {
        self.begin_as("198.51.100.1", return_path).await
    }

    /// Like [`Harness::begin`], from the client address `client` (the Server
    /// trusts this test's peer as a proxy and reads `X-Forwarded-For`).
    async fn begin_as(&self, client: &str, return_path: Option<&str>) -> Login {
        let r = self.login_request(client, return_path).await;
        self.approve(r)
    }

    /// The provider approves the login that `r` (the login route's answer)
    /// sent the browser to.
    fn approve(&self, r: reqwest::Response) -> Login {
        assert_eq!(r.status(), 303);
        let authorize = url::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
        let binder = support::cookie_pair(&r);
        let params: HashMap<_, _> = authorize.query_pairs().into_owned().collect();
        let code = format!("code-{}", params["state"]);
        self.stub.state.granted.lock().unwrap().insert(
            code.clone(),
            Granted {
                nonce: params["nonce"].clone(),
                challenge: params["code_challenge"].clone(),
            },
        );
        Login {
            state: params["state"].clone(),
            code,
            binder,
            authorize,
        }
    }

    async fn login_request(&self, client: &str, return_path: Option<&str>) -> reqwest::Response {
        let query: Vec<_> = return_path.map(|p| ("return", p)).into_iter().collect();
        self.http
            .get(with_query(&self.url("/api/v1/oidc/login"), &query))
            .header("x-forwarded-for", client)
            .send()
            .await
            .unwrap()
    }

    async fn callback(&self, state: &str, code: &str, cookie: Option<&str>) -> reqwest::Response {
        let mut request = self.http.get(with_query(
            &self.url("/api/v1/oidc/callback"),
            &[("state", state), ("code", code)],
        ));
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        request.send().await.unwrap()
    }

    async fn finish(&self, login: &Login) -> reqwest::Response {
        self.callback(&login.state, &login.code, Some(&login.binder))
            .await
    }

    /// A whole sign-in; the response of the callback.
    async fn sign_in(&self) -> reqwest::Response {
        let login = self.begin(None).await;
        self.finish(&login).await
    }

    async fn users(&self) -> String {
        self.http
            .get(self.url("/api/v1/users"))
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
    }
}

/// The session cookie among a response's `Set-Cookie` headers.
fn session_cookie(r: &reqwest::Response) -> Option<String> {
    r.headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with("locate64_session="))
        .map(str::to_string)
}

fn pair_of(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_string()
}

async fn code_of(r: reqwest::Response) -> (u16, String) {
    let status = r.status().as_u16();
    let body: Value = r.json().await.unwrap();
    (status, body["code"].as_str().unwrap().to_string())
}

/// A failed browser sign-in sends the browser back to the web UI with the error code, gives no session and
/// creates nobody.
async fn assert_sent_to_web_ui(h: &Harness, r: reqwest::Response, code: &str) {
    assert!(session_cookie(&r).is_none());
    assert_eq!(r.status(), 303);
    assert_eq!(
        r.headers()["location"].to_str().unwrap(),
        format!("{}/?sign-in-error={code}", h.base_path)
    );
    assert!(!h.users().await.contains("sub-"), "nobody is created");
}

/// A browser login that fails before the provider is reached also goes back to the web UI.
fn assert_login_sent_to_web_ui(h: &Harness, r: &reqwest::Response, code: &str) {
    assert_eq!(r.status(), 303);
    assert_eq!(
        r.headers()["location"].to_str().unwrap(),
        format!("{}/?sign-in-error={code}", h.base_path)
    );
}

/// The sign-in must fail with `status` and `code`, give no session and
/// create nobody.
async fn assert_refused(h: &Harness, r: reqwest::Response, status: u16, code: &str) {
    assert!(session_cookie(&r).is_none());
    assert_eq!(code_of(r).await, (status, code.to_string()));
    assert!(!h.users().await.contains("sub-"), "nobody is created");
}

#[tokio::test]
async fn a_full_sign_in_yields_a_working_session() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;

    // the redirect to the provider carries the flow's parameters
    let q: HashMap<_, _> = login.authorize.query_pairs().into_owned().collect();
    assert_eq!(login.authorize.path(), "/realms/home/authorize");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], CLIENT_ID);
    assert_eq!(q["redirect_uri"], REDIRECT);
    assert_eq!(q["scope"], "openid");
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(!q["state"].is_empty() && !q["nonce"].is_empty());

    let r = h.finish(&login).await;
    assert_eq!(r.status(), 200);
    assert!(r.headers().get("location").is_none());
    assert_eq!(r.headers()["cache-control"], "no-store");
    assert_eq!(r.headers()["content-security-policy"], "default-src 'none'");
    assert!(
        r.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let cookie = session_cookie(&r).expect("a session cookie");
    let page = r.text().await.unwrap();
    assert!(
        page.contains(r#"<meta http-equiv="refresh" content="0;url=/">"#),
        "{page}"
    );
    assert!(page.contains(r#"<a href="/">"#), "{page}");
    // the same attributes as the built-in sign-in
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Strict"), "{cookie}");
    assert!(cookie.contains("Path=/;"), "{cookie}");
    assert!(cookie.contains("Max-Age=2592000"), "{cookie}");
    let cookie = pair_of(&cookie);

    let me: Value = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        me,
        json!({"username": "alice", "is_admin": false, "guest": false, "sign_in": "session"})
    );

    // the CSRF rule applies to this session like any other
    let search = |csrf: bool| {
        let mut r = h
            .http
            .post(h.url("/api/v1/search"))
            .header("cookie", &cookie)
            .json(&json!({"query": "bin"}));
        if csrf {
            r = r.header(CSRF, "1");
        }
        r.send()
    };
    assert_eq!(search(false).await.unwrap().status(), 403);
    assert_eq!(search(true).await.unwrap().status(), 200);

    // and it ends with the built-in sign-out
    let out = h
        .http
        .delete(h.url("/api/v1/session"))
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(out.status(), 204);
    let again = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), 401);
}

#[tokio::test]
async fn the_session_cookie_honours_the_base_path() {
    let h = harness(Opts {
        base_path: "/l64",
        ..Opts::default()
    })
    .await;
    let login = h.begin(Some("/search")).await;
    // the redirect URL registered with the provider includes the base path
    let q: HashMap<_, _> = login.authorize.query_pairs().into_owned().collect();
    assert_eq!(
        q["redirect_uri"],
        "https://files.example.test/l64/api/v1/oidc/callback"
    );
    let r = h.finish(&login).await;
    assert_eq!(r.status(), 200);
    assert!(session_cookie(&r).unwrap().contains("Path=/l64;"));
    let page = r.text().await.unwrap();
    assert!(page.contains(r#"content="0;url=/l64/search""#), "{page}");
}

#[tokio::test]
async fn an_explicit_redirect_url_wins_over_the_external_url() {
    use locate64_server::BasePath;
    let settings = OidcSettings {
        issuer: "https://idp.example.test".into(),
        client_id: "c".into(),
        redirect_url: Some("https://elsewhere.test/cb".into()),
        external_url: Some("https://files.example.test".into()),
        ..OidcSettings::default()
    };
    assert_eq!(
        settings
            .validate(&BasePath::parse("/x").unwrap())
            .unwrap()
            .unwrap()
            .as_str(),
        "https://elsewhere.test/cb"
    );
    let without = OidcSettings {
        redirect_url: None,
        external_url: None,
        ..settings
    };
    // no URL at all is fine: the Public URL or the request supplies the callback
    assert!(without.validate(&BasePath::default()).unwrap().is_none());
}

#[tokio::test]
async fn a_return_path_leading_off_site_is_refused() {
    let h = harness(Opts::default()).await;
    for bad in [
        "//evil.test",
        "https://evil.test/",
        "/\\evil.test",
        "evil",
        "/a b",
        "/x@evil.test",
    ] {
        let r = h
            .http
            .get(with_query(&h.url("/api/v1/oidc/login"), &[("return", bad)]))
            .send()
            .await
            .unwrap();
        assert_eq!(code_of(r).await, (400, "invalid_request".into()), "{bad}");
    }
    // a path that is local but full of HTML syntax is escaped in the page
    let login = h.begin(Some("/s?q=a%20b&r=\"x\"<y>'z#f")).await;
    let page = h.finish(&login).await.text().await.unwrap();
    let escaped = "/s?q=a%20b&amp;r=&quot;x&quot;&lt;y&gt;&#39;z#f";
    assert!(
        page.contains(&format!(r#"content="0;url={escaped}""#)),
        "{page}"
    );
    assert!(page.contains(&format!(r#"<a href="{escaped}">"#)), "{page}");
    assert!(!page.contains("<y>") && !page.contains("\"x\""), "{page}");
}

#[tokio::test]
async fn an_unknown_state_is_refused() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    let r = h
        .callback("not-the-state", &login.code, Some(&login.binder))
        .await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

#[tokio::test]
async fn a_replayed_callback_is_refused() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    assert_eq!(h.finish(&login).await.status(), 200);
    // the provider would refuse the spent code too; the state is spent here
    h.stub.state.granted.lock().unwrap().insert(
        login.code.clone(),
        Granted {
            nonce: "irrelevant".into(),
            challenge: "irrelevant".into(),
        },
    );
    let r = h.finish(&login).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

#[tokio::test]
async fn a_failed_callback_spends_the_state_too() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    let r = h
        .callback(&login.state, "wrong-code", Some(&login.binder))
        .await;
    assert_eq!(r.status(), 303);
    let r = h.finish(&login).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

#[tokio::test]
async fn a_callback_from_another_browser_is_refused() {
    let h = harness(Opts::default()).await;
    // a third party began the login and lures the victim into the callback
    let login = h.begin(None).await;
    let other = h.begin(None).await;
    let r = h.callback(&login.state, &login.code, None).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
    let login = h.begin(None).await;
    let r = h
        .callback(&login.state, &login.code, Some(&other.binder))
        .await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

#[tokio::test]
async fn a_login_pending_too_long_is_refused() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    h.clock.advance(std::time::Duration::from_secs(601));
    let r = h.finish(&login).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

#[tokio::test]
async fn a_login_the_provider_denied_is_refused() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    let r = h
        .http
        .get(with_query(
            &h.url("/api/v1/oidc/callback"),
            &[("state", login.state.as_str()), ("error", "access_denied")],
        ))
        .header("cookie", &login.binder)
        .send()
        .await
        .unwrap();
    assert_sent_to_web_ui(&h, r, "oidc_denied").await;
}

/// Signs in with auto-creation on, so that accepting the token would show.
async fn assert_token_rejected(tweak: impl FnOnce(&Harness)) {
    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": "sub-intruder"}));
    tweak(&h);
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_token_invalid").await;
}

#[tokio::test]
async fn a_nonce_mismatch_is_rejected() {
    assert_token_rejected(|h| h.claims(json!({"sub": "sub-intruder", "nonce": "replayed"}))).await;
}

#[tokio::test]
async fn a_missing_nonce_is_rejected() {
    assert_token_rejected(|h| h.claims(json!({"sub": "sub-intruder", "nonce": null}))).await;
}

#[tokio::test]
async fn a_wrong_issuer_is_rejected() {
    assert_token_rejected(|h| {
        h.claims(json!({"sub": "sub-intruder", "iss": "https://evil.example.test"}))
    })
    .await;
}

#[tokio::test]
async fn a_wrong_audience_is_rejected() {
    assert_token_rejected(|h| h.claims(json!({"sub": "sub-intruder", "aud": "another-client"})))
        .await;
}

#[tokio::test]
async fn several_audiences_without_the_authorized_party_are_rejected() {
    assert_token_rejected(|h| {
        h.claims(json!({"sub": "sub-intruder", "aud": [CLIENT_ID, "another-client"]}))
    })
    .await;
    assert_token_rejected(|h| {
        h.claims(json!({"sub": "sub-intruder", "aud": [CLIENT_ID, "x"], "azp": "x"}))
    })
    .await;
}

#[tokio::test]
async fn an_expired_token_is_rejected() {
    assert_token_rejected(|h| {
        h.claims(json!({"sub": "sub-intruder", "exp": NOW - 3600, "iat": NOW - 7200}))
    })
    .await;
}

#[tokio::test]
async fn a_token_issued_in_the_future_is_rejected() {
    assert_token_rejected(|h| h.claims(json!({"sub": "sub-intruder", "iat": NOW + 3600}))).await;
}

#[tokio::test]
async fn a_token_without_expiry_is_rejected() {
    assert_token_rejected(|h| h.claims(json!({"sub": "sub-intruder", "exp": null}))).await;
}

#[tokio::test]
async fn a_bad_signature_is_rejected() {
    assert_token_rejected(|h| h.set(|t| t.signer = Signer::Other)).await;
}

#[tokio::test]
async fn algorithm_none_is_rejected() {
    assert_token_rejected(|h| h.set(|t| t.signer = Signer::NoneAlg)).await;
}

#[tokio::test]
async fn an_hmac_token_keyed_with_the_public_key_is_rejected() {
    assert_token_rejected(|h| h.set(|t| t.signer = Signer::HmacWithPublicKey)).await;
}

#[tokio::test]
async fn a_token_naming_an_unknown_key_is_rejected() {
    assert_token_rejected(|h| h.set(|t| t.kid = "k-unknown")).await;
}

#[tokio::test]
async fn the_token_clock_is_the_servers_clock() {
    let h = harness(Opts::default()).await;
    // valid when issued, over by the time the Server's clock has moved on
    h.claims(json!({"exp": NOW + 100}));
    let login = h.begin(None).await;
    h.clock.advance(std::time::Duration::from_secs(500));
    let r = h.finish(&login).await;
    assert_sent_to_web_ui(&h, r, "oidc_token_invalid").await;
}

#[tokio::test]
async fn an_audience_list_with_the_matching_authorized_party_is_accepted() {
    let h = harness(Opts::default()).await;
    h.claims(json!({"aud": [CLIENT_ID, "x"], "azp": CLIENT_ID}));
    assert_eq!(h.sign_in().await.status(), 200);
}

#[tokio::test]
async fn the_subject_maps_to_an_existing_user() {
    let h = harness(Opts::default()).await;
    h.claims(json!({"sub": "alice"}));
    let r = h.sign_in().await;
    let me: Value = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", pair_of(&session_cookie(&r).unwrap()))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["username"], "alice");
}

#[tokio::test]
async fn a_configured_claim_names_the_user() {
    let h = harness(Opts {
        claim: "preferred_username",
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": "9f3c-opaque", "preferred_username": "alice"}));
    let r = h.sign_in().await;
    assert_eq!(r.status(), 200);
    let me: Value = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", pair_of(&session_cookie(&r).unwrap()))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["username"], "alice");
    // a token without the claim names nobody
    h.claims(json!({"sub": "9f3c-opaque", "preferred_username": null}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn an_email_claim_must_be_verified() {
    let h = harness(Opts {
        claim: "email",
        auto_create: true,
        ..Opts::default()
    })
    .await;
    h.claims(json!({"email": "mallory@example.test", "email_verified": false}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
    assert!(!h.users().await.contains("mallory"));
    h.claims(json!({"email": "bob@example.test", "email_verified": true}));
    assert_eq!(h.sign_in().await.status(), 200);
    assert!(h.users().await.contains("bob@example.test"));
}

#[tokio::test]
async fn an_unknown_user_is_refused_unless_auto_creation_is_on() {
    let h = harness(Opts::default()).await;
    h.claims(json!({"sub": "sub-newcomer"}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;

    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": "sub-newcomer"}));
    let r = h.sign_in().await;
    assert_eq!(r.status(), 200);
    let me: Value = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", pair_of(&session_cookie(&r).unwrap()))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        me,
        json!({"username": "sub-newcomer", "is_admin": false, "guest": false, "sign_in": "session"})
    );
    assert!(h.users().await.contains("sub-newcomer"));
}

#[tokio::test]
async fn a_disabled_user_is_refused() {
    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": "dormant"}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn a_token_mapping_to_admin_is_refused() {
    let h = harness(Opts::default()).await;
    h.claims(json!({"sub": "admin"}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn an_invalid_name_is_not_auto_created() {
    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": " padded "}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn oidc_users_are_subject_to_their_access_rules() {
    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    let paths_of = |cookie: String| {
        let h = &h;
        async move {
            let r = h
                .http
                .post(h.url("/api/v1/search"))
                .header("cookie", cookie)
                .header(CSRF, "1")
                .json(&json!({"query": "bin"}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let body: Value = r.json().await.unwrap();
            body["hits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["path"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        }
    };
    let alice = pair_of(&session_cookie(&h.sign_in().await).unwrap());
    assert_eq!(paths_of(alice.clone()).await, ["/r/pub/a.bin"]);

    // an auto-created User has no rules, so sees nothing
    h.claims(json!({"sub": "sub-newcomer"}));
    let newcomer = pair_of(&session_cookie(&h.sign_in().await).unwrap());
    assert!(paths_of(newcomer).await.is_empty());

    // disabling the User ends their OIDC session
    let r = h
        .http
        .patch(h.url("/api/v1/users/alice"))
        .bearer_auth(&h.admin)
        .json(&json!({"disabled": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", alice)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_public_client_sends_its_id_and_no_secret() {
    let h = harness(Opts {
        secret: None,
        ..Opts::default()
    })
    .await;
    assert_eq!(h.sign_in().await.status(), 200);
    let (auth, form) = h
        .stub
        .state
        .last_token_request
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    assert_eq!(auth, None);
    assert_eq!(form["client_id"], CLIENT_ID);
    assert!(!form.contains_key("client_secret"));
}

#[tokio::test]
async fn the_client_secret_and_tokens_never_reach_the_log() {
    let h = harness(Opts::default()).await;
    let ok = h.sign_in().await;
    assert_eq!(ok.status(), 200);
    h.set(|t| t.signer = Signer::Other);
    let bad = h.sign_in().await;
    assert_eq!(bad.status(), 303);
    let (_, form) = h
        .stub
        .state
        .last_token_request
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    let log = h.log.lines().join("\n");
    assert!(log.contains("OIDC sign-in refused"), "{log}");
    assert!(!log.contains(SECRET), "{log}");
    assert!(!log.contains(&form["code"]), "{log}");
    assert!(!log.contains(&form["code_verifier"]), "{log}");
    assert!(!log.contains("eyJ"), "no token in the log: {log}");
}

#[tokio::test]
async fn oidc_sign_ins_are_audited_without_codes_secrets_or_tokens() {
    let h = harness(Opts::default()).await;
    assert_eq!(h.sign_in().await.status(), 200);
    h.set(|t| t.signer = Signer::Other);
    assert_eq!(h.sign_in().await.status(), 303);
    let (_, form) = h
        .stub
        .state
        .last_token_request
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    let records = h.audit.lock().unwrap().clone();
    let sign_ins: Vec<_> = records.iter().filter(|r| r.target == "oidc").collect();
    assert_eq!(sign_ins.len(), 2, "{records:?}");
    assert_eq!(
        (sign_ins[0].actor.as_str(), sign_ins[0].target.as_str()),
        ("alice", "oidc")
    );
    assert_eq!(sign_ins[0].outcome, locate64_server::Outcome::Success);
    assert!(sign_ins[0].client_ip.is_some());
    assert_eq!(sign_ins[1].outcome, locate64_server::Outcome::Failure);
    assert!(sign_ins[1].detail.is_some());
    let text: String = records
        .iter()
        .map(|r| format!("{}\n{r:?}\n", r.to_json_line()))
        .collect();
    assert!(!text.contains(SECRET), "{text}");
    assert!(!text.contains(&form["code"]), "{text}");
    assert!(!text.contains(&form["code_verifier"]), "{text}");
    assert!(!text.contains("eyJ"), "no token in the audit: {text}");
}

#[tokio::test]
async fn an_auto_created_oidc_user_is_audited_once_and_a_refused_name_is_the_actor() {
    use locate64_server::{ActorKind, Outcome};
    let h = harness(Opts {
        auto_create: true,
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": "sub-newcomer"}));
    assert_eq!(h.sign_in().await.status(), 200);
    assert_eq!(h.sign_in().await.status(), 200);
    let created: Vec<_> = h
        .audit
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.action == "user.create")
        .cloned()
        .collect();
    assert_eq!(created.len(), 1, "{created:?}");
    assert_eq!(created[0].actor_kind, ActorKind::Oidc);
    assert_eq!(created[0].target, "sub-newcomer");
    assert!(created[0].client_ip.is_some());

    // a name the provider proved but the Server refuses is the actor
    h.claims(json!({"sub": "admin"}));
    assert_eq!(h.sign_in().await.status(), 303);
    let records = h.audit.lock().unwrap().clone();
    let last = records.last().unwrap();
    assert_eq!(last.outcome, Outcome::Failure);
    assert_eq!(
        (last.actor_kind, last.actor.as_str()),
        (ActorKind::Attempted, "admin")
    );
}

#[tokio::test]
async fn forged_state_and_provider_outages_are_not_audited() {
    let h = harness(Opts::default()).await;
    let before = h.audit.lock().unwrap().len();
    let r = h
        .http
        .get(h.url("/api/v1/oidc/callback?state=bogus&code=x"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(h.audit.lock().unwrap().len(), before);
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("OIDC sign-in refused"))
    );
}

#[tokio::test]
async fn a_provider_that_refuses_the_code_or_sends_no_id_token_is_audited() {
    use locate64_server::{ActorKind, Outcome};
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    // the token endpoint answers 400 invalid_grant
    h.stub.state.granted.lock().unwrap().clear();
    assert_eq!(h.finish(&login).await.status(), 303);
    let login = h.begin(None).await;
    h.stub
        .state
        .token_without_id_token
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(h.finish(&login).await.status(), 303);

    let failures: Vec<_> = h
        .audit
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.target == "oidc")
        .cloned()
        .collect();
    assert_eq!(failures.len(), 2, "{failures:?}");
    for f in &failures {
        assert_eq!(
            (f.outcome, f.actor_kind),
            (Outcome::Failure, ActorKind::Anonymous)
        );
        assert!(f.client_ip.is_some());
    }
    assert!(failures[0].detail.as_deref().unwrap().contains("400"));
    assert!(
        failures[1]
            .detail
            .as_deref()
            .unwrap()
            .contains("no ID token")
    );
}

#[tokio::test]
async fn an_unreachable_provider_is_not_audited() {
    let h = harness(Opts::default()).await;
    let before = h.audit.lock().unwrap().len();
    h.stub
        .state
        .discovery_down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let r = h
        .http
        .get(h.url("/api/v1/oidc/login"))
        .header("x-forwarded-for", "198.51.100.1")
        .send()
        .await
        .unwrap();
    assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
    assert_eq!(h.audit.lock().unwrap().len(), before);
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("OIDC sign-in refused"))
    );
}

#[tokio::test]
async fn an_unreachable_provider_is_a_bad_gateway() {
    let h = harness(Opts::default()).await;
    // a second Server whose issuer nobody listens on
    let state = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions {
        oidc: Some(OidcSettings {
            issuer: "http://127.0.0.1:1/realm".into(),
            client_id: CLIENT_ID.into(),
            external_url: Some("https://files.example.test".into()),
            ..OidcSettings::default()
        }),
        ..ServerOptions::new(state.path().to_path_buf(), Seed::default())
    })
    .await
    .unwrap();
    let r = h
        .http
        .get(format!("http://{}/api/v1/oidc/login", server.addr()))
        .send()
        .await
        .unwrap();
    assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
}

#[tokio::test]
async fn without_oidc_configured_the_routes_do_not_exist() {
    let state = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions::new(
        state.path().to_path_buf(),
        Seed::default(),
    ))
    .await
    .unwrap();
    let http = reqwest::Client::new();
    for path in ["/api/v1/oidc/login", "/api/v1/oidc/callback"] {
        let r = http
            .get(format!("http://{}{path}", server.addr()))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "{path}");
    }
}

/// What the web UI's sign-out answers: the status and the JSON body (`Null` for 204).
async fn sign_out(h: &Harness, cookie: &str) -> (u16, Value, reqwest::header::HeaderMap) {
    let r = h
        .http
        .delete(h.url("/api/v1/session"))
        .header("cookie", cookie)
        .header(CSRF, "1")
        .send()
        .await
        .unwrap();
    let status = r.status().as_u16();
    let headers = r.headers().clone();
    let body = r.bytes().await.unwrap();
    let json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, json, headers)
}

async fn session_is_gone(h: &Harness, cookie: &str) -> bool {
    h.http
        .get(h.url("/api/v1/user"))
        .header("cookie", cookie)
        .send()
        .await
        .unwrap()
        .status()
        == 401
}

fn announce_end_session(h: &Harness, endpoint: Value) {
    h.stub
        .state
        .discovery_patch
        .lock()
        .unwrap()
        .insert("end_session_endpoint".into(), endpoint);
}

/// A browser OIDC sign-in; the session cookie pair.
async fn oidc_cookie(h: &Harness) -> String {
    let r = h.sign_in().await;
    assert_eq!(r.status(), 200);
    pair_of(&session_cookie(&r).expect("a session cookie"))
}

async fn assert_plain_sign_out(h: &Harness, cookie: &str) {
    let (status, body, headers) = sign_out(h, cookie).await;
    assert_eq!((status, &body), (204, &Value::Null));
    assert!(
        headers["set-cookie"].to_str().unwrap().contains("Max-Age=0"),
        "{headers:?}"
    );
    assert!(session_is_gone(h, cookie).await);
}

#[tokio::test]
async fn signing_out_of_an_oidc_session_offers_the_providers_end_session_url() {
    let h = harness(Opts::default()).await;
    announce_end_session(&h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let cookie = oidc_cookie(&h).await;
    let id_token = h.stub.state.last_id_token.lock().unwrap().clone().unwrap();

    let (status, body, headers) = sign_out(&h, &cookie).await;
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "no-store");
    assert!(
        headers["set-cookie"].to_str().unwrap().contains("Max-Age=0"),
        "the cookie is cleared: {headers:?}"
    );
    assert!(session_is_gone(&h, &cookie).await);
    let url = url::Url::parse(body["logout_url"].as_str().unwrap()).unwrap();
    assert_eq!(url.path(), "/realms/home/end-session");
    let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(q["id_token_hint"], id_token);
    assert_eq!(q["client_id"], CLIENT_ID);
    assert_eq!(q["post_logout_redirect_uri"], "https://files.example.test/?signed-out");
}

#[tokio::test]
async fn the_post_logout_address_honours_the_base_path() {
    let h = harness(Opts {
        base_path: "/files",
        ..Opts::default()
    })
    .await;
    announce_end_session(&h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let cookie = oidc_cookie(&h).await;
    let (status, body, _) = sign_out(&h, &cookie).await;
    assert_eq!(status, 200);
    let url = url::Url::parse(body["logout_url"].as_str().unwrap()).unwrap();
    let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(
        q["post_logout_redirect_uri"],
        "https://files.example.test/files/?signed-out"
    );
}

/// Signs in and out with the stub expecting `callback`; the `post_logout_redirect_uri` asked for.
async fn post_logout_uri(h: &Harness, callback: &str) -> String {
    *h.stub.state.expected_redirect.lock().unwrap() = callback.to_string();
    announce_end_session(h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let cookie = oidc_cookie(h).await;
    let (status, body, _) = sign_out(h, &cookie).await;
    assert_eq!(status, 200);
    let url = url::Url::parse(body["logout_url"].as_str().unwrap()).unwrap();
    url.query_pairs()
        .find(|(k, _)| k == "post_logout_redirect_uri")
        .unwrap()
        .1
        .into_owned()
}

#[tokio::test]
async fn the_post_logout_address_is_below_the_public_url_whatever_the_base_path() {
    let h = harness(Opts {
        base_path: "/app",
        public_url: Some("https://example.test/files"),
        ..Opts::default()
    })
    .await;
    let uri = post_logout_uri(&h, "https://example.test/files/api/v1/oidc/callback").await;
    assert_eq!(uri, "https://example.test/files/?signed-out");
}

#[tokio::test]
async fn with_a_public_url_and_a_redirect_url_the_callback_is_the_redirect_url_and_the_post_logout_the_public_url() {
    let callback = "https://sso.example.test/app/api/v1/oidc/callback";
    let h = harness(Opts {
        public_url: Some("https://example.test/files"),
        redirect_url: Some(callback),
        ..Opts::default()
    })
    .await;
    let uri = post_logout_uri(&h, callback).await;
    assert_eq!(uri, "https://example.test/files/?signed-out");
}

#[tokio::test]
async fn without_a_public_url_the_post_logout_address_is_the_requests() {
    let h = harness(Opts {
        external_url: false,
        base_path: "/files",
        ..Opts::default()
    })
    .await;
    let callback = format!("{}/files/api/v1/oidc/callback", h.base);
    let uri = post_logout_uri(&h, &callback).await;
    assert_eq!(uri, format!("{}/files/?signed-out", h.base));
}

#[tokio::test]
async fn with_only_a_redirect_url_the_post_logout_address_is_its_root() {
    let callback = "https://sso.example.test/app/api/v1/oidc/callback";
    let h = harness(Opts {
        external_url: false,
        redirect_url: Some(callback),
        ..Opts::default()
    })
    .await;
    let uri = post_logout_uri(&h, callback).await;
    assert_eq!(uri, "https://sso.example.test/app/?signed-out");
}

#[tokio::test]
async fn without_the_setting_or_an_announced_endpoint_or_an_oidc_session_sign_out_is_204() {
    // the provider logout is switched off
    let h = harness(Opts {
        provider_logout: false,
        ..Opts::default()
    })
    .await;
    announce_end_session(&h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let cookie = oidc_cookie(&h).await;
    assert_plain_sign_out(&h, &cookie).await;

    // the provider announces no end_session_endpoint
    let h = harness(Opts::default()).await;
    let cookie = oidc_cookie(&h).await;
    assert_plain_sign_out(&h, &cookie).await;

    // a password sign-in has no ID token
    let h = harness(Opts::default()).await;
    announce_end_session(&h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let r = h
        .http
        .post(h.url("/api/v1/session"))
        .json(&json!({"username": "admin", "password": "pw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let cookie = pair_of(&session_cookie(&r).unwrap());
    assert_plain_sign_out(&h, &cookie).await;
}

#[tokio::test]
async fn an_unusable_end_session_endpoint_is_ignored_with_a_warning() {
    for bad in ["http://idp.example.test/end", "not a url", "ftp://idp.example.test/e"] {
        let h = harness(Opts::default()).await;
        announce_end_session(&h, json!(bad));
        let cookie = oidc_cookie(&h).await;
        assert_plain_sign_out(&h, &cookie).await;
        let log = h.log.lines().join("\n");
        assert!(log.contains("end_session_endpoint"), "{bad}: {log}");
    }
}

#[tokio::test]
async fn a_provider_that_is_down_at_sign_out_does_not_stop_the_local_sign_out() {
    let h = harness(Opts::default()).await;
    announce_end_session(&h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let cookie = oidc_cookie(&h).await;
    h.stub
        .state
        .discovery_down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // the cached discovery document has expired
    h.clock.advance(std::time::Duration::from_secs(3601));
    assert_plain_sign_out(&h, &cookie).await;
    let log = h.log.lines().join("\n");
    assert!(log.contains("OIDC provider logout skipped"), "{log}");
}

#[tokio::test]
async fn the_id_token_never_reaches_the_log_or_the_audit() {
    let h = harness(Opts::default()).await;
    announce_end_session(&h, json!(format!("{}/end-session", h.stub.state.issuer)));
    let cookie = oidc_cookie(&h).await;
    let id_token = h.stub.state.last_id_token.lock().unwrap().clone().unwrap();
    let (status, _, _) = sign_out(&h, &cookie).await;
    assert_eq!(status, 200);
    let log = h.log.lines().join("\n");
    assert!(!log.contains(&id_token), "{log}");
    assert!(!log.contains("eyJ"), "{log}");
    let audit: String = h
        .audit
        .lock()
        .unwrap()
        .iter()
        .map(|r| format!("{}\n{r:?}\n", r.to_json_line()))
        .collect();
    assert!(!audit.contains(&id_token), "{audit}");
    assert!(!audit.contains("eyJ"), "{audit}");
}

#[test]
fn the_provider_logout_comes_from_the_variable_or_the_seed_and_empty_is_unset() {
    let base = [
        ("LOCATE64_OIDC_ISSUER", "https://idp.example.test"),
        ("LOCATE64_OIDC_CLIENT_ID", "c"),
    ];
    let on = |file: Option<&str>, extra: &[(&str, &str)]| {
        let vars: Vec<_> = base.iter().chain(extra).copied().collect();
        resolve(file, &vars).unwrap().oidc.unwrap().provider_logout
    };
    assert!(on(None, &[]));
    assert!(!on(None, &[("LOCATE64_OIDC_PROVIDER_LOGOUT", "false")]));
    assert!(!on(Some("oidc_provider_logout = false"), &[]));
    assert!(on(
        Some("oidc_provider_logout = false"),
        &[("LOCATE64_OIDC_PROVIDER_LOGOUT", "true")]
    ));
    // an empty variable is unset (`seed::resolve` filters them), so the seed's value stands
    assert!(!on(Some("oidc_provider_logout = false"), &[("LOCATE64_OIDC_PROVIDER_LOGOUT", "")]));
    assert!(on(None, &[("LOCATE64_OIDC_PROVIDER_LOGOUT", "")]));
    // like any other OIDC setting away from its default, switching it off needs an issuer;
    // the default value alone is not stray
    assert!(resolve(None, &[("LOCATE64_OIDC_PROVIDER_LOGOUT", "false")]).is_err());
    assert!(resolve(None, &[("LOCATE64_OIDC_PROVIDER_LOGOUT", "true")]).unwrap().oidc.is_none());
}

fn resolve(
    file: Option<&str>,
    vars: &[(&str, &str)],
) -> Result<ServerOptions, locate64_server::StartError> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    ServerOptions::resolve(file, &|k| vars.get(k).cloned())
}

const ADMIN_GROUP: &str = "locate64-admins";

fn admin_opts() -> Opts {
    Opts {
        admin_group: ADMIN_GROUP,
        ..Opts::default()
    }
}

/// What the web session of a completed sign-in says about itself and
/// whether an Admin-only route answers it.
async fn session_of(h: &Harness, r: reqwest::Response) -> (Value, u16) {
    assert_eq!(r.status(), 200, "{:?}", r.headers());
    let cookie = pair_of(&session_cookie(&r).expect("a session cookie"));
    let me: Value = h
        .http
        .get(h.url("/api/v1/user"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let users = h
        .http
        .get(h.url("/api/v1/users"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16();
    (me, users)
}

#[tokio::test]
async fn a_member_of_the_admin_group_signs_in_as_the_admin_on_the_web() {
    let h = harness(admin_opts()).await;
    h.claims(json!({"sub": "provider-id-1", "groups": ["staff", ADMIN_GROUP]}));
    let r = h.sign_in().await;
    let (me, users) = session_of(&h, r).await;
    assert_eq!(me["username"], "admin");
    assert_eq!(me["is_admin"], true);
    assert_eq!(users, 200);
}

#[tokio::test]
async fn the_user_endpoint_names_the_provider_account_of_an_admin_group_session() {
    let h = harness(admin_opts()).await;
    h.claims(json!({"sub": "provider-id-1", "groups": [ADMIN_GROUP]}));
    let (me, _) = session_of(&h, h.sign_in().await).await;
    assert_eq!(me["username"], "admin");
    assert_eq!(me["oidc_account"], "alice");

    // without a preferred_username the subject stands in
    h.claims(json!({"sub": "provider-id-1", "groups": [ADMIN_GROUP], "preferred_username": null}));
    let (me, _) = session_of(&h, h.sign_in().await).await;
    assert_eq!(me["oidc_account"], "provider-id-1");
}

#[tokio::test]
async fn the_user_endpoint_has_no_provider_account_for_a_password_session_or_an_ordinary_user() {
    let h = harness(Opts {
        auto_create: true,
        ..admin_opts()
    })
    .await;
    let r = h
        .http
        .post(h.url("/api/v1/session"))
        .json(&json!({"username": "admin", "password": "pw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (me, _) = session_of(&h, r).await;
    assert_eq!(me["username"], "admin");
    assert!(me.get("oidc_account").is_none(), "{me}");

    h.claims(json!({"sub": "provider-id-2", "groups": ["staff"]}));
    let (me, _) = session_of(&h, h.sign_in().await).await;
    assert_eq!(me["username"], "provider-id-2");
    assert!(me.get("oidc_account").is_none(), "{me}");
}

#[tokio::test]
async fn a_member_of_the_admin_group_gets_an_admin_api_token_on_the_native_handoff() {
    let h = harness(admin_opts()).await;
    h.claims(json!({"sub": "provider-id-1", "groups": [ADMIN_GROUP]}));
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    let r = h.redeem_code(&seen["code"], VERIFIER).await;
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "admin");
    let token = body["token"].as_str().unwrap();
    let users = h
        .http
        .get(h.url("/api/v1/users"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(users.status(), 200);
}

#[tokio::test]
async fn without_the_admin_group_setting_a_groups_claim_changes_nothing() {
    let h = harness(Opts::default()).await;
    h.claims(json!({"sub": "alice", "groups": [ADMIN_GROUP]}));
    let (me, users) = session_of(&h, h.sign_in().await).await;
    assert_eq!(
        (me["username"].as_str(), me["is_admin"].as_bool()),
        (Some("alice"), Some(false))
    );
    assert_eq!(users, 403);
    // and a token that names nobody known is refused as before
    h.claims(json!({"sub": "provider-id-1", "groups": [ADMIN_GROUP]}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn other_groups_or_a_malformed_groups_claim_fall_back_to_the_mapping() {
    let h = harness(admin_opts()).await;
    for groups in [
        json!(["staff", "Locate64-Admins", "locate64-admins "]),
        json!(ADMIN_GROUP),
        json!({ADMIN_GROUP: true}),
        json!([1, null]),
        json!(null),
    ] {
        h.claims(json!({"sub": "alice", "groups": groups}));
        let (me, users) = session_of(&h, h.sign_in().await).await;
        assert_eq!(me["username"], "alice", "{groups}");
        assert_eq!(me["is_admin"], false, "{groups}");
        assert_eq!(users, 403, "{groups}");
    }
    // no groups claim at all
    h.claims(json!({"sub": "alice"}));
    let (me, _) = session_of(&h, h.sign_in().await).await;
    assert_eq!(me["username"], "alice");
    // a stranger without the group is still refused
    h.claims(json!({"sub": "provider-id-1", "groups": ["staff"]}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn the_name_admin_is_still_refused_with_the_group_set_and_not_a_member() {
    let h = harness(admin_opts()).await;
    h.claims(json!({"sub": "admin", "groups": ["staff"]}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn an_admin_group_sign_in_never_creates_a_user_and_skips_the_claim_lookup() {
    let h = harness(Opts {
        auto_create: true,
        claim: "preferred_username",
        ..admin_opts()
    })
    .await;
    // the claim names nobody (and would be auto-created) but the group wins
    h.claims(json!({"sub": "s", "preferred_username": "newcomer", "groups": [ADMIN_GROUP]}));
    let (me, _) = session_of(&h, h.sign_in().await).await;
    assert_eq!(me["username"], "admin");
    assert!(!h.users().await.contains("newcomer"));
}

#[tokio::test]
async fn the_admin_group_sign_in_is_audited_and_logged_with_group_and_subject() {
    let h = harness(admin_opts()).await;
    h.claims(
        json!({"sub": "provider-id-1", "preferred_username": "boss", "groups": [ADMIN_GROUP]}),
    );
    let r = h.sign_in().await;
    assert_eq!(r.status(), 200);
    let records = h.audit.lock().unwrap().clone();
    let record = records
        .iter()
        .find(|r| r.target == "oidc" && r.action == "sign_in")
        .expect("a sign-in record");
    assert_eq!(record.actor.as_str(), "admin");
    assert_eq!(record.outcome, locate64_server::Outcome::Success);
    let detail = record.detail.clone().unwrap();
    for needle in ["Admin", ADMIN_GROUP, "provider-id-1", "boss"] {
        assert!(detail.contains(needle), "{needle} in {detail}");
    }
    let log = h.log.lines().join("\n");
    let line = log
        .lines()
        .find(|l| l.contains("Sign-in") && l.contains(ADMIN_GROUP))
        .unwrap_or_else(|| panic!("a log line naming the group: {log}"));
    assert!(
        line.contains("Admin") && line.contains("provider-id-1") && line.contains("boss"),
        "{line}"
    );
    let text: String = records
        .iter()
        .map(|r| format!("{}\n", r.to_json_line()))
        .collect();
    for secret in [SECRET, "eyJ"] {
        assert!(!text.contains(secret) && !log.contains(secret));
    }
}

#[tokio::test]
async fn while_the_admin_has_no_password_the_admin_group_is_refused_on_the_web() {
    let h = harness(Opts {
        setup_pending: true,
        ..admin_opts()
    })
    .await;
    h.claims(json!({"sub": "provider-id-1", "groups": [ADMIN_GROUP]}));
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_setup_required").await;
    let records = h.audit.lock().unwrap().clone();
    let failed = records
        .iter()
        .find(|r| r.target == "oidc" && r.outcome == locate64_server::Outcome::Failure)
        .expect("an audited refusal");
    assert!(failed.detail.clone().unwrap().contains("setup"));
    assert!(h.log.lines().join("\n").contains("finish the setup first"));
}

#[tokio::test]
async fn while_the_admin_has_no_password_the_admin_group_gets_no_native_token() {
    let h = harness(Opts {
        setup_pending: true,
        ..admin_opts()
    })
    .await;
    h.claims(json!({"sub": "provider-id-1", "groups": [ADMIN_GROUP]}));
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    assert_eq!(seen["error"], "oidc_setup_required");
    assert!(!seen.contains_key("code"));
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn a_non_member_whose_name_maps_to_admin_is_refused_on_the_native_handoff() {
    let h = harness(admin_opts()).await;
    h.claims(json!({"sub": "admin", "groups": ["staff"]}));
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    assert_eq!(seen["error"], "oidc_user_not_allowed");
    assert!(!seen.contains_key("code"));
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn a_subject_with_a_newline_or_backtick_stays_on_one_log_line() {
    let h = harness(admin_opts()).await;
    h.claims(json!({
        "sub": "x`\nFAKE LINE: Admin signed in",
        "preferred_username": "y\r\nFAKE2",
        "groups": [ADMIN_GROUP]
    }));
    assert_eq!(h.sign_in().await.status(), 200);
    let lines = h.log.lines();
    let line = lines
        .iter()
        .find(|l| l.contains("Sign-in:") && l.contains(ADMIN_GROUP))
        .expect("the sign-in line");
    assert!(
        line.contains("FAKE LINE") && line.contains("FAKE2"),
        "{line}"
    );
    assert!(!lines.iter().any(|l| l.starts_with("FAKE")), "{lines:?}");
    let records = h.audit.lock().unwrap().clone();
    let record = records.iter().find(|r| r.action == "sign_in").unwrap();
    assert!(
        !record.to_json_line().contains('\n')
            || record.to_json_line().trim_end().lines().count() == 1
    );
    assert!(!record.detail.clone().unwrap().contains('\n'));
}

#[test]
fn the_admin_group_comes_from_the_variable_or_the_seed_and_empty_is_unset() {
    let base = [
        ("LOCATE64_OIDC_ISSUER", "https://idp.example.test"),
        ("LOCATE64_OIDC_CLIENT_ID", "c"),
    ];
    let group = |file: Option<&str>, extra: &[(&str, &str)]| {
        let vars: Vec<_> = base.iter().chain(extra).copied().collect();
        resolve(file, &vars).unwrap().oidc.unwrap().admin_group
    };
    assert_eq!(group(None, &[]), "");
    assert_eq!(
        group(None, &[("LOCATE64_OIDC_ADMIN_GROUP", "locate64-admins")]),
        "locate64-admins"
    );
    assert_eq!(
        group(Some("oidc_admin_group = \"from-file\""), &[]),
        "from-file"
    );
    assert_eq!(
        group(
            Some("oidc_admin_group = \"from-file\""),
            &[("LOCATE64_OIDC_ADMIN_GROUP", "from-env")]
        ),
        "from-env"
    );
    assert_eq!(group(None, &[("LOCATE64_OIDC_ADMIN_GROUP", "")]), "");
    // a group without an issuer is as stray as any other OIDC setting
    assert!(resolve(None, &[("LOCATE64_OIDC_ADMIN_GROUP", "g")]).is_err());
}

#[test]
fn oidc_is_off_unless_an_issuer_is_configured() {
    assert!(resolve(None, &[]).unwrap().oidc.is_none());
}

#[test]
fn oidc_settings_come_from_the_variables_and_the_seed_file() {
    let file = r#"
oidc_issuer = "https://idp.example.test/realm"
oidc_client_id = "from-file"
oidc_external_url = "https://files.example.test"
oidc_scopes = "openid profile"
"#;
    let options = resolve(
        Some(file),
        &[
            ("LOCATE64_OIDC_CLIENT_ID", "from-env"),
            ("LOCATE64_OIDC_CLIENT_SECRET", SECRET),
            ("LOCATE64_OIDC_USER_CLAIM", "preferred_username"),
            ("LOCATE64_OIDC_AUTO_CREATE", "true"),
        ],
    )
    .unwrap();
    let oidc = options.oidc.unwrap();
    assert_eq!(oidc.issuer, "https://idp.example.test/realm");
    assert_eq!(oidc.client_id, "from-env");
    assert_eq!(oidc.client_secret.as_deref(), Some(SECRET));
    assert_eq!(oidc.scopes, ["openid", "profile"]);
    assert_eq!(oidc.user_claim, "preferred_username");
    assert!(oidc.auto_create);
    assert!(!format!("{oidc:?}").contains(SECRET));
}

#[test]
fn incomplete_oidc_settings_are_refused_at_resolve() {
    let all = [
        ("LOCATE64_OIDC_ISSUER", "https://idp.example.test"),
        ("LOCATE64_OIDC_CLIENT_ID", "c"),
        ("LOCATE64_OIDC_EXTERNAL_URL", "https://files.example.test"),
    ];
    assert!(resolve(None, &all).is_ok());
    // each of these, missing or malformed, is an error
    for drop in ["LOCATE64_OIDC_ISSUER", "LOCATE64_OIDC_CLIENT_ID"] {
        let some: Vec<_> = all.iter().copied().filter(|(k, _)| *k != drop).collect();
        assert!(resolve(None, &some).is_err(), "without {drop}");
    }
    // without an address the callback is the Public URL's, or the request's
    let no_address: Vec<_> = all[..2].to_vec();
    assert!(resolve(None, &no_address).is_ok());
    let bad_url = [
        ("LOCATE64_OIDC_ISSUER", "ftp://idp.example.test"),
        ("LOCATE64_OIDC_CLIENT_ID", "c"),
        ("LOCATE64_OIDC_EXTERNAL_URL", "https://files.example.test"),
    ];
    assert!(resolve(None, &bad_url).is_err());
}

#[tokio::test]
async fn one_client_flooding_logins_cannot_evict_another_clients_pending_login() {
    let h = harness(Opts::default()).await;
    let victim = h.begin_as("203.0.113.7", None).await;
    let mut flood = Vec::new();
    for _ in 0..25 {
        flood.push(h.begin_as("203.0.113.99", None).await);
    }
    // the victim's login is intact
    assert_eq!(h.finish(&victim).await.status(), 200);
    // the flooder keeps its newest logins and loses its own oldest
    let r = h.finish(&flood[0]).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
    assert_eq!(h.finish(flood.last().unwrap()).await.status(), 200);
}

#[tokio::test]
async fn clients_in_one_ipv6_64_share_a_pending_budget() {
    let h = harness(Opts::default()).await;
    let first = h.begin_as("2001:db8:1:2::1", None).await;
    for i in 0..10 {
        h.begin_as(&format!("2001:db8:1:2::{:x}", 0x100 + i), None)
            .await;
    }
    let r = h.finish(&first).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

#[tokio::test]
async fn a_full_pending_store_refuses_new_logins_and_evicts_nobody() {
    let h = harness(Opts::default()).await;
    let first = h.begin_as("10.1.0.1", None).await;
    // 100 clients with 10 logins each fill the store of 1000
    for client in 0..100 {
        let more = if client == 0 { 9 } else { 10 };
        for _ in 0..more {
            h.begin_as(&format!("10.1.{client}.1"), None).await;
        }
    }
    // the earliest pending login expires in 500 s, so wait that long
    h.clock.advance(std::time::Duration::from_secs(100));
    let r = h.login_request("172.16.9.9", None).await;
    assert_login_sent_to_web_ui(&h, &r, "too_many_logins");
    // a native client keeps the JSON answer, with its Retry-After
    let r = h
        .native_login_request(&[
            ("loopback", "http://127.0.0.1:9/cb"),
            ("code_challenge", CHALLENGE),
            ("state", CLIENT_STATE),
        ])
        .await;
    assert_eq!(r.headers()["retry-after"], "500");
    assert_eq!(code_of(r).await, (429, "too_many_logins".into()));
    assert_eq!(h.finish(&first).await.status(), 200);
}

#[tokio::test]
async fn a_failed_discovery_is_remembered_for_a_few_seconds() {
    use std::sync::atomic::Ordering::SeqCst;
    let h = harness(Opts::default()).await;
    let state = &h.stub.state;
    state.discovery_down.store(true, SeqCst);
    for _ in 0..3 {
        let r = h.login_request("198.51.100.1", None).await;
        assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
    }
    assert_eq!(state.discovery_hits.load(SeqCst), 1);
    state.discovery_down.store(false, SeqCst);
    h.clock.advance(std::time::Duration::from_secs(6));
    h.begin(None).await;
    assert_eq!(state.discovery_hits.load(SeqCst), 2);
}

#[tokio::test]
async fn a_discovery_document_cannot_move_an_endpoint_off_https() {
    for field in ["token_endpoint", "jwks_uri", "authorization_endpoint"] {
        let h = harness(Opts::default()).await;
        h.stub
            .state
            .discovery_patch
            .lock()
            .unwrap()
            .insert(field.into(), json!("http://idp.example.test/x"));
        let r = h.login_request("198.51.100.1", None).await;
        assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
        assert!(h.log.lines().join("\n").contains(field));
    }
}

#[tokio::test]
async fn a_discovery_document_naming_another_issuer_is_refused() {
    let h = harness(Opts::default()).await;
    // not even a trailing slash more
    let issuer = format!("{}/", h.stub.state.issuer);
    h.stub
        .state
        .discovery_patch
        .lock()
        .unwrap()
        .insert("issuer".into(), json!(issuer));
    let r = h.login_request("198.51.100.1", None).await;
    assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
}

#[tokio::test]
async fn an_iss_with_a_trailing_slash_more_is_rejected() {
    assert_token_rejected(|h| {
        let iss = format!("{}/", h.stub.state.issuer);
        h.claims(json!({"sub": "sub-intruder", "iss": iss}))
    })
    .await;
}

#[test]
fn the_issuer_must_be_https_unless_loopback_or_allowed() {
    let vars = |issuer: &'static str, allow: Option<&'static str>| {
        let mut v = vec![
            ("LOCATE64_OIDC_ISSUER", issuer),
            ("LOCATE64_OIDC_CLIENT_ID", "c"),
            ("LOCATE64_OIDC_EXTERNAL_URL", "https://files.example.test"),
        ];
        if let Some(a) = allow {
            v.push(("LOCATE64_OIDC_ALLOW_HTTP", a));
        }
        v
    };
    assert!(resolve(None, &vars("http://idp.example.test", None)).is_err());
    assert!(resolve(None, &vars("http://idp.example.test", Some("false"))).is_err());
    assert!(resolve(None, &vars("http://idp.example.test", Some("true"))).is_ok());
    assert!(resolve(None, &vars("https://idp.example.test", None)).is_ok());
    for loopback in [
        "http://127.0.0.1:8080",
        "http://localhost/r",
        "http://[::1]:9",
    ] {
        assert!(resolve(None, &vars(loopback, None)).is_ok(), "{loopback}");
    }
}

#[tokio::test]
async fn a_provider_with_a_private_ca_works_with_the_ca_file() {
    let h = harness(Opts {
        https: Https::WithCaFile,
        ..Opts::default()
    })
    .await;
    assert_eq!(h.sign_in().await.status(), 200);
}

#[tokio::test]
async fn a_provider_with_an_untrusted_certificate_is_refused_without_the_ca_file() {
    let h = harness(Opts {
        https: Https::WithoutCaFile,
        ..Opts::default()
    })
    .await;
    let r = h.login_request("198.51.100.1", None).await;
    assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
}

#[tokio::test]
async fn an_unusable_ca_file_stops_the_server_from_starting() {
    let dir = tempfile::tempdir().unwrap();
    let not_pem = dir.path().join("empty.pem");
    std::fs::write(&not_pem, "no certificate here").unwrap();
    for file in [dir.path().join("missing.pem"), not_pem] {
        let state = tempfile::tempdir().unwrap();
        let started = Server::start(ServerOptions {
            oidc: Some(OidcSettings {
                issuer: "https://idp.example.test".into(),
                client_id: "c".into(),
                external_url: Some("https://files.example.test".into()),
                ca_file: Some(file.clone()),
                ..OidcSettings::default()
            }),
            ..ServerOptions::new(state.path().to_path_buf(), Seed::default())
        })
        .await;
        assert!(started.is_err(), "{}", file.display());
    }
}

#[test]
fn the_ca_file_setting_is_read() {
    let options = resolve(
        None,
        &[
            ("LOCATE64_OIDC_ISSUER", "https://idp.example.test"),
            ("LOCATE64_OIDC_CLIENT_ID", "c"),
            ("LOCATE64_OIDC_EXTERNAL_URL", "https://files.example.test"),
            ("LOCATE64_OIDC_CA_FILE", "/config/ca.pem"),
        ],
    )
    .unwrap();
    assert_eq!(options.oidc.unwrap().ca_file, Some("/config/ca.pem".into()));
}

#[tokio::test]
async fn a_modulus_with_a_leading_zero_byte_verifies() {
    use std::sync::atomic::Ordering::SeqCst;
    let h = harness(Opts::default()).await;
    h.stub.state.jwk_leading_zero.store(true, SeqCst);
    assert_eq!(h.sign_in().await.status(), 200);
}

#[tokio::test]
async fn openid_is_always_among_the_scopes() {
    for (configured, asked) in [
        (&["profile"][..], "openid profile"),
        (&["email", "openid"], "openid email"),
        (&[], "openid"),
    ] {
        let h = harness(Opts {
            scopes: configured,
            ..Opts::default()
        })
        .await;
        let q: HashMap<_, _> = h
            .begin(None)
            .await
            .authorize
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(q["scope"], asked);
    }
}

#[tokio::test]
async fn two_logins_in_two_tabs_both_complete() {
    let h = harness(Opts::default()).await;
    let (tab1, tab2) = (h.begin(None).await, h.begin(None).await);
    assert_ne!(
        tab1.binder.split('=').next(),
        tab2.binder.split('=').next(),
        "one cookie per state"
    );
    assert_eq!(h.finish(&tab2).await.status(), 200);
    assert_eq!(h.finish(&tab1).await.status(), 200);
}

#[tokio::test]
async fn the_binding_cookie_is_scoped_to_the_callback_and_cleared_whatever_happens() {
    let h = harness(Opts {
        base_path: "/l64",
        ..Opts::default()
    })
    .await;
    let login = h
        .http
        .get(h.url("/api/v1/oidc/login"))
        .send()
        .await
        .unwrap();
    let set = login.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(set.contains("Path=/l64/api/v1/oidc/callback;"), "{set}");
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax"),
        "{set}"
    );
    // a failed callback clears it, and so does a successful one
    let state = url::Url::parse(login.headers()["location"].to_str().unwrap())
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .to_string();
    let r = h.callback(&state, "x", None).await;
    let cleared: Vec<_> = r
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    assert!(
        cleared.iter().any(
            |c| c.starts_with(&format!("locate64_oidc_{}=;", &state[..8]))
                && c.contains("Max-Age=0")
        ),
        "{cleared:?}"
    );
    let login = h.begin(None).await;
    let ok = h.finish(&login).await;
    assert!(
        ok.headers()
            .get_all("set-cookie")
            .iter()
            .any(|c| c.to_str().unwrap().contains("Max-Age=0"))
    );
}

#[test]
fn loopback_lookalikes_are_not_loopback() {
    for issuer in [
        "http://127.0.0.1.evil.example",
        "http://localhost.",
        "http://localhost.evil.example",
        "http://127.0.0.1@evil.example",
    ] {
        let vars = [
            ("LOCATE64_OIDC_ISSUER", issuer),
            ("LOCATE64_OIDC_CLIENT_ID", "c"),
            ("LOCATE64_OIDC_EXTERNAL_URL", "https://files.example.test"),
        ];
        assert!(resolve(None, &vars).is_err(), "{issuer}");
    }
}

#[tokio::test]
async fn empty_or_all_zero_published_keys_are_ignored_without_a_panic() {
    let h = harness(Opts::default()).await;
    *h.stub.state.jwks_extra.lock().unwrap() = vec![
        json!({"kty": "RSA", "kid": "k1", "n": "", "e": "AQAB"}),
        json!({"kty": "RSA", "kid": "k1", "n": "AAAA", "e": "AAAA"}),
        json!({"kty": "RSA", "kid": "k1", "n": "AQAB", "e": ""}),
    ];
    assert_eq!(h.sign_in().await.status(), 200);
}

#[tokio::test]
async fn an_untrusted_peers_forwarded_for_does_not_split_its_pending_budget() {
    let h = harness(Opts {
        trust_proxy: false,
        ..Opts::default()
    })
    .await;
    // every login comes from the one peer, whatever it claims to be
    let first = h.begin_as("203.0.113.1", None).await;
    for i in 2..=11 {
        h.begin_as(&format!("203.0.113.{i}"), None).await;
    }
    let r = h.finish(&first).await;
    assert_refused(&h, r, 401, "oidc_state_invalid").await;
}

// ---- native client handoff (loopback redirect, API token) ----

/// RFC 7636 appendix B's pair.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const CLIENT_STATE: &str = "client-state-123";

/// A test listener on the loopback that records the query of each request
/// the "browser" is redirected to.
struct Loopback {
    url: String,
    seen: Arc<Mutex<Vec<HashMap<String, String>>>>,
}

async fn loopback_listener() -> Loopback {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let app = Router::new().route(
        "/cb",
        get(move |axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>| async move {
            sink.lock().unwrap().push(q);
            "ok"
        }),
    );
    let url = format!("http://{}/cb", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Loopback { url, seen }
}

impl Harness {
    async fn native_login_request(&self, query: &[(&str, &str)]) -> reqwest::Response {
        self.http
            .get(with_query(&self.url("/api/v1/oidc/login"), query))
            .header("x-forwarded-for", "198.51.100.1")
            .send()
            .await
            .unwrap()
    }

    async fn native_login_with(&self, loopback: &str, state: &str) -> Login {
        let r = self
            .native_login_request(&[
                ("loopback", loopback),
                ("code_challenge", CHALLENGE),
                ("state", state),
            ])
            .await;
        self.approve(r)
    }

    async fn native_login(&self, loopback: &str) -> Login {
        self.native_login_with(loopback, CLIENT_STATE).await
    }

    /// The browser's whole trip: the provider callback, then the redirect
    /// to the loopback listener. The listener's query.
    async fn native_trip(&self, listener: &Loopback, login: &Login) -> HashMap<String, String> {
        let r = self.finish(login).await;
        assert_eq!(r.status(), 303, "{:?}", r.headers());
        assert!(session_cookie(&r).is_none(), "no cookie session");
        assert_eq!(r.headers()["cache-control"], "no-store");
        let location = r.headers()["location"].to_str().unwrap().to_string();
        assert!(location.starts_with(&listener.url), "{location}");
        self.http.get(&location).send().await.unwrap();
        listener.seen.lock().unwrap().pop().unwrap()
    }

    async fn redeem(&self, body: Value) -> reqwest::Response {
        self.http
            .post(self.url("/api/v1/oidc/token"))
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn redeem_code(&self, code: &str, verifier: &str) -> reqwest::Response {
        self.redeem(json!({"code": code, "code_verifier": verifier, "token_name": "desktop"}))
            .await
    }

    fn token_records(&self) -> Vec<locate64_server::AuditRecord> {
        let records = self.audit.lock().unwrap();
        records
            .iter()
            .filter(|r| {
                r.action == "token.create" && r.actor_kind == locate64_server::ActorKind::Oidc
            })
            .cloned()
            .collect()
    }
}

#[tokio::test]
async fn a_native_client_gets_a_working_api_token_through_the_loopback() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    // the provider sees the Server's own PKCE challenge, not the client's
    let q: HashMap<_, _> = login.authorize.query_pairs().into_owned().collect();
    assert_ne!(q["code_challenge"], CHALLENGE);
    assert_ne!(q["state"], CLIENT_STATE);

    let seen = h.native_trip(&listener, &login).await;
    assert_eq!(seen["state"], CLIENT_STATE);
    assert!(!seen.contains_key("error"));

    let r = h.redeem_code(&seen["code"], VERIFIER).await;
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["username"], "alice");
    assert!(body["token_id"].is_number());
    let token = body["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("l64_"));

    let search = h
        .http
        .post(h.url("/api/v1/search"))
        .bearer_auth(&token)
        .json(&json!({"query": "bin"}))
        .send()
        .await
        .unwrap();
    assert_eq!(search.status(), 200);

    // the same audit record as the token endpoint writes, by the OIDC actor
    let records = h.token_records();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].actor.as_str(), "alice");
    assert_eq!(records[0].target, "desktop");
    assert!(records[0].client_ip.is_some());
    let text = format!("{records:?}{}", records[0].to_json_line());
    assert!(!text.contains(&token) && !text.contains(&seen["code"]));
}

#[tokio::test]
async fn a_malformed_loopback_is_refused_before_any_redirect() {
    let h = harness(Opts::default()).await;
    let too_long = format!("http://127.0.0.1:9/{}", "a".repeat(600));
    for bad in [
        "http://example.com:9/cb",
        "http://192.0.2.1:9/cb",
        "https://127.0.0.1:9/cb",
        "http://localhost:9/cb",
        "http://LOCALHOST:9/cb",
        "http://user@127.0.0.1:9/cb",
        "http://user:pw@127.0.0.1:9/cb",
        "http://127.0.0.1@evil.example:9/cb",
        "http://127.0.0.1.evil.example:9/cb",
        "http://[::ffff:127.0.0.1]:9/cb",
        "http://0.0.0.0:9/cb",
        "http://127.0.0.1/cb",
        "http://127.0.0.1:9/cb#frag",
        "http://127.0.0.1:9/c\\b",
        "http://127.0.0.1:9/c b",
        "http://127.0.0.1:9/c\tb",
        "ftp://127.0.0.1:9/cb",
        "//127.0.0.1:9/cb",
        "/cb",
        "not a url",
        "",
        &too_long,
    ] {
        let r = h
            .native_login_request(&[
                ("loopback", bad),
                ("code_challenge", CHALLENGE),
                ("state", CLIENT_STATE),
            ])
            .await;
        assert_eq!(r.status(), 400, "{bad:?}");
        assert!(r.headers().get("location").is_none(), "{bad:?}");
        assert!(r.headers().get("set-cookie").is_none(), "{bad:?}");
    }
    // the plain forms are accepted
    for good in [
        "http://127.0.0.1:9/cb",
        "http://[::1]:9/cb",
        "http://127.0.0.1:9/cb?x=1",
    ] {
        let r = h
            .native_login_request(&[
                ("loopback", good),
                ("code_challenge", CHALLENGE),
                ("state", CLIENT_STATE),
            ])
            .await;
        assert_eq!(r.status(), 303, "{good:?}");
    }
}

#[tokio::test]
async fn the_loopback_needs_a_challenge_and_state_and_excludes_return() {
    let h = harness(Opts::default()).await;
    let lb = "http://127.0.0.1:9/cb";
    let cases: Vec<Vec<(&str, &str)>> = vec![
        vec![("loopback", lb), ("state", CLIENT_STATE)],
        vec![("loopback", lb), ("code_challenge", CHALLENGE)],
        vec![
            ("loopback", lb),
            ("code_challenge", "short"),
            ("state", "s"),
        ],
        vec![
            ("loopback", lb),
            ("code_challenge", CHALLENGE),
            ("state", "s"),
            ("return", "/"),
        ],
        vec![
            ("loopback", lb),
            ("code_challenge", CHALLENGE),
            ("state", ""),
        ],
        vec![("code_challenge", CHALLENGE), ("state", "s")],
    ];
    for query in cases {
        let r = h.native_login_request(&query).await;
        assert_eq!(r.status(), 400, "{query:?}");
        assert!(r.headers().get("location").is_none(), "{query:?}");
    }
}

#[tokio::test]
async fn a_handoff_code_is_single_use() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    assert_eq!(h.redeem_code(&seen["code"], VERIFIER).await.status(), 200);
    let r = h.redeem_code(&seen["code"], VERIFIER).await;
    assert_eq!(code_of(r).await, (400, "invalid_grant".into()));
    assert_eq!(h.token_records().len(), 1);
}

#[tokio::test]
async fn a_handoff_code_expires_after_a_short_time() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    h.clock.advance(std::time::Duration::from_secs(61));
    let r = h.redeem_code(&seen["code"], VERIFIER).await;
    assert_eq!(code_of(r).await, (400, "invalid_grant".into()));
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn a_handoff_code_needs_the_matching_verifier_and_a_wrong_try_spends_it() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    for bad in [
        json!({"token_name": "d"}),
        json!({"token_name": "d", "code_verifier": "x".repeat(43)}),
        json!({"token_name": "d", "code_verifier": ""}),
        json!({"token_name": "d", "code_verifier": "short"}),
    ] {
        let login = h.native_login(&listener.url).await;
        let seen = h.native_trip(&listener, &login).await;
        let mut body = bad.clone();
        body["code"] = json!(seen["code"]);
        let r = h.redeem(body).await;
        assert!(r.status().is_client_error(), "{bad}");
        // whatever was wrong, the right verifier no longer works
        let r = h.redeem_code(&seen["code"], VERIFIER).await;
        assert_eq!(code_of(r).await, (400, "invalid_grant".into()), "{bad}");
    }
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn an_unknown_code_or_a_bad_token_name_gives_no_token() {
    let h = harness(Opts::default()).await;
    let r = h.redeem_code("nope", VERIFIER).await;
    assert_eq!(code_of(r).await, (400, "invalid_grant".into()));
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    let r = h
        .redeem(json!({"code": seen["code"], "code_verifier": VERIFIER, "token_name": "  "}))
        .await;
    assert_eq!(r.status(), 400);
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn failures_redirect_to_the_loopback_with_an_error_and_mint_nothing() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let mut seen_errors = Vec::new();

    // the provider refuses
    let login = h.native_login(&listener.url).await;
    let r = h
        .http
        .get(with_query(
            &h.url("/api/v1/oidc/callback"),
            &[("state", &login.state), ("error", "access_denied")],
        ))
        .header("cookie", &login.binder)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    assert!(session_cookie(&r).is_none());
    let location = url::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
    let q: HashMap<_, _> = location.query_pairs().into_owned().collect();
    assert_eq!(q["state"], CLIENT_STATE);
    assert!(!q.contains_key("code"));
    seen_errors.push(q["error"].clone());

    // an unknown User, a disabled one and the admin, then a bad token
    for claims in [
        json!({"sub": "stranger"}),
        json!({"sub": "dormant"}),
        json!({"sub": "admin"}),
    ] {
        h.claims(claims);
        let login = h.native_login(&listener.url).await;
        let q = h.native_trip_error(&listener, &login).await;
        assert_eq!(q["state"], CLIENT_STATE);
        assert!(!q.contains_key("code"));
        seen_errors.push(q["error"].clone());
    }
    h.claims(json!({"sub": "alice"}));
    h.set(|t| t.signer = Signer::Other);
    let login = h.native_login(&listener.url).await;
    let q = h.native_trip_error(&listener, &login).await;
    seen_errors.push(q["error"].clone());

    assert_eq!(
        seen_errors,
        [
            "oidc_denied",
            "oidc_user_not_allowed",
            "oidc_user_not_allowed",
            "oidc_user_not_allowed",
            "oidc_token_invalid"
        ]
    );
    assert!(h.token_records().is_empty());
    assert!(!h.users().await.contains("stranger"));
}

impl Harness {
    async fn native_trip_error(
        &self,
        listener: &Loopback,
        login: &Login,
    ) -> HashMap<String, String> {
        let r = self.finish(login).await;
        assert_eq!(r.status(), 303);
        assert!(session_cookie(&r).is_none());
        let location = r.headers()["location"].to_str().unwrap().to_string();
        assert!(location.starts_with(&listener.url), "{location}");
        url::Url::parse(&location)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect()
    }
}

#[tokio::test]
async fn an_abandoned_native_flow_leaves_no_token_and_no_session() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    // begun and never finished
    let _begun = h.native_login(&listener.url).await;
    // finished at the provider but never redeemed
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    h.clock.advance(std::time::Duration::from_secs(3600));
    let r = h.redeem_code(&seen["code"], VERIFIER).await;
    assert_eq!(code_of(r).await, (400, "invalid_grant".into()));
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn native_logins_share_the_pending_store_limits() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let first = h.native_login(&listener.url).await;
    for _ in 0..10 {
        h.native_login(&listener.url).await;
    }
    // the 11th from one client evicted the first, as for cookie logins
    let r = h.finish(&first).await;
    assert_eq!(code_of(r).await, (401, "oidc_state_invalid".into()));
    // and a spent state cannot be replayed
    let login = h.native_login(&listener.url).await;
    h.native_trip(&listener, &login).await;
    let r = h.finish(&login).await;
    assert_eq!(code_of(r).await, (401, "oidc_state_invalid".into()));
}

#[tokio::test]
async fn a_native_callback_from_another_browser_is_refused_without_a_redirect() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let r = h.callback(&login.state, &login.code, None).await;
    assert_eq!(code_of(r).await, (401, "oidc_state_invalid".into()));
}

#[tokio::test]
async fn without_oidc_configured_the_native_routes_do_not_exist() {
    let state = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions::new(
        state.path().to_path_buf(),
        Seed::default(),
    ))
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let r = http
        .get(with_query(
            &format!("{base}/api/v1/oidc/login"),
            &[
                ("loopback", "http://127.0.0.1:9/cb"),
                ("code_challenge", CHALLENGE),
                ("state", "s"),
            ],
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let r = http
        .post(format!("{base}/api/v1/oidc/token"))
        .json(&json!({"code": "c", "code_verifier": VERIFIER, "token_name": "t"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn a_user_disabled_between_the_callback_and_the_redeem_gets_no_token() {
    let h = harness(Opts::default()).await;
    let listener = loopback_listener().await;
    let login = h.native_login(&listener.url).await;
    let seen = h.native_trip(&listener, &login).await;
    let r = h
        .http
        .patch(h.url("/api/v1/users/alice"))
        .bearer_auth(&h.admin)
        .json(&json!({"disabled": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = h.redeem_code(&seen["code"], VERIFIER).await;
    assert_eq!(code_of(r).await, (400, "invalid_grant".into()));
    assert!(h.token_records().is_empty());
}

#[tokio::test]
async fn with_debug_an_oidc_sign_in_logs_the_user_and_the_method_and_no_secret() {
    let h = harness(Opts::default()).await;
    let login = h.begin(None).await;
    let r = h.finish(&login).await;
    assert_eq!(r.status(), 200);
    let session = session_cookie(&r).expect("a session cookie");
    let session_secret = pair_of(&session).split_once('=').unwrap().1.to_string();

    let line = h.log.line_containing("`alice` signed in").await;
    assert!(line.contains("OIDC"), "{line}");
    let lines = h.log.lines();
    for secret in [SECRET, &session_secret, &login.code, &login.state] {
        assert!(
            !lines.iter().any(|l| l.contains(secret)),
            "`{secret}` in {lines:#?}"
        );
    }
}

#[tokio::test]
async fn the_callback_is_the_public_url_when_set_and_the_explicit_redirect_still_wins() {
    let h = harness(Opts::default()).await;
    // no Public URL: the old external URL (with the base path) as before
    let q =
        |l: &Login| -> HashMap<String, String> { l.authorize.query_pairs().into_owned().collect() };
    assert_eq!(
        q(&h.begin(None).await)["redirect_uri"],
        "https://files.example.test/api/v1/oidc/callback"
    );
    let put = h
        .http
        .put(h.url("/api/v1/admin/settings/public-url"))
        .bearer_auth(&h.admin)
        .json(&json!({"public_url": "https://proxy.example.test/files/"}))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);
    assert_eq!(
        q(&h.begin(None).await)["redirect_uri"],
        "https://proxy.example.test/files/api/v1/oidc/callback"
    );
}

#[tokio::test]
async fn the_callback_built_from_the_request_is_https_through_the_tunnel_port() {
    let h = harness(Opts {
        tunnel: true,
        trust_proxy: false,
        ..Opts::default()
    })
    .await;
    let redirect_uri = |base: String| {
        let http = h.http.clone();
        async move {
            let r = http
                .get(format!("{base}/api/v1/oidc/login"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 303);
            let url = url::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
            url.query_pairs()
                .find(|(k, _)| k == "redirect_uri")
                .unwrap()
                .1
                .into_owned()
        }
    };
    let tunnel = redirect_uri(h.tunnel_base.clone().unwrap()).await;
    assert!(tunnel.starts_with("https://127.0.0.1:"), "{tunnel}");
    let normal = redirect_uri(h.base.clone()).await;
    assert!(normal.starts_with("http://127.0.0.1:"), "{normal}");
}

#[tokio::test]
async fn a_failed_browser_sign_in_redirects_below_the_base_path_and_is_still_logged_and_audited() {
    let h = harness(Opts {
        base_path: "/l64",
        ..Opts::default()
    })
    .await;
    h.claims(json!({"sub": "sub-newcomer"}));
    let before = h.audit.lock().unwrap().len();
    let r = h.sign_in().await;
    assert_sent_to_web_ui(&h, r, "oidc_user_not_allowed").await;
    assert_eq!(h.audit.lock().unwrap().len(), before + 1);
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("OIDC sign-in refused"))
    );
}

#[tokio::test]
async fn a_login_failing_before_the_provider_goes_back_to_the_web_ui_below_the_base_path() {
    let h = harness(Opts {
        base_path: "/l64",
        ..Opts::default()
    })
    .await;
    h.stub
        .state
        .discovery_down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let r = h.login_request("198.51.100.1", None).await;
    assert_login_sent_to_web_ui(&h, &r, "oidc_provider_error");
}

#[tokio::test]
async fn a_native_login_failing_discovery_keeps_its_json_answer() {
    let h = harness(Opts::default()).await;
    h.stub
        .state
        .discovery_down
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let r = h
        .native_login_request(&[
            ("loopback", "http://127.0.0.1:9/cb"),
            ("code_challenge", CHALLENGE),
            ("state", CLIENT_STATE),
        ])
        .await;
    assert_eq!(code_of(r).await, (502, "oidc_provider_error".into()));
}
