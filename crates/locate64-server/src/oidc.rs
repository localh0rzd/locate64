//! Optional OpenID Connect sign-in: the authorization-code flow with PKCE
//! (S256), `state` and `nonce`, ending in the same cookie session as the
//! built-in sign-in.
//!
//! Routes (under the base path): `GET /api/v1/oidc/login[?return=/path]`
//! sends the browser to the provider; `GET /api/v1/oidc/callback` is where
//! the provider sends it back. A failed browser sign-in redirects to
//! `<base path>/?sign-in-error=<code>` for the web UI to explain (a callback
//! whose state is missing, unknown or spent keeps its JSON answer). A login
//! that fails before the provider is reached does the same.
//!
//! A native client (the desktop GUI, the CLI) may instead start the login
//! with `loopback=http://127.0.0.1:<port>/<path>`, its own PKCE
//! `code_challenge` and `state`. The callback then creates no session: it
//! redirects the browser to the loopback URL with a single-use handoff
//! `code` (or an `error`), and `POST /api/v1/oidc/token` trades the code and
//! the PKCE verifier for an API token. A handoff lives [`HANDOFF_TTL`]
//! seconds in memory, any redeem attempt spends it, and the store is bounded.
//!
//! The pending login (state, nonce, PKCE verifier, return path) is kept in
//! the Server's memory, keyed by the random `state`, for [`PENDING_TTL`]
//! seconds and spent by the first callback that names it, whatever its
//! outcome. A short-lived HttpOnly cookie, named after the state (so two
//! tabs do not clobber each other) and scoped to the callback route, holds
//! a second random value that the callback must present too, so a callback
//! that a third party induced the browser to make (login CSRF) is refused.
//! Each client address may have a few logins pending, and a flood from one
//! address only evicts its own; when the whole store is full new logins are
//! refused. A restart drops the pending logins; the User just starts again.

use crate::api::{ApiJson, AppState, Shared, mint_api_token};
use crate::audit::{Actor, Outcome, Requester};
use crate::auth::{SESSION_LIFETIME, SameSite, checked_name, cookie_value, random_token};
use crate::error::ApiError;
use crate::events::{Audience, ConfigPart};
use crate::jwt::{self, Expect, JwtError};
use crate::outbound::Outbound;
use crate::store::{ADMIN, hash_secret};
use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use url::Url;

/// A login may take this long between the redirect and the callback.
const PENDING_TTL: u64 = 600;
/// The most logins pending at once, a memory bound: past it new logins are
/// refused, none is evicted.
const MAX_PENDING: usize = 1000;
/// The most logins one client address may have pending; its oldest give way.
const MAX_PENDING_PER_CLIENT: usize = 10;
/// A failed discovery is remembered this long, so a down provider is not
/// hammered by every login attempt.
const DISCOVERY_RETRY: u64 = 5;
/// How long the provider's discovery document is reused.
const DISCOVERY_TTL: u64 = 3600;
/// A handoff code may be redeemed this long after the callback.
const HANDOFF_TTL: u64 = 60;
/// The most handoff codes outstanding; past it the earliest to expire goes.
const MAX_HANDOFFS: usize = 1000;
/// The longest loopback URL and client `state` accepted.
const MAX_LOOPBACK_CHARS: usize = 256;
const MAX_CLIENT_STATE_CHARS: usize = 512;
/// The longest return path accepted.
const MAX_RETURN_CHARS: usize = 512;
const BINDER_COOKIE: &str = "locate64_oidc_";
const CALLBACK_PATH: &str = "/api/v1/oidc/callback";

/// The OIDC provider and how its Users map to locate64 Users. OIDC is off
/// unless an issuer is set.
#[derive(Clone)]
pub struct OidcSettings {
    /// The issuer URL; discovery reads `<issuer>/.well-known/openid-configuration`.
    pub issuer: String,
    pub client_id: String,
    /// `None` for a public client (PKCE only).
    pub client_secret: Option<String>,
    /// The public URL of the Server (scheme and host, e.g.
    /// `https://files.example.com`); the base path and the callback route
    /// are appended. Needed when `redirect_url` is not set, since behind a
    /// proxy the Server cannot know it.
    pub external_url: Option<String>,
    /// The complete redirect URL registered with the provider; wins over
    /// `external_url`.
    pub redirect_url: Option<String>,
    /// Asked for besides `openid`, which is always included.
    pub scopes: Vec<String>,
    /// The ID token claim that names the User; empty means `sub`.
    pub user_claim: String,
    /// A `groups` claim entry (compared exactly) that signs in as the Admin;
    /// empty means no group does.
    pub admin_group: String,
    /// Create a User on first sign-in when none has the mapped name.
    pub auto_create: bool,
    /// Allow an `http` issuer and endpoints beyond loopback hosts, which
    /// are always allowed. Everything else must be `https`.
    pub allow_http: bool,
    /// A PEM file of extra CA certificates to trust besides the bundled web
    /// PKI roots, for a provider behind a private CA.
    pub ca_file: Option<PathBuf>,
    /// Signing out of a browser session from an OIDC sign-in also ends the
    /// provider's session (RP-Initiated Logout), when the provider announces
    /// an `end_session_endpoint`. On unless switched off.
    pub provider_logout: bool,
}

impl Default for OidcSettings {
    fn default() -> Self {
        OidcSettings {
            issuer: String::new(),
            client_id: String::new(),
            client_secret: None,
            external_url: None,
            redirect_url: None,
            scopes: Vec::new(),
            user_claim: String::new(),
            admin_group: String::new(),
            auto_create: false,
            allow_http: false,
            ca_file: None,
            provider_logout: true,
        }
    }
}

