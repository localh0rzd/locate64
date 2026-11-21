//! OIDC sign-in against a stub provider running inside the test: discovery,
//! JWKS, authorization (simulated by the test acting as the browser) and
//! token endpoints. The provider's RSA keys are fixed PKCS#1 DER test fixtures (base64).
#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;

mod support;

use axum::extract::{Form, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use locate64_server::{
    Clock, Effect, ManualClock, OidcSettings, Permission, Seed, SeedDatabase, SeedRule, SeedUser,
    Server, ServerOptions,
};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use support::CSRF;

const NOW: u64 = 1_800_000_000;
const CLIENT_ID: &str = "locate64-web";
const SECRET: &str = "s3cret-value";
const REDIRECT: &str = "https://files.example.test/api/v1/oidc/callback";
const KEY_A: &str = "MIIEowIBAAKCAQEAvI2ObXbvh592qykMZALALmLHHWap1yUlxrpv3fZPAEFmEWkwsRc/euv89Jv+08Hucqq2Nhu0NBXqIieKmXxbfry0tcql6ASsDK30+iEizgE8IfFp8c2Q6Ws7k6Nt6thalswN+rHTBeRwhiDn0N39isSvRbb8t2rq+XHY8w1grMMbn6rRCR6qf6+qiHfvotbFDf2D2qsFA9Tt72u/svNdid/kybCEKlsuPQ28Pk43RpGt7BrLslq05cs0SssfuYk4CLsNvn7pRh/l8uDJQd01WnoMUoUn8EK2oJqxezBpaOwWWe4Ae4Nx3MB2QZHRzTXpG/swJicO/dPztluiVeQGiwIDAQABAoIBAB5ICP2Oh4XQooZ24ge2eLaFDvUAqw/OO6S7W2zvz5yQZDvb7hcledXxdsoIEDhiTGZmVpDBCUNWLlMhkOej1QPj0Dfj8u9yFKQ3/ysj+DV9IEhT6k+2/moRBTE++CT/wyi1s8cKblljaH46Dvt4iMK+YhHAWLzSSH4a08dRDjDLIZ644nj/b8YNUDHPi7hr1fKzFCEYak7zz13NWfThR/lZhbPe/CdJ4PG9rNLCUwtVFApTugOeuVdUk1HQ1VC0xnzSD2e0Rklv1bHqwUGEG8O5HGES19oiHp9WN+uSm85MNJkTJjHTnZjZ6/rCLAjpGU/fhS74SOQw73hp9nViVkECgYEA3fui3z83wjjl+urby8D8DdcpaIM8we44KHTDGdsMdlBzipEK8dkO+579jyX7Wwli7lQwEax56ZwZBdr/FaztxvvTsx4XBzobVNY9fzL3+kqbKE9xSw5rg/NAtPQSL511leL9QLGGHTXa28+weMI9mMrt0VceCBJyahlcjDFY4EECgYEA2XJ3JJbjLeqmyPw4HdW2QVE+Byx+/5WL8taRnK4ldvKfyAporNWzh+oA8+GyCRxIglr3R+/t4XDAi1kMLdCToRsHrF9mLTPuspPoxVbN+sLT38NjKiK0rYpA9MtSeD/hA2UOqNQ633ZO0KfZOqVIJLTu6K2KKM0vQTAogcxtc8sCgYEA2wlAph7ACzKPo6544S10yMdlQY41tno0CZ9lIC8ntdselz0VWpy+jwRL2CM3SZYSe26w28+foCZ5/nAgQagYG79DHjvzpxrr+yNHHSsSy3MwdG8nMFNzPYkacTNgeoFZlGOdV2eUGWCZq0ndLNslYo3iai0XIgnpwc1yp5bNxsECgYBHkH2XxDUWipDDuwa5AvoNuzA/6iwN7+j0Thv0Rfg8kpN1ob9biqWgiKoxmckfaHiQtmGGAnf250XnVrJEbc34is3WtDsLi3j2uukz8WKvMenLTiHX3z45kzPXnQcSXmuu01akx9xsaSJ9V5CN1ZHNyuKKH3tF/Gmd+byLI32uSwKBgD7EDt2LHyXpQofmBUzpBMqvXhMiVfn12JECV9Xfy5/wvJKCCJZ7n0jpQ2+sBLB7PGbAiOnWSq84bT/Dqio4iwVvJJAAMAQMFdnOQbndeqe0SLSE0z6OQCahJd0d6YNjwPlMjzhu/Gq9sH72n1ueDPqyhzdjOolC/Uhje1EDHjOx";
const KEY_B: &str = "MIIEpAIBAAKCAQEA6rYG40GCFjBIf6p7DCqgyuNYAqeyLxwHBxKSEEJjwWgk/ICj9WceeSjVZs86NK+GNQ/mAkTfhtx+sC34XqcveitsjH+SQIS5CQxMIymEe1oAUzRnSYATPNhi/WPuCaCd6esUi4InhB7hMZ9JbI5S7AcclfwcF3iLb1ujT3ZcD7EEX3D/9UPCixPMG5Rr72YLUinvf7BH8eCYe07Uj2iI8Pp+VeMi8QX1/or6G3ms9gkZf8D9ApxBjyLtgtKtHIiNQiUtEY7WwikliL7ef+SvlAYBfkTM5izzzeu42gOAa6b7TJY23gbP8hsCBpPjfccCLjogxDbksVijsmQi3PEYoQIDAQABAoIBAArBkoV74S2p4wqpugeb1QBTRJtjisKGrOpFrzisSDTK9GX3cbwbcI2yIbx7SvIy6Io6OyrXs+wy4uHpS2hwDjiRsKDsMDxBcNbhr8QNQSdjf6AQhtq7EjafvoKY/6XEjPQVPDzr9ypifWS4JWXijFmJdmWHtxRax34QE6b+uDeWSVHDiShgNhp8AtkZMSjiQOX500GIzQtW/OR1M5agmnoimlA6jatI5zcT7/kY/Dx1uEGcJNkAZ3Ou5fcMOjdrPqxpfIhQ7qumKoO+4LA2VUTC1lxttSmQ/xRyCNZ7wH7X8yCBfJtbJ/h1iGvUbspFEPFm4eBa6cbU3o/LVev83wkCgYEA+d68yIiknZfaEq5Zt1jx/T8R7OWoTPoCk0eItPMTriAIPUbt+sN6c9yDrqyzt5UMX7I2rmE+sp/5UYVklv/lmTQlSiqXEa1hforwtNFmiQSqslzdFXvF8bY/8Krdocp9LfPVlDg7bVgWmzgPkUVlEoQHGBD7iGsB28iL3LDm0qkCgYEA8HgWBcJ8/Lj/oMMtXXU6kfs1T+RdMJTMHH99HRmf82BPEknAOPkLDjYslOpBAJTj0Wri7P01alwkBjjCm9ZBSN+2cA0KPwcXhvMeAQQEHRG9V9LHRUJkI+eb0YQh9g/LpjSHDD+4ti2Cd6Gpl3gT7QD/IfPpvrl2BNVoQPHqSTkCgYEAu1uVqLQ04uo7HWjYYs9x3BePpFdsBBQvHCo2SqA9sIHaS8BEr5Ql3HyLzM04kL5VIehqcgT+00d61fK0wzir+12LXHpk/l9ITG94H80oGjOCnu1c5UAC48RpW1dzil5f0LYV/ubPQKUdhlPZ8G7dY63V9+i8AsViBl/w55FJ8skCgYEA6bt/hGevfyH+bm9n5+BrZrtq7VXF8tOetdCBdsiSfUhOczM2YOpJAa5MlQ5A0mTmL4aaPco8oj4fUeDX4AtYd5HjTXSPUgX9q1EiB9C0guDcTsH0qPBIT9Hu1a5+KCLgSpPh9Fj3nDQODWQYaL7xdzuxwXnI6HZyLW6VIBNEK5kCgYAPbuwAUXBktmEylzFzgH0FVDtJ7W5QMt3W3aAn9qzgugqzTDKD/+ay1mHbGH5p+0pU9eT5kErSY+Bkd3B1yIJ/zlpiWKGB8aZGSWLdPgIAu8lYtsZuSBSIkVjxB1Y2EoP7CP+3YxPqMFF6LnZXlGJMC131Nm5ANGw2OZFR7D9Rxw==";

fn with_query(url: &str, pairs: &[(&str, &str)]) -> String {
    let mut url = url::Url::parse(url).unwrap();
    url.query_pairs_mut().extend_pairs(pairs);
    url.to_string()
}

fn key_pair(der_base64: &str) -> RsaKeyPair {
    RsaKeyPair::from_der(&STANDARD.decode(der_base64).unwrap()).unwrap()
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// How the stub signs the next ID token.
#[derive(Clone, Copy, PartialEq)]
enum Signer {
    /// The key published in the JWKS.
    Published,
    /// Another RSA key, claiming the published key's `kid`.
    Other,
    /// `alg: none`, no signature.
    NoneAlg,
    /// HS256, keyed with the published public key's modulus.
    HmacWithPublicKey,
}

struct Tweak {
    /// Claims that replace or (when `null`) remove the defaults.
    claims: Map<String, Value>,
    signer: Signer,
    kid: &'static str,
}

struct Granted {
    nonce: String,
    challenge: String,
}

type TokenRequest = (Option<String>, HashMap<String, String>);

struct StubState {
    clock: Arc<ManualClock>,
    issuer: String,
    expected_redirect: String,
    client_secret: Option<&'static str>,
    published: RsaKeyPair,
    other: RsaKeyPair,
    granted: Mutex<HashMap<String, Granted>>,
    tweak: Mutex<Tweak>,
    /// Replaces or (when `null`) removes discovery document fields.
    discovery_patch: Mutex<Map<String, Value>>,
    discovery_down: std::sync::atomic::AtomicBool,
    /// The token endpoint answers 200 with no `id_token`.
    token_without_id_token: std::sync::atomic::AtomicBool,
    discovery_hits: std::sync::atomic::AtomicUsize,
    /// Publishes the modulus with a leading zero byte, as some do.
    jwk_leading_zero: std::sync::atomic::AtomicBool,
    /// Further keys published before the real one, under the same `kid`.
    jwks_extra: Mutex<Vec<Value>>,
    /// The latest token request's `Authorization` header and form.
    last_token_request: Mutex<Option<TokenRequest>>,
}

struct Stub {
    state: Arc<StubState>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl StubState {
    fn mint(&self, granted: &Granted) -> String {
        let tweak = self.tweak.lock().unwrap();
        let mut claims = json!({
            "iss": self.issuer,
            "sub": "alice",
            "aud": CLIENT_ID,
            "exp": self.clock.now() + 300,
            "iat": self.clock.now(),
            "nonce": granted.nonce,
            "preferred_username": "alice",
            "email": "alice@example.test",
            "email_verified": true,
        });
        for (name, value) in &tweak.claims {
            if value.is_null() {
                claims.as_object_mut().unwrap().remove(name);
            } else {
                claims[name] = value.clone();
            }
        }
        let alg = match tweak.signer {
            Signer::NoneAlg => "none",
            Signer::HmacWithPublicKey => "HS256",
            _ => "RS256",
        };
        let header = json!({"alg": alg, "typ": "JWT", "kid": tweak.kid});
        let signing_input = format!(
            "{}.{}",
            b64(header.to_string().as_bytes()),
            b64(claims.to_string().as_bytes())
        );
        let signature = match tweak.signer {
            Signer::NoneAlg => Vec::new(),
            Signer::HmacWithPublicKey => {
                let parts: ring::rsa::PublicKeyComponents<Vec<u8>> = self.published.public().into();
                let modulus = parts.n;
                let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &modulus);
                ring::hmac::sign(&key, signing_input.as_bytes())
                    .as_ref()
                    .to_vec()
            }
            signer => {
                let pair = if signer == Signer::Other {
                    &self.other
                } else {
                    &self.published
                };
                let mut sig = vec![0; pair.public().modulus_len()];
                pair.sign(
                    &RSA_PKCS1_SHA256,
                    &SystemRandom::new(),
                    signing_input.as_bytes(),
                    &mut sig,
                )
                .unwrap();
                sig
            }
        };
        format!("{signing_input}.{}", b64(&signature))
    }
}

async fn discovery(State(s): State<Arc<StubState>>) -> (axum::http::StatusCode, Json<Value>) {
    use std::sync::atomic::Ordering::SeqCst;
    s.discovery_hits.fetch_add(1, SeqCst);
    if s.discovery_down.load(SeqCst) {
        return (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
    }
    let mut doc = json!({
        "issuer": s.issuer,
        "authorization_endpoint": format!("{}/authorize", s.issuer),
        "token_endpoint": format!("{}/token", s.issuer),
        "jwks_uri": format!("{}/jwks", s.issuer),
    });
    for (name, value) in s.discovery_patch.lock().unwrap().iter() {
        if value.is_null() {
            doc.as_object_mut().unwrap().remove(name);
        } else {
            doc[name] = value.clone();
        }
    }
    (axum::http::StatusCode::OK, Json(doc))
}

async fn jwks(State(s): State<Arc<StubState>>) -> Json<Value> {
    let parts: ring::rsa::PublicKeyComponents<Vec<u8>> = s.published.public().into();
    let mut n = parts.n;
    if s.jwk_leading_zero.load(std::sync::atomic::Ordering::SeqCst) {
        n.insert(0, 0);
    }
    let mut keys = s.jwks_extra.lock().unwrap().clone();
    keys.push(json!({
        "kty": "RSA", "use": "sig", "alg": "RS256", "kid": "k1",
        "n": b64(&n),
        "e": b64(&parts.e),
    }));
    Json(json!({ "keys": keys }))
}

async fn token(
    State(s): State<Arc<StubState>>,
    headers: axum::http::HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> (axum::http::StatusCode, Json<Value>) {
    let auth = headers
        .get("authorization")
        .map(|v| v.to_str().unwrap().to_string());
    *s.last_token_request.lock().unwrap() = Some((auth.clone(), form.clone()));
    let denied = || {
        (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        )
    };
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or("");
    let Some(granted) = s.granted.lock().unwrap().remove(field("code")) else {
        return denied();
    };
    let client_ok = match s.client_secret {
        Some(secret) => {
            auth == Some(format!(
                "Basic {}",
                STANDARD.encode(format!("{CLIENT_ID}:{secret}"))
            ))
        }
        None => auth.is_none() && field("client_id") == CLIENT_ID,
    };
    let verifier_ok = b64(&Sha256::digest(field("code_verifier").as_bytes())) == granted.challenge;
    if field("grant_type") != "authorization_code"
        || field("redirect_uri") != s.expected_redirect
        || !client_ok
        || !verifier_ok
    {
        return denied();
    }
    if s.token_without_id_token
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return (
            axum::http::StatusCode::OK,
            Json(json!({"token_type": "Bearer"})),
        );
    }
    let id_token = s.mint(&granted);
    (
        axum::http::StatusCode::OK,
        Json(json!({"access_token": "not-used", "token_type": "Bearer", "id_token": id_token})),
    )
}

/// A self-signed certificate for 127.0.0.1, as PEM (certificate, key).
fn self_signed() -> (String, String) {
    let generated = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    (generated.cert.pem(), generated.signing_key.serialize_pem())
}

async fn serve_tls(listener: tokio::net::TcpListener, app: Router, (cert, key): (String, String)) {
    use tokio_rustls::rustls::{ServerConfig, crypto::ring};
    let certs: Vec<_> = rustls_pemfile::certs(&mut cert.as_bytes())
        .collect::<Result<_, _>>()
        .unwrap();
    let key = rustls_pemfile::private_key(&mut key.as_bytes())
        .unwrap()
        .unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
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
    let state = Arc::new(StubState {
        clock,
        issuer: issuer.clone(),
        expected_redirect,
        client_secret,
        published: key_pair(KEY_A),
        other: key_pair(KEY_B),
        granted: Mutex::default(),
        tweak: Mutex::new(Tweak {
            claims: Map::new(),
            signer: Signer::Published,
            kid: "k1",
        }),
        discovery_patch: Mutex::default(),
        discovery_down: Default::default(),
        token_without_id_token: Default::default(),
        discovery_hits: Default::default(),
        jwk_leading_zero: Default::default(),
        jwks_extra: Mutex::default(),
        last_token_request: Mutex::default(),
    });
    let app = Router::new()
        .route(
            "/realms/home/.well-known/openid-configuration",
            get(discovery),
        )
        .route("/realms/home/jwks", get(jwks))
        .route("/realms/home/token", post(token))
        .with_state(state.clone());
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
    secret: Option<&'static str>,
    base_path: &'static str,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            trust_proxy: true,
            https: Https::No,
            scopes: &[],
            auto_create: false,
            claim: "",
            secret: Some(SECRET),
            base_path: "",
        }
    }
}

struct Harness {
    _server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    stub: Stub,
    clock: Arc<ManualClock>,
    log: Arc<Mutex<Vec<String>>>,
    audit: Arc<Mutex<Vec<locate64_server::AuditRecord>>>,
    http: reqwest::Client,
    base: String,
    base_path: &'static str,
    admin: String,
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
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = log.clone();
    let audit = Arc::new(Mutex::new(Vec::new()));
    let audit_sink = audit.clone();
    let server = Server::start_with_clock(
        ServerOptions {
            log: Some(Arc::new(move |line: &str| {
                sink.lock().unwrap().push(line.to_string())
            })),
            audit: Some(Arc::new(move |r: &locate64_server::AuditRecord| {
                audit_sink.lock().unwrap().push(r.clone())
            })),
            base_path: locate64_server::BasePath::parse(opts.base_path).unwrap(),
            oidc: Some(OidcSettings {
                issuer,
                client_id: CLIENT_ID.into(),
                client_secret: opts.secret.map(str::to_string),
                external_url: Some("https://files.example.test/".into()),
                user_claim: opts.claim.into(),
                auto_create: opts.auto_create,
                scopes: opts.scopes.iter().map(|s| s.to_string()).collect(),
                ca_file,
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
                    admin_password: Some("pw".into()),
                    databases: vec![SeedDatabase {
                        name: "main".into(),
                        index_source: Some(index),
                        roots: vec![locate64_server::SeedRoot {
                            scan_path: scan,
                            published_path: "/r".into(),
                            exclude: vec![],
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
    let admin = support::api_token_for(
        &http,
        &format!("{base}{}", opts.base_path),
        "admin",
        "pw",
        "t",
    )
    .await;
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
    assert_eq!(me, json!({"username": "alice", "is_admin": false}));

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
            .as_str(),
        "https://elsewhere.test/cb"
    );
    let without = OidcSettings {
        redirect_url: None,
        external_url: None,
        ..settings
    };
    assert!(without.validate(&BasePath::default()).is_err());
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
    assert_eq!(r.status(), 502);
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
    assert_refused(&h, r, 401, "oidc_denied").await;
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
    assert_refused(&h, r, 401, "oidc_token_invalid").await;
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
    assert_refused(&h, r, 401, "oidc_token_invalid").await;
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
    assert_refused(&h, r, 403, "oidc_user_not_allowed").await;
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
    assert_refused(&h, r, 403, "oidc_user_not_allowed").await;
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
    assert_refused(&h, r, 403, "oidc_user_not_allowed").await;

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
    assert_eq!(me, json!({"username": "sub-newcomer", "is_admin": false}));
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
    assert_refused(&h, r, 403, "oidc_user_not_allowed").await;
}

#[tokio::test]
async fn the_admin_cannot_sign_in_through_oidc() {
    let h = harness(Opts::default()).await;
    h.claims(json!({"sub": "admin"}));
    let r = h.sign_in().await;
    assert_refused(&h, r, 403, "oidc_user_not_allowed").await;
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
    assert_refused(&h, r, 403, "oidc_user_not_allowed").await;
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
    assert_eq!(bad.status(), 401);
    let (_, form) = h
        .stub
        .state
        .last_token_request
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    let log = h.log.lock().unwrap().join("\n");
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
    assert_eq!(h.sign_in().await.status(), 401);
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
    assert_eq!(h.sign_in().await.status(), 403);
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
            .lock()
            .unwrap()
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
    assert_eq!(h.finish(&login).await.status(), 502);
    let login = h.begin(None).await;
    h.stub
        .state
        .token_without_id_token
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(h.finish(&login).await.status(), 502);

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
    assert_eq!(r.status(), 502);
    assert_eq!(h.audit.lock().unwrap().len(), before);
    assert!(
        h.log
            .lock()
            .unwrap()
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
    assert_eq!(code_of(r).await, (502, "oidc_provider_error".into()));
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
    for drop in [
        "LOCATE64_OIDC_ISSUER",
        "LOCATE64_OIDC_CLIENT_ID",
        "LOCATE64_OIDC_EXTERNAL_URL",
    ] {
        let some: Vec<_> = all.iter().copied().filter(|(k, _)| *k != drop).collect();
        assert!(resolve(None, &some).is_err(), "without {drop}");
    }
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
        assert_eq!(code_of(r).await, (502, "oidc_provider_error".into()));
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
        assert_eq!(
            code_of(r).await,
            (502, "oidc_provider_error".into()),
            "{field}"
        );
        assert!(h.log.lock().unwrap().join("\n").contains(field));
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
    assert_eq!(code_of(r).await, (502, "oidc_provider_error".into()));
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
    assert_eq!(code_of(r).await, (502, "oidc_provider_error".into()));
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
