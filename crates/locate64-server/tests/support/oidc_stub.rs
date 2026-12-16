//! A stub OIDC provider (discovery, JWKS and token endpoints) with fixed RSA
//! test keys, shared by the Server's OIDC tests and the GUI's end-to-end
//! SSO test. The authorization endpoint is simulated by the test acting as
//! the browser: it registers the approved login in [`StubState::granted`].
#![allow(dead_code)]

use axum::extract::{Form, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use locate64_server::{Clock, ManualClock};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const NOW: u64 = 1_800_000_000;
pub const CLIENT_ID: &str = "locate64-web";
pub const SECRET: &str = "s3cret-value";
pub const REDIRECT: &str = "https://files.example.test/api/v1/oidc/callback";
pub const KEY_A: &str = "MIIEowIBAAKCAQEAvI2ObXbvh592qykMZALALmLHHWap1yUlxrpv3fZPAEFmEWkwsRc/euv89Jv+08Hucqq2Nhu0NBXqIieKmXxbfry0tcql6ASsDK30+iEizgE8IfFp8c2Q6Ws7k6Nt6thalswN+rHTBeRwhiDn0N39isSvRbb8t2rq+XHY8w1grMMbn6rRCR6qf6+qiHfvotbFDf2D2qsFA9Tt72u/svNdid/kybCEKlsuPQ28Pk43RpGt7BrLslq05cs0SssfuYk4CLsNvn7pRh/l8uDJQd01WnoMUoUn8EK2oJqxezBpaOwWWe4Ae4Nx3MB2QZHRzTXpG/swJicO/dPztluiVeQGiwIDAQABAoIBAB5ICP2Oh4XQooZ24ge2eLaFDvUAqw/OO6S7W2zvz5yQZDvb7hcledXxdsoIEDhiTGZmVpDBCUNWLlMhkOej1QPj0Dfj8u9yFKQ3/ysj+DV9IEhT6k+2/moRBTE++CT/wyi1s8cKblljaH46Dvt4iMK+YhHAWLzSSH4a08dRDjDLIZ644nj/b8YNUDHPi7hr1fKzFCEYak7zz13NWfThR/lZhbPe/CdJ4PG9rNLCUwtVFApTugOeuVdUk1HQ1VC0xnzSD2e0Rklv1bHqwUGEG8O5HGES19oiHp9WN+uSm85MNJkTJjHTnZjZ6/rCLAjpGU/fhS74SOQw73hp9nViVkECgYEA3fui3z83wjjl+urby8D8DdcpaIM8we44KHTDGdsMdlBzipEK8dkO+579jyX7Wwli7lQwEax56ZwZBdr/FaztxvvTsx4XBzobVNY9fzL3+kqbKE9xSw5rg/NAtPQSL511leL9QLGGHTXa28+weMI9mMrt0VceCBJyahlcjDFY4EECgYEA2XJ3JJbjLeqmyPw4HdW2QVE+Byx+/5WL8taRnK4ldvKfyAporNWzh+oA8+GyCRxIglr3R+/t4XDAi1kMLdCToRsHrF9mLTPuspPoxVbN+sLT38NjKiK0rYpA9MtSeD/hA2UOqNQ633ZO0KfZOqVIJLTu6K2KKM0vQTAogcxtc8sCgYEA2wlAph7ACzKPo6544S10yMdlQY41tno0CZ9lIC8ntdselz0VWpy+jwRL2CM3SZYSe26w28+foCZ5/nAgQagYG79DHjvzpxrr+yNHHSsSy3MwdG8nMFNzPYkacTNgeoFZlGOdV2eUGWCZq0ndLNslYo3iai0XIgnpwc1yp5bNxsECgYBHkH2XxDUWipDDuwa5AvoNuzA/6iwN7+j0Thv0Rfg8kpN1ob9biqWgiKoxmckfaHiQtmGGAnf250XnVrJEbc34is3WtDsLi3j2uukz8WKvMenLTiHX3z45kzPXnQcSXmuu01akx9xsaSJ9V5CN1ZHNyuKKH3tF/Gmd+byLI32uSwKBgD7EDt2LHyXpQofmBUzpBMqvXhMiVfn12JECV9Xfy5/wvJKCCJZ7n0jpQ2+sBLB7PGbAiOnWSq84bT/Dqio4iwVvJJAAMAQMFdnOQbndeqe0SLSE0z6OQCahJd0d6YNjwPlMjzhu/Gq9sH72n1ueDPqyhzdjOolC/Uhje1EDHjOx";
pub const KEY_B: &str = "MIIEpAIBAAKCAQEA6rYG40GCFjBIf6p7DCqgyuNYAqeyLxwHBxKSEEJjwWgk/ICj9WceeSjVZs86NK+GNQ/mAkTfhtx+sC34XqcveitsjH+SQIS5CQxMIymEe1oAUzRnSYATPNhi/WPuCaCd6esUi4InhB7hMZ9JbI5S7AcclfwcF3iLb1ujT3ZcD7EEX3D/9UPCixPMG5Rr72YLUinvf7BH8eCYe07Uj2iI8Pp+VeMi8QX1/or6G3ms9gkZf8D9ApxBjyLtgtKtHIiNQiUtEY7WwikliL7ef+SvlAYBfkTM5izzzeu42gOAa6b7TJY23gbP8hsCBpPjfccCLjogxDbksVijsmQi3PEYoQIDAQABAoIBAArBkoV74S2p4wqpugeb1QBTRJtjisKGrOpFrzisSDTK9GX3cbwbcI2yIbx7SvIy6Io6OyrXs+wy4uHpS2hwDjiRsKDsMDxBcNbhr8QNQSdjf6AQhtq7EjafvoKY/6XEjPQVPDzr9ypifWS4JWXijFmJdmWHtxRax34QE6b+uDeWSVHDiShgNhp8AtkZMSjiQOX500GIzQtW/OR1M5agmnoimlA6jatI5zcT7/kY/Dx1uEGcJNkAZ3Ou5fcMOjdrPqxpfIhQ7qumKoO+4LA2VUTC1lxttSmQ/xRyCNZ7wH7X8yCBfJtbJ/h1iGvUbspFEPFm4eBa6cbU3o/LVev83wkCgYEA+d68yIiknZfaEq5Zt1jx/T8R7OWoTPoCk0eItPMTriAIPUbt+sN6c9yDrqyzt5UMX7I2rmE+sp/5UYVklv/lmTQlSiqXEa1hforwtNFmiQSqslzdFXvF8bY/8Krdocp9LfPVlDg7bVgWmzgPkUVlEoQHGBD7iGsB28iL3LDm0qkCgYEA8HgWBcJ8/Lj/oMMtXXU6kfs1T+RdMJTMHH99HRmf82BPEknAOPkLDjYslOpBAJTj0Wri7P01alwkBjjCm9ZBSN+2cA0KPwcXhvMeAQQEHRG9V9LHRUJkI+eb0YQh9g/LpjSHDD+4ti2Cd6Gpl3gT7QD/IfPpvrl2BNVoQPHqSTkCgYEAu1uVqLQ04uo7HWjYYs9x3BePpFdsBBQvHCo2SqA9sIHaS8BEr5Ql3HyLzM04kL5VIehqcgT+00d61fK0wzir+12LXHpk/l9ITG94H80oGjOCnu1c5UAC48RpW1dzil5f0LYV/ubPQKUdhlPZ8G7dY63V9+i8AsViBl/w55FJ8skCgYEA6bt/hGevfyH+bm9n5+BrZrtq7VXF8tOetdCBdsiSfUhOczM2YOpJAa5MlQ5A0mTmL4aaPco8oj4fUeDX4AtYd5HjTXSPUgX9q1EiB9C0guDcTsH0qPBIT9Hu1a5+KCLgSpPh9Fj3nDQODWQYaL7xdzuxwXnI6HZyLW6VIBNEK5kCgYAPbuwAUXBktmEylzFzgH0FVDtJ7W5QMt3W3aAn9qzgugqzTDKD/+ay1mHbGH5p+0pU9eT5kErSY+Bkd3B1yIJ/zlpiWKGB8aZGSWLdPgIAu8lYtsZuSBSIkVjxB1Y2EoP7CP+3YxPqMFF6LnZXlGJMC131Nm5ANGw2OZFR7D9Rxw==";

pub fn key_pair(der_base64: &str) -> RsaKeyPair {
    RsaKeyPair::from_der(&STANDARD.decode(der_base64).unwrap()).unwrap()
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// How the stub signs the next ID token.
#[derive(Clone, Copy, PartialEq)]
pub enum Signer {
    /// The key published in the JWKS.
    Published,
    /// Another RSA key, claiming the published key's `kid`.
    Other,
    /// `alg: none`, no signature.
    NoneAlg,
    /// HS256, keyed with the published public key's modulus.
    HmacWithPublicKey,
}

pub struct Tweak {
    /// Claims that replace or (when `null`) remove the defaults.
    pub claims: Map<String, Value>,
    pub signer: Signer,
    pub kid: &'static str,
}

pub struct Granted {
    pub nonce: String,
    pub challenge: String,
}

type TokenRequest = (Option<String>, HashMap<String, String>);

pub struct StubState {
    pub clock: Arc<ManualClock>,
    pub issuer: String,
    pub expected_redirect: Mutex<String>,
    pub client_secret: Option<&'static str>,
    pub published: RsaKeyPair,
    pub other: RsaKeyPair,
    pub granted: Mutex<HashMap<String, Granted>>,
    pub tweak: Mutex<Tweak>,
    /// Replaces or (when `null`) removes discovery document fields.
    pub discovery_patch: Mutex<Map<String, Value>>,
    pub discovery_down: std::sync::atomic::AtomicBool,
    /// The token endpoint answers 200 with no `id_token`.
    pub token_without_id_token: std::sync::atomic::AtomicBool,
    pub discovery_hits: std::sync::atomic::AtomicUsize,
    /// Publishes the modulus with a leading zero byte, as some do.
    pub jwk_leading_zero: std::sync::atomic::AtomicBool,
    /// Further keys published before the real one, under the same `kid`.
    pub jwks_extra: Mutex<Vec<Value>>,
    /// The latest token request's `Authorization` header and form.
    pub last_token_request: Mutex<Option<TokenRequest>>,
    /// The ID token the token endpoint issued last.
    pub last_id_token: Mutex<Option<String>>,
}

pub struct Stub {
    pub state: Arc<StubState>,
    pub task: tokio::task::JoinHandle<()>,
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl StubState {
    pub fn mint(&self, granted: &Granted) -> String {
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

pub async fn discovery(State(s): State<Arc<StubState>>) -> (axum::http::StatusCode, Json<Value>) {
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

pub async fn jwks(State(s): State<Arc<StubState>>) -> Json<Value> {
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

pub async fn token(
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
        || field("redirect_uri") != *s.expected_redirect.lock().unwrap()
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
    *s.last_id_token.lock().unwrap() = Some(id_token.clone());
    (
        axum::http::StatusCode::OK,
        Json(json!({"access_token": "not-used", "token_type": "Bearer", "id_token": id_token})),
    )
}

/// The stub's state for an issuer URL.
pub fn new_state(
    clock: Arc<ManualClock>,
    issuer: String,
    expected_redirect: String,
    client_secret: Option<&'static str>,
) -> Arc<StubState> {
    Arc::new(StubState {
        clock,
        issuer,
        expected_redirect: Mutex::new(expected_redirect),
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
        last_id_token: Mutex::default(),
    })
}

/// The provider's routes under `/realms/home`.
pub fn router(state: Arc<StubState>) -> Router {
    Router::new()
        .route(
            "/realms/home/.well-known/openid-configuration",
            get(discovery),
        )
        .route("/realms/home/jwks", get(jwks))
        .route("/realms/home/token", post(token))
        .with_state(state)
}

/// Serves the stub over plain HTTP on a free loopback port; its issuer URL.
pub async fn start_plain_stub(
    clock: Arc<ManualClock>,
    expected_redirect: String,
    client_secret: Option<&'static str>,
) -> (Stub, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}/realms/home", listener.local_addr().unwrap());
    let state = new_state(clock, issuer.clone(), expected_redirect, client_secret);
    let app = router(state.clone());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (Stub { state, task }, issuer)
}