impl std::fmt::Debug for OidcSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OidcSettings")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "***"))
            .field("external_url", &self.external_url)
            .field("redirect_url", &self.redirect_url)
            .field("scopes", &self.scopes)
            .field("user_claim", &self.user_claim)
            .field("admin_group", &self.admin_group)
            .field("auto_create", &self.auto_create)
            .field("allow_http", &self.allow_http)
            .field("ca_file", &self.ca_file)
            .field("provider_logout", &self.provider_logout)
            .finish()
    }
}

fn http_url(text: &str, what: &str) -> Result<Url, String> {
    let url = Url::parse(text).map_err(|_| format!("{what} `{text}` is not a URL"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(format!("{what} `{text}` must be an http or https URL"));
    }
    Ok(url)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(a)) => a.is_loopback(),
        Some(url::Host::Ipv6(a)) => a.is_loopback(),
        None => false,
    }
}

/// A URL the Server will call: `https`, or `http` for a loopback host or
/// when `allow_http`.
fn provider_url(text: &str, what: &str, allow_http: bool) -> Result<Url, String> {
    let url = http_url(text, what)?;
    if url.scheme() == "http" && !allow_http && !is_loopback(&url) {
        return Err(format!(
            "{what} `{text}` is not https (set `oidc_allow_http` to allow it)"
        ));
    }
    Ok(url)
}

impl OidcSettings {
    /// The redirect URL the provider sends the browser back to (`None` when
    /// neither URL is set: the callback is then the Public URL's, or the
    /// request's address), or what is wrong with the settings.
    pub fn validate(&self, base_path: &crate::BasePath) -> Result<Option<Url>, String> {
        provider_url(&self.issuer, "the issuer", self.allow_http)?;
        if self.client_id.trim().is_empty() {
            return Err("a client id is needed".into());
        }
        if self.client_secret.as_deref().is_some_and(str::is_empty) {
            return Err("the client secret is empty".into());
        }
        if self.scopes.iter().any(|s| s.is_empty() || s.contains(' ')) {
            return Err("a scope is empty or contains a space".into());
        }
        match (&self.redirect_url, &self.external_url) {
            (Some(url), _) => http_url(url, "the redirect URL").map(Some),
            (None, Some(external)) => {
                let url = http_url(external, "the external URL")?;
                let full = format!(
                    "{}{}{CALLBACK_PATH}",
                    url.as_str().trim_end_matches('/'),
                    base_path.as_str()
                );
                http_url(&full, "the external URL").map(Some)
            }
            (None, None) => Ok(None),
        }
    }

    /// The scopes to ask for: `openid` always, then the configured ones.
    fn scope(&self) -> String {
        let mut scopes = vec!["openid"];
        scopes.extend(
            self.scopes
                .iter()
                .map(String::as_str)
                .filter(|s| *s != "openid"),
        );
        scopes.join(" ")
    }

    fn claim(&self) -> &str {
        if self.user_claim.is_empty() {
            "sub"
        } else {
            &self.user_claim
        }
    }
}

struct Pending {
    /// The client the login began from (see [`client_key`]).
    client: IpAddr,
    /// Orders logins that began in the same second.
    seq: u64,
    binder_hash: String,
    nonce: String,
    verifier: String,
    return_path: String,
    /// The callback address the provider was given, sent again with the code.
    redirect: String,
    /// Set when a native client began the login: no session is made, the
    /// browser goes back to the client.
    native: Option<Native>,
    expires: u64,
}

/// What a native client gave when it began a login.
struct Native {
    loopback: Url,
    /// The client's own `state`, handed back untouched.
    state: String,
    /// The client's PKCE challenge (S256), checked when the code is redeemed.
    challenge: String,
}

/// A sign-in finished for a native client, waiting to be redeemed.
struct Handoff {
    username: String,
    challenge: String,
    expires: u64,
}

/// The outcome of the last discovery, and when it happened.
enum Discovered {
    Found(Arc<Discovery>, u64),
    Failed(String, u64),
}

struct Discovery {
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
    /// The provider's RP-Initiated Logout endpoint, when it announces a
    /// usable one.
    end_session_endpoint: Option<Url>,
    /// `token_endpoint_auth_methods_supported`, when the provider says.
    auth_methods: Option<Vec<String>>,
}

pub struct Oidc {
    settings: OidcSettings,
    /// The callback fixed by the settings (`redirect_url`, or the old
    /// `external_url` with the base path); `None` leaves it to the Public
    /// URL or the request.
    redirect: Option<Url>,
    outbound: Outbound,
    pending: Mutex<HashMap<String, Pending>>,
    /// Keyed by the hash of the code, so a lookup never compares the code.
    handoffs: Mutex<HashMap<String, Handoff>>,
    next_seq: std::sync::atomic::AtomicU64,
    discovery: tokio::sync::Mutex<Option<Discovered>>,
    jwks: crate::keys::KeyCache,
}

/// Why a sign-in failed (boxed: failures are the cold path); the reason goes to the log, the browser gets only
/// the status and code.
struct Refusal {
    error: ApiError,
    reason: Box<str>,
    /// Whether the failure is audited: only once the provider took part
    /// (a denial, a bad token, a User not allowed). A forged state, a
    /// missing code or an unreachable provider stay in the operational log,
    /// where anyone can produce them without signing in.
    audit: Audit,
}

type Failure = Box<Refusal>;

/// How a failure is audited.
enum Audit {
    Not,
    /// Nobody is known.
    Anonymous,
    /// The User name the ID token gave.
    By(Box<str>),
}

impl Refusal {
    fn unaudited(mut self: Box<Self>) -> Failure {
        self.audit = Audit::Not;
        self
    }

    fn by(mut self: Box<Self>, name: &str) -> Failure {
        self.audit = Audit::By(name.into());
        self
    }
}

fn fail(status: StatusCode, code: &'static str, reason: impl Into<String>) -> Failure {
    Box::new(Refusal {
        error: ApiError::new(status, code),
        reason: reason.into().into_boxed_str(),
        audit: Audit::Anonymous,
    })
}

/// The provider could not be reached or failed (transport errors, 5xx):
/// operational, not audited.
fn provider_down(reason: impl Into<String>) -> Failure {
    fail(StatusCode::BAD_GATEWAY, "oidc_provider_error", reason).unaudited()
}

/// The provider answered the token request with a refusal or nonsense
/// (a 4xx such as `invalid_grant`, a body without an ID token): the same
/// answer to the browser, but audited, since only a login that got past the
/// state and binder checks reaches it.
fn provider_refused(reason: impl Into<String>) -> Failure {
    fail(StatusCode::BAD_GATEWAY, "oidc_provider_error", reason)
}

fn state_invalid(reason: &str) -> Failure {
    fail(StatusCode::UNAUTHORIZED, "oidc_state_invalid", reason).unaudited()
}

impl Oidc {
    pub fn new(settings: OidcSettings, base_path: &crate::BasePath) -> Result<Oidc, String> {
        let redirect = settings.validate(base_path)?;
        let outbound = Outbound::new(settings.ca_file.as_deref())?;
        Ok(Oidc {
            settings,
            redirect,
            outbound,
            pending: Mutex::default(),
            handoffs: Mutex::default(),
            next_seq: Default::default(),
            discovery: tokio::sync::Mutex::new(None),
            jwks: Default::default(),
        })
    }

    async fn discover(&self, now: u64) -> Result<Arc<Discovery>, Failure> {
        let mut cached = self.discovery.lock().await;
        match cached.as_ref() {
            Some(Discovered::Found(found, at)) if now < at + DISCOVERY_TTL => {
                return Ok(found.clone());
            }
            Some(Discovered::Failed(reason, at)) if now < at + DISCOVERY_RETRY => {
                return Err(provider_down(reason.clone()));
            }
            _ => {}
        }
        match self.fetch_discovery().await {
            Ok(found) => {
                *cached = Some(Discovered::Found(found.clone(), now));
                Ok(found)
            }
            Err(failure) => {
                *cached = Some(Discovered::Failed(failure.reason.to_string(), now));
                Err(failure)
            }
        }
    }

    async fn fetch_discovery(&self) -> Result<Arc<Discovery>, Failure> {
        let url = Url::parse(&format!(
            "{}/.well-known/openid-configuration",
            self.settings.issuer.trim_end_matches('/')
        ))
        .map_err(|_| provider_down("the discovery URL is invalid"))?;
        let body = expect_json(self.outbound.get(&url).await, "discovery")?;
        // the issuer must be exactly the configured one
        if body.get("issuer").and_then(Value::as_str) != Some(self.settings.issuer.as_str()) {
            return Err(provider_down("the discovery document names another issuer"));
        }
        // a discovery document cannot move the flow off https
        let endpoint = |name: &str| -> Result<Url, Failure> {
            body.get(name)
                .and_then(Value::as_str)
                .ok_or_else(|| provider_down(format!("the discovery document lacks `{name}`")))
                .and_then(|u| {
                    provider_url(u, name, self.settings.allow_http).map_err(provider_down)
                })
        };
        // optional: one that is missing or unusable only means no provider logout
        let end_session_endpoint = body
            .get("end_session_endpoint")
            .and_then(Value::as_str)
            .and_then(|u| {
                provider_url(u, "end_session_endpoint", self.settings.allow_http)
                    .inspect_err(|why| tracing::warn!("OIDC provider logout is off: {why}"))
                    .ok()
            });
        Ok(Arc::new(Discovery {
            authorization_endpoint: endpoint("authorization_endpoint")?,
            token_endpoint: endpoint("token_endpoint")?,
            jwks_uri: endpoint("jwks_uri")?,
            end_session_endpoint,
            auth_methods: body
                .get("token_endpoint_auth_methods_supported")
                .and_then(Value::as_array)
                .map(|l| {
                    l.iter()
                        .filter_map(|m| m.as_str().map(str::to_string))
                        .collect()
                }),
        }))
    }

    /// The provider's keys: the cached set, or a fresh one when it is old
    /// or `force` (an unknown key was named) and the last fetch is not
    /// very recent.
    async fn keys(
        &self,
        discovery: &Discovery,
        now: u64,
        force: bool,
    ) -> Result<crate::keys::Keys, Failure> {
        self.jwks
            .get(&self.outbound, &discovery.jwks_uri, now, force)
            .await
            .map_err(provider_down)
    }

    /// The callback address for a login that begins now: the settings'
    /// `redirect_url` when set, else the site root plus the callback route.
    fn redirect_for(
        &self,
        app: &AppState,
        via: crate::tunnel::ViaTunnel,
        peer: IpAddr,
        headers: &HeaderMap,
    ) -> String {
        if self.settings.redirect_url.is_some()
            && let Some(url) = &self.redirect
        {
            return url.to_string();
        }
        format!("{}{CALLBACK_PATH}", self.site_root(app, via, peer, headers))
    }

    /// The address of the web UI's root (base path included, no trailing
    /// slash): the Public URL, else the root of the configured callback
    /// (`redirect_url`, or the old `external_url` with the base path) when
    /// it ends with the callback route, else the address the browser used
    /// for this request.
    fn site_root(
        &self,
        app: &AppState,
        via: crate::tunnel::ViaTunnel,
        peer: IpAddr,
        headers: &HeaderMap,
    ) -> String {
        match app.store.public_url() {
            Ok(Some(public)) => return public.trim_end_matches('/').to_string(),
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("the Public URL could not be read, using the request's address: {e}")
            }
        }
        if let Some(url) = &self.redirect
            && let Some(root) = url.as_str().strip_suffix(CALLBACK_PATH)
        {
            return root.trim_end_matches('/').to_string();
        }
        let https = crate::api::client_on_https(app, via, Some(peer), headers);
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("localhost");
        format!(
            "{}://{host}{}",
            if https { "https" } else { "http" },
            app.base_path()
        )
    }

    /// Where the browser goes after a sign-out to end the provider's
    /// session too (OIDC RP-Initiated Logout 1.0), or `None` when the
    /// setting is off, the provider announces no endpoint or cannot be
    /// asked: the local sign-out stands either way.
    pub(crate) async fn logout_url(
        &self,
        app: &AppState,
        via: crate::tunnel::ViaTunnel,
        peer: IpAddr,
        headers: &HeaderMap,
        id_token: &str,
    ) -> Option<String> {
        if !self.settings.provider_logout {
            return None;
        }
        let discovery = match self.discover(app.clock.now()).await {
            Ok(found) => found,
            Err(failure) => {
                tracing::warn!(
                    "OIDC provider logout skipped, the provider could not be asked: {}",
                    failure.reason
                );
                return None;
            }
        };
        let mut url = discovery.end_session_endpoint.clone()?;
        let back = format!("{}/?signed-out", self.site_root(app, via, peer, headers));
        url.query_pairs_mut()
            .append_pair("id_token_hint", id_token)
            .append_pair("client_id", &self.settings.client_id)
            .append_pair("post_logout_redirect_uri", &back);
        Some(url.to_string())
    }

    /// Trades the code for the ID token.
    async fn exchange(
        &self,
        discovery: &Discovery,
        code: &str,
        verifier: &str,
        redirect: &str,
    ) -> Result<String, Failure> {
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ];
        let mut headers = Vec::new();
        let secret = self.settings.client_secret.as_deref();
        let basic_ok = discovery
            .auth_methods
            .as_ref()
            .is_none_or(|m| m.iter().any(|m| m == "client_secret_basic"));
        match secret {
            Some(secret) if basic_ok => {
                let form_encode = |s: &str| {
                    url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>()
                };
                let credentials = format!(
                    "{}:{}",
                    form_encode(&self.settings.client_id),
                    form_encode(secret)
                );
                headers.push((
                    "authorization",
                    format!("Basic {}", STANDARD.encode(credentials)),
                ));
            }
            Some(secret) => {
                form.push(("client_id", &self.settings.client_id));
                form.push(("client_secret", secret));
            }
            None => form.push(("client_id", &self.settings.client_id)),
        }
        let response = self
            .outbound
            .post_form(&discovery.token_endpoint, &headers, &form)
            .await;
        if let Ok(r) = &response
            && (400..500).contains(&r.status)
        {
            return Err(provider_refused(format!(
                "the token endpoint answered {}",
                r.status
            )));
        }
        expect_json(response, "the token endpoint")
            .map_err(|f| {
                // a body that is not JSON came from a provider that answered
                if f.reason.ends_with("did not answer JSON") {
                    provider_refused(f.reason.to_string())
                } else {
                    f
                }
            })?
            .get("id_token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| provider_refused("the token response has no ID token"))
    }

    /// Spends the pending login that `state` names; `binder` is the value
    /// of the browser's binding cookie.
    fn take_pending(
        &self,
        state: &str,
        binder: Option<&str>,
        now: u64,
    ) -> Result<Pending, Failure> {
        let pending = self
            .pending
            .lock()
            .unwrap()
            .remove(state)
            .ok_or_else(|| state_invalid("the state is unknown or already used"))?;
        if now >= pending.expires {
            return Err(state_invalid("the login took too long"));
        }
        match binder {
            Some(b) if hash_secret(b) == pending.binder_hash => Ok(pending),
            _ => Err(state_invalid(
                "the browser is not the one that began the login",
            )),
        }
    }

    /// Records a pending login. A client already holding
    /// [`MAX_PENDING_PER_CLIENT`] loses its own oldest; when the store is
    /// full nobody is evicted and the login is refused.
    fn add_pending(&self, state: &str, pending: Pending, now: u64) -> Result<(), StoreFull> {
        let mut all = self.pending.lock().unwrap();
        all.retain(|_, p| p.expires > now);
        let mine = |p: &Pending| p.client == pending.client;
        if all.values().filter(|p| mine(p)).count() >= MAX_PENDING_PER_CLIENT
            && let Some(oldest) = all
                .iter()
                .filter(|(_, p)| mine(p))
                .min_by_key(|(_, p)| p.seq)
                .map(|(k, _)| k.clone())
        {
            all.remove(&oldest);
        }
        if all.len() >= MAX_PENDING {
            let soonest = all.values().map(|p| p.expires).min().unwrap_or(now);
            return Err(StoreFull {
                retry_after: soonest.saturating_sub(now).max(1),
            });
        }
        all.insert(state.to_string(), pending);
        Ok(())
    }
}

impl Oidc {
    /// Parks a finished native sign-in and returns its one-time code.
    fn add_handoff(&self, handoff: Handoff, now: u64) -> String {
        let code = random_token();
        let mut all = self.handoffs.lock().unwrap();
        all.retain(|_, h| h.expires > now);
        if all.len() >= MAX_HANDOFFS
            && let Some(soonest) = all
                .iter()
                .min_by_key(|(_, h)| h.expires)
                .map(|(k, _)| k.clone())
        {
            all.remove(&soonest);
        }
        all.insert(hash_secret(&code), handoff);
        code
    }

    /// Spends the handoff `code` names, whatever follows: a wrong verifier
    /// does not leave it open to more guesses.
    fn take_handoff(&self, code: &str, verifier: &str, now: u64) -> Option<Handoff> {
        let handoff = self.handoffs.lock().unwrap().remove(&hash_secret(code))?;
        let valid = now < handoff.expires
            && is_pkce_verifier(verifier)
            && constant_time_eq(
                URL_SAFE_NO_PAD
                    .encode(Sha256::digest(verifier.as_bytes()))
                    .as_bytes(),
                handoff.challenge.as_bytes(),
            );
        valid.then_some(handoff)
    }
}

/// Equality that does not stop at the first difference.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// RFC 7636: 43 to 128 unreserved characters.
fn is_pkce_verifier(text: &str) -> bool {
    (43..=128).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// An S256 challenge: 43 base64url characters (a SHA-256 digest).
fn is_pkce_challenge(text: &str) -> bool {
    text.len() == 43
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// A loopback redirect for a native client: plain `http` to an IP literal
/// on the loopback (any 127/8 address or `[::1]`) with a non-default port; no host name (not even
/// `localhost`), userinfo or fragment.
fn loopback_url(text: &str) -> Option<Url> {
    if text.chars().count() > MAX_LOOPBACK_CHARS
        || text
            .chars()
            .any(|c| c == '\\' || c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let authority = text.strip_prefix("http://")?;
    let authority = authority.split(['/', '?', '#']).next()?;
    // userinfo, and a host written in any form but the literal
    if authority.contains('@') {
        return None;
    }
    let url = Url::parse(text).ok()?;
    let loopback = match url.host()? {
        url::Host::Ipv4(a) => a.is_loopback(),
        url::Host::Ipv6(a) => a.is_loopback(),
        url::Host::Domain(_) => false,
    };
    (url.scheme() == "http"
        && loopback
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

/// The pending store holds [`MAX_PENDING`] logins.
struct StoreFull {
    /// Seconds until the earliest of them expires.
    retry_after: u64,
}

/// Escapes text for an HTML attribute or text node.
fn html_escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// The answer to a successful callback: a 200 page that sets the session
/// cookie and moves on to `target`. The browser arrived by a cross-site
/// redirect chain, on which a `SameSite=Strict` cookie is not sent; a
/// redirect straight from this response would land unauthenticated. The
/// page's own navigation is same-origin, so the cookie goes along.
fn landing_page(target: &str) -> Response {
    let url = html_escape(target);
    let page = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"refresh\" content=\"0;url={url}\">\
         <meta name=\"referrer\" content=\"no-referrer\">\
         <title>Signed in</title></head>\
         <body><p>Signed in. <a href=\"{url}\">Continue</a></p></body></html>"
    );
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        page,
    )
        .into_response()
}

/// A successful provider answer's JSON body.
fn expect_json(
    response: Result<crate::outbound::Response, String>,
    what: &str,
) -> Result<Value, Failure> {
    let response = response.map_err(|e| provider_down(format!("{what}: {e}")))?;
    if response.status != 200 {
        return Err(provider_down(format!(
            "{what} answered {}",
            response.status
        )));
    }
    serde_json::from_slice(&response.body)
        .map_err(|_| provider_down(format!("{what} did not answer JSON")))
}

fn store_failed<E>(_: E) -> Failure {
    fail(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "store failed",
    )
}

/// What a client address is counted as: IPv4 one by one, IPv6 by /64.
fn client_key(
    app: &AppState,
    via: crate::tunnel::ViaTunnel,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> IpAddr {
    crate::ratelimit::key_of(app.client_ip(via, peer.ip(), headers))
}

/// A path inside this Server: one leading `/`, no scheme, host, backslash,
/// control character or space, so it can never leave the site.
fn is_local_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && path.chars().count() <= MAX_RETURN_CHARS
        && !path
            .chars()
            .any(|c| c == '\\' || c == '@' || c.is_control() || c.is_whitespace())
}

/// The binding cookie of the login that `state` names, when `state` looks
/// like one the Server issued.
fn binder_name(state: &str) -> Option<String> {
    (state.len() == 64 && state.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("{BINDER_COOKIE}{}", &state[..8]))
}

fn binder_path(app: &AppState) -> String {
    format!("{}{CALLBACK_PATH}", app.base_path())
}

pub fn routes() -> axum::Router<Arc<AppState>> {
    axum::Router::new()
        .route("/api/v1/oidc/login", get(login))
        .route("/api/v1/oidc/callback", get(callback))
        .route("/api/v1/oidc/token", post(redeem))
}

#[derive(Deserialize)]
struct LoginParams {
    r#return: Option<String>,
    loopback: Option<String>,
    code_challenge: Option<String>,
    state: Option<String>,
}

/// The native client's part of a login request, strictly validated.
fn native_of(params: &LoginParams) -> Result<Option<Native>, ApiError> {
    let Some(loopback) = &params.loopback else {
        // the client's PKCE values mean nothing without a loopback
        return if params.code_challenge.is_some() || params.state.is_some() {
            Err(ApiError::invalid_request())
        } else {
            Ok(None)
        };
    };
    let state = params.state.as_deref().unwrap_or("");
    let challenge = params.code_challenge.as_deref().unwrap_or("");
    if params.r#return.is_some()
        || state.is_empty()
        || state.chars().count() > MAX_CLIENT_STATE_CHARS
        || !is_pkce_challenge(challenge)
    {
        return Err(ApiError::invalid_request());
    }
    let loopback = loopback_url(loopback).ok_or_else(ApiError::invalid_request)?;
    Ok(Some(Native {
        loopback,
        state: state.to_string(),
        challenge: challenge.to_string(),
    }))
}

async fn login(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: HeaderMap,
    Query(params): Query<LoginParams>,
) -> Result<Response, ApiError> {
    let oidc = app.oidc().ok_or_else(ApiError::not_found)?;
    let native = native_of(&params)?;
    let return_path = params.r#return.unwrap_or_else(|| "/".into());
    if !is_local_path(&return_path) {
        return Err(ApiError::invalid_request());
    }
    let now = app.clock.now();
    let browser = native.is_none();
    let discovery = match oidc.discover(now).await {
        Ok(found) => found,
        Err(f) => {
            let client = app.client_ip(via, peer.ip(), &headers);
            let error = refuse(&app, client, *f);
            return if browser {
                Ok(to_web_ui(&app, error.code()))
            } else {
                Err(error)
            };
        }
    };
    let (state, nonce, verifier, binder) = (
        random_token(),
        random_token(),
        random_token(),
        random_token(),
    );
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let redirect = oidc.redirect_for(&app, via, peer.ip(), &headers);
    let mut url = discovery.authorization_endpoint.clone();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &oidc.settings.client_id)
        .append_pair("redirect_uri", &redirect)
        .append_pair("scope", &oidc.settings.scope())
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    let pending = Pending {
        client: client_key(&app, via, peer, &headers),
        seq: oidc
            .next_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        binder_hash: hash_secret(&binder),
        nonce,
        verifier,
        return_path,
        redirect,
        native,
        expires: now + PENDING_TTL,
    };
    if let Err(full) = oidc.add_pending(&state, pending, now) {
        return if browser {
            Ok(to_web_ui(&app, "too_many_logins"))
        } else {
            Err(
                ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_logins")
                    .with_retry_after(full.retry_after),
            )
        };
    }
    let cookie = app.cookie_named(
        &binder_name(&state).expect("a generated state is a binder name"),
        &binder,
        PENDING_TTL,
        &binder_path(&app),
        SameSite::Lax,
    );
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(url.as_str())).into_response())
}

#[derive(Deserialize)]
struct CallbackParams {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: HeaderMap,
    Query(params): Query<CallbackParams>,
) -> Result<Response, ApiError> {
    let oidc = app.oidc().ok_or_else(ApiError::not_found)?;
    let cookie_name = params.state.as_deref().and_then(binder_name);
    let client = app.client_ip(via, peer.ip(), &headers);
    let mut response =
        match sign_in(&app, oidc, &headers, client, cookie_name.as_deref(), params).await {
            Ok(response) => response,
            Err(failure) => refuse(&app, client, *failure).into_response(),
        };
    // the binding cookie is spent with its state, whatever the outcome
    if let Some(name) = cookie_name {
        response.headers_mut().append(
            header::SET_COOKIE,
            app.cookie_named(&name, "", 0, &binder_path(&app), SameSite::Lax),
        );
    }
    Ok(response)
}

async fn sign_in(
    app: &AppState,
    oidc: &Oidc,
    headers: &HeaderMap,
    client: IpAddr,
    cookie_name: Option<&str>,
    params: CallbackParams,
) -> Result<Response, Failure> {
    let now = app.clock.now();
    let state = params.state.as_deref().unwrap_or("");
    let binder = cookie_name.and_then(|name| cookie_value(headers, name));
    let mut pending = oidc.take_pending(state, binder, now)?;
    let native = pending.native.take();
    let identified = identify(app, oidc, client, &pending, params, now).await;
    match native {
        None => match identified {
            Ok(who) => start_session(app, client, &pending, who, now),
            // the browser goes back to the web UI, which says what went wrong
            Err(failure) => Ok(back_to_web_ui(app, client, *failure)),
        },
        Some(native) => Ok(hand_back(app, oidc, client, native, identified, now)),
    }
}

/// A failed browser sign-in: the same log line and audit record as ever, then
/// the browser goes to the web UI's start page with the error code.
fn back_to_web_ui(app: &AppState, client: IpAddr, failure: Refusal) -> Response {
    let error = refuse(app, client, failure);
    to_web_ui(app, error.code())
}

/// The browser's redirect to the web UI's start page, which explains `code`.
fn to_web_ui(app: &AppState, code: &str) -> Response {
    handed_back(&format!("{}/?sign-in-error={code}", app.base_path()))
}

/// A native client's browser always goes back to it, with the handoff code
/// or the error.
fn hand_back(
    app: &AppState,
    oidc: &Oidc,
    client: IpAddr,
    native: Native,
    identified: Result<Identified, Failure>,
    now: u64,
) -> Response {
    let mut target = native.loopback;
    match identified {
        Ok(who) => {
            signed_in(app, &who, client, Some("for a native client"));
            let code = oidc.add_handoff(
                Handoff {
                    username: who.username,
                    challenge: native.challenge,
                    expires: now + HANDOFF_TTL,
                },
                now,
            );
            target.query_pairs_mut().append_pair("code", &code);
        }
        Err(failure) => {
            let error = refuse(app, client, *failure);
            target.query_pairs_mut().append_pair("error", error.code());
        }
    }
    target.query_pairs_mut().append_pair("state", &native.state);
    handed_back(target.as_str())
}

/// Records a successful OIDC sign-in.
fn signed_in(app: &AppState, who: &Identified, client: IpAddr, detail: Option<&str>) {
    let username = who.username.as_str();
    let sentence = who.by_group.as_ref().map(AdminByGroup::sentence);
    let detail = match (&sentence, detail) {
        (Some(by), Some(d)) => Some(format!("{by}; {d}")),
        (Some(by), None) => Some(by.clone()),
        (None, d) => d.map(str::to_string),
    };
    if let Some(by) = &sentence {
        tracing::info!("Sign-in: {by}");
    }
    app.log_sign_in(username, "OIDC");
    let record = app
        .new_record(
            Actor::Oidc(username.to_string()),
            "sign_in",
            "oidc",
            Outcome::Success,
        )
        .client_ip(client);
    app.audit_record(match detail {
        Some(d) => record.detail(d),
        None => record,
    });
}

/// A redirect of the browser away from this response (to a native client's
/// loopback URL, or back to the web UI), never cached and without a referrer.
fn handed_back(target: &str) -> Response {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Redirect::to(target),
    )
        .into_response()
}

/// Who an OIDC sign-in is.
struct Identified {
    username: String,
    /// The raw ID token (a credential: kept only with the session).
    id_token: String,
    /// Set when the sign-in is the Admin by the admin group.
    by_group: Option<AdminByGroup>,
}

/// Which provider account and group made a sign-in the Admin.
struct AdminByGroup {
    group: String,
    sub: String,
    preferred_username: Option<String>,
}

impl AdminByGroup {
    /// The provider account to show beside the Admin: its
    /// `preferred_username`, else its `sub`.
    fn account(&self) -> &str {
        self.preferred_username.as_deref().unwrap_or(&self.sub)
    }

    /// One line for the log and the audit; values are quoted and escaped
    /// (`{:?}`), so a name cannot fake text or break the line.
    fn sentence(&self) -> String {
        let mut text = format!(
            "the Admin through OIDC: member of group {:?}, sub {:?}",
            self.group, self.sub
        );
        if let Some(p) = &self.preferred_username {
            text.push_str(&format!(", preferred_username {p:?}"));
        }
        text
    }
}

/// The ID token's text claim `claim`, cut short for the log.
fn claim_text(claims: &Value, claim: &str) -> Option<String> {
    claims
        .get(claim)
        .and_then(Value::as_str)
        .map(|v| v.chars().take(100).collect())
}

/// Whether the token's `groups` claim (an array of strings) names `group`.
fn in_group(claims: &Value, group: &str) -> bool {
    !group.is_empty()
        && claims
            .get("groups")
            .and_then(Value::as_array)
            .is_some_and(|all| all.iter().any(|g| g.as_str() == Some(group)))
}

/// Everything after the provider's callback up to knowing the User: the
/// code exchange, the ID token checks and the mapping to a locate64 User
/// (created on first sign-in when allowed, and recorded as such).
async fn identify(
    app: &AppState,
    oidc: &Oidc,
    client: IpAddr,
    pending: &Pending,
    params: CallbackParams,
    now: u64,
) -> Result<Identified, Failure> {
    if let Some(error) = params.error {
        return Err(fail(
            StatusCode::UNAUTHORIZED,
            "oidc_denied",
            // the provider's own code, e.g. access_denied; not user text
            format!(
                "the provider refused the sign-in: {}",
                error.chars().take(60).collect::<String>()
            ),
        ));
    }
    let code = params
        .code
        .filter(|c| !c.is_empty())
        .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "invalid_request", "no code").unaudited())?;
    let discovery = oidc.discover(now).await?;
    let token = oidc
        .exchange(&discovery, &code, &pending.verifier, &pending.redirect)
        .await?;
    let expect = Expect {
        issuer: &oidc.settings.issuer,
        client_id: &oidc.settings.client_id,
        nonce: &pending.nonce,
        now,
    };
    let keys = oidc.keys(&discovery, now, false).await?;
    let mut verified = jwt::verify_id_token(&token, &keys.keys, &expect);
    if verified == Err(JwtError::UnknownKey) {
        let keys = oidc.keys(&discovery, now, true).await?;
        verified = jwt::verify_id_token(&token, &keys.keys, &expect);
        // the fetch failed, so the key may be one the Server could not see
        if let (Err(JwtError::UnknownKey), Some(reason)) = (&verified, keys.fetch_failed) {
            return Err(provider_down(reason));
        }
    }
    let claims = verified.map_err(|e| {
        let reason = match e {
            JwtError::UnknownKey => "the token names an unknown key",
            JwtError::Invalid(why) => why,
        };
        fail(StatusCode::UNAUTHORIZED, "oidc_token_invalid", reason)
    })?;
    // a group the operator assigned at the provider is trusted; a name never is
    let group = &oidc.settings.admin_group;
    if in_group(&claims, group) {
        let by = AdminByGroup {
            group: group.clone(),
            sub: claim_text(&claims, "sub").unwrap_or_default(),
            preferred_username: claim_text(&claims, "preferred_username"),
        };
        // the setup page comes first: no way around the setup token
        if !app.store.admin_has_password().map_err(store_failed)? {
            return Err(fail(
                StatusCode::FORBIDDEN,
                "oidc_setup_required",
                format!(
                    "the Admin has no password yet, finish the setup first ({})",
                    by.sentence()
                ),
            )
            .by(ADMIN));
        }
        return Ok(Identified {
            username: ADMIN.to_string(),
            id_token: token,
            by_group: Some(by),
        });
    }
    let name = mapped_name(&claims, oidc.settings.claim())?;
    let user = app
        .store
        .external_user(&name, oidc.settings.auto_create)
        .map_err(store_failed)?
        .ok_or_else(|| {
            fail(
                StatusCode::FORBIDDEN,
                "oidc_user_not_allowed",
                format!("`{name}` is unknown, disabled or not a valid User name"),
            )
            .by(&name)
        })?;
    let username = user.name;
    if user.created {
        app.audit_record(
            app.new_record(
                Actor::Oidc(username.clone()),
                "user.create",
                &username,
                Outcome::Success,
            )
            .client_ip(client)
            .detail("created on first sign-in through OIDC"),
        );
        app.config_changed(ConfigPart::Users, None, Audience::Admins);
    }
    Ok(Identified {
        username,
        id_token: token,
        by_group: None,
    })
}

/// The cookie session of a browser sign-in.
fn start_session(
    app: &AppState,
    client: IpAddr,
    pending: &Pending,
    who: Identified,
    now: u64,
) -> Result<Response, Failure> {
    app.store
        .purge_expired_sessions(now)
        .map_err(store_failed)?;
    let secret = random_token();
    app.store
        .create_oidc_session(
            &who.username,
            &hash_secret(&secret),
            now + SESSION_LIFETIME,
            &who.id_token,
            who.by_group.as_ref().map(AdminByGroup::account),
        )
        .map_err(store_failed)?;
    signed_in(app, &who, client, None);
    let target = format!("{}{}", app.base_path(), pending.return_path);
    let mut response = landing_page(&target);
    response
        .headers_mut()
        .append(header::SET_COOKIE, app.cookie(&secret, SESSION_LIFETIME));
    Ok(response)
}

#[derive(Deserialize)]
struct RedeemBody {
    code: String,
    #[serde(default)]
    code_verifier: String,
    token_name: String,
}

/// Trades a handoff code and the PKCE verifier for an API token.
async fn redeem(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: HeaderMap,
    ApiJson(body): ApiJson<RedeemBody>,
) -> Result<Response, ApiError> {
    let oidc = app.oidc().ok_or_else(ApiError::not_found)?;
    let invalid = || ApiError::new(StatusCode::BAD_REQUEST, "invalid_grant");
    // checked before the code is spent on purpose: a bad name must not burn it
    if checked_name(&body.token_name).is_none() {
        return Err(ApiError::invalid_request());
    }
    let now = app.clock.now();
    let handoff = oidc
        .take_handoff(&body.code, &body.code_verifier, now)
        .ok_or_else(invalid)?;
    // the User may have been disabled since the callback
    app.store
        .external_user(&handoff.username, false)?
        .ok_or_else(invalid)?;
    let requester = Requester {
        actor: Actor::Oidc(handoff.username.clone()),
        client_ip: Some(app.client_ip(via, peer.ip(), &headers)),
        via: None,
    };
    let (info, secret) = mint_api_token(&app, &requester, &handoff.username, &body.token_name)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "username": handoff.username,
            "token_id": info.id,
            "token": secret,
        })),
    )
        .into_response())
}

/// Some providers send `email_verified` as the text `"true"`.
fn email_verified(claims: &Value) -> bool {
    match claims.get("email_verified") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

/// The locate64 User name an ID token's claim gives.
fn mapped_name(claims: &Value, claim: &str) -> Result<String, Failure> {
    let bad = |why: String| fail(StatusCode::FORBIDDEN, "oidc_user_not_allowed", why);
    let name = claims
        .get(claim)
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .ok_or_else(|| bad(format!("the token has no text claim `{claim}`")))?;
    // an address the provider has not verified proves nothing
    if claim == "email" && !email_verified(claims) {
        return Err(bad("the email address is not verified".into()).by(name));
    }
    // a name never makes the Admin (only the admin group does): it may be
    // one that a provider's directory hands out
    if name == ADMIN {
        return Err(bad(
            "the name `admin` never signs in as the Admin (only the admin group does)".into(),
        )
        .by(name));
    }
    Ok(name.to_string())
}

/// Logs why a sign-in failed (never a token or secret) and gives the
/// browser the bare error.
fn refuse(app: &AppState, client: IpAddr, failure: Refusal) -> ApiError {
    tracing::warn!("OIDC sign-in refused: {}", failure.reason);
    let actor = match failure.audit {
        Audit::Not => None,
        Audit::Anonymous => Some(Actor::Anonymous),
        Audit::By(name) => Some(Actor::Attempted(name.into())),
    };
    if let Some(actor) = actor {
        app.audit_record(
            app.new_record(actor, "sign_in", "oidc", Outcome::Failure)
                .client_ip(client)
                .detail(failure.reason.to_string()),
        );
    }
    failure.error
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_handoff_store_evicts_the_earliest_to_expire() {
        let oidc = Oidc::new(
            OidcSettings {
                issuer: "https://issuer.example".into(),
                client_id: "c".into(),
                external_url: Some("https://files.example".into()),
                ..OidcSettings::default()
            },
            &crate::BasePath::parse("").unwrap(),
        )
        .unwrap();
        let handoff = |expires| Handoff {
            username: "alice".into(),
            challenge: String::new(),
            expires,
        };
        let first = oidc.add_handoff(handoff(100), 0);
        for i in 1..MAX_HANDOFFS {
            oidc.add_handoff(handoff(100 + i as u64), 0);
        }
        assert_eq!(oidc.handoffs.lock().unwrap().len(), MAX_HANDOFFS);
        let last = oidc.add_handoff(handoff(5000), 0);
        let all = oidc.handoffs.lock().unwrap();
        assert_eq!(all.len(), MAX_HANDOFFS);
        assert!(!all.contains_key(&hash_secret(&first)));
        assert!(all.contains_key(&hash_secret(&last)));
    }
}
