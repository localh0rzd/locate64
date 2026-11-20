//! Optional OpenID Connect sign-in: the authorization-code flow with PKCE
//! (S256), `state` and `nonce`, ending in the same cookie session as the
//! built-in sign-in.
//!
//! Routes (under the base path): `GET /api/v1/oidc/login[?return=/path]`
//! sends the browser to the provider; `GET /api/v1/oidc/callback` is where
//! the provider sends it back.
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

use crate::api::{AppState, Shared};
use crate::audit::{Actor, Outcome};
use crate::auth::{SESSION_LIFETIME, SameSite, cookie_value, random_token};
use crate::error::ApiError;
use crate::jwt::{self, Expect, Jwk, JwtError};
use crate::outbound::Outbound;
use crate::store::{ADMIN, hash_secret};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::Value;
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
/// The provider's key set is fetched again for an unknown key at most this
/// often, and in any case after [`JWKS_TTL`].
const JWKS_MIN_REFETCH: u64 = 30;
const JWKS_TTL: u64 = 3600;
/// The longest return path accepted.
const MAX_RETURN_CHARS: usize = 512;
const BINDER_COOKIE: &str = "locate64_oidc_";
const CALLBACK_PATH: &str = "/api/v1/oidc/callback";

/// The OIDC provider and how its Users map to locate64 Users. OIDC is off
/// unless an issuer is set.
#[derive(Clone, Default)]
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
    /// Create a User on first sign-in when none has the mapped name.
    pub auto_create: bool,
    /// Allow an `http` issuer and endpoints beyond loopback hosts, which
    /// are always allowed. Everything else must be `https`.
    pub allow_http: bool,
    /// A PEM file of extra CA certificates to trust besides the bundled web
    /// PKI roots, for a provider behind a private CA.
    pub ca_file: Option<PathBuf>,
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
            .field("auto_create", &self.auto_create)
            .field("allow_http", &self.allow_http)
            .field("ca_file", &self.ca_file)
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
    /// The redirect URL the provider sends the browser back to, or what is
    /// wrong with the settings.
    pub fn validate(&self, base_path: &crate::BasePath) -> Result<Url, String> {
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
            (Some(url), _) => http_url(url, "the redirect URL"),
            (None, Some(external)) => {
                let url = http_url(external, "the external URL")?;
                let full = format!(
                    "{}{}{CALLBACK_PATH}",
                    url.as_str().trim_end_matches('/'),
                    base_path.as_str()
                );
                http_url(&full, "the external URL")
            }
            (None, None) => Err("an external URL (or a full redirect URL) is needed".into()),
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
    /// `token_endpoint_auth_methods_supported`, when the provider says.
    auth_methods: Option<Vec<String>>,
}

pub struct Oidc {
    settings: OidcSettings,
    redirect: Url,
    outbound: Outbound,
    pending: Mutex<HashMap<String, Pending>>,
    next_seq: std::sync::atomic::AtomicU64,
    discovery: tokio::sync::Mutex<Option<Discovered>>,
    jwks: tokio::sync::Mutex<Option<(Vec<Jwk>, u64)>>,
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
            next_seq: Default::default(),
            discovery: tokio::sync::Mutex::new(None),
            jwks: tokio::sync::Mutex::new(None),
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
        Ok(Arc::new(Discovery {
            authorization_endpoint: endpoint("authorization_endpoint")?,
            token_endpoint: endpoint("token_endpoint")?,
            jwks_uri: endpoint("jwks_uri")?,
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
    ) -> Result<Vec<Jwk>, Failure> {
        let mut cached = self.jwks.lock().await;
        if let Some((keys, at)) = cached.as_ref() {
            let stale = now >= at + JWKS_TTL || (force && now >= at + JWKS_MIN_REFETCH);
            if !stale {
                return Ok(keys.clone());
            }
        }
        let body = expect_json(self.outbound.get(&discovery.jwks_uri).await, "the key set")?;
        let keys = jwt::parse_jwks(&body).map_err(provider_down)?;
        *cached = Some((keys.clone(), now));
        Ok(keys)
    }

    /// Trades the code for the ID token.
    async fn exchange(
        &self,
        discovery: &Discovery,
        code: &str,
        verifier: &str,
    ) -> Result<String, Failure> {
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", self.redirect.as_str()),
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
fn client_key(app: &AppState, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    crate::ratelimit::key_of(app.trusted_proxies().client_ip(peer.ip(), headers))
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
}

#[derive(Deserialize)]
struct LoginParams {
    r#return: Option<String>,
}

async fn login(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(params): Query<LoginParams>,
) -> Result<Response, ApiError> {
    let oidc = app.oidc().ok_or_else(ApiError::not_found)?;
    let return_path = params.r#return.unwrap_or_else(|| "/".into());
    if !is_local_path(&return_path) {
        return Err(ApiError::invalid_request());
    }
    let now = app.clock.now();
    let discovery = oidc.discover(now).await.map_err(|f| {
        let client = app.trusted_proxies().client_ip(peer.ip(), &headers);
        refuse(&app, client, *f)
    })?;
    let (state, nonce, verifier, binder) = (
        random_token(),
        random_token(),
        random_token(),
        random_token(),
    );
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = discovery.authorization_endpoint.clone();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &oidc.settings.client_id)
        .append_pair("redirect_uri", oidc.redirect.as_str())
        .append_pair("scope", &oidc.settings.scope())
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    let pending = Pending {
        client: client_key(&app, peer, &headers),
        seq: oidc
            .next_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        binder_hash: hash_secret(&binder),
        nonce,
        verifier,
        return_path,
        expires: now + PENDING_TTL,
    };
    oidc.add_pending(&state, pending, now).map_err(|full| {
        ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_logins")
            .with_retry_after(full.retry_after)
    })?;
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
    headers: HeaderMap,
    Query(params): Query<CallbackParams>,
) -> Result<Response, ApiError> {
    let oidc = app.oidc().ok_or_else(ApiError::not_found)?;
    let cookie_name = params.state.as_deref().and_then(binder_name);
    let client = app.trusted_proxies().client_ip(peer.ip(), &headers);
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
    let pending = oidc.take_pending(state, binder, now)?;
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
    let token = oidc.exchange(&discovery, &code, &pending.verifier).await?;
    let expect = Expect {
        issuer: &oidc.settings.issuer,
        client_id: &oidc.settings.client_id,
        nonce: &pending.nonce,
        now,
    };
    let mut keys = oidc.keys(&discovery, now, false).await?;
    let mut verified = jwt::verify_id_token(&token, &keys, &expect);
    if verified == Err(JwtError::UnknownKey) {
        keys = oidc.keys(&discovery, now, true).await?;
        verified = jwt::verify_id_token(&token, &keys, &expect);
    }
    let claims = verified.map_err(|e| {
        let reason = match e {
            JwtError::UnknownKey => "the token names an unknown key",
            JwtError::Invalid(why) => why,
        };
        fail(StatusCode::UNAUTHORIZED, "oidc_token_invalid", reason)
    })?;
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
    }
    app.store
        .purge_expired_sessions(now)
        .map_err(store_failed)?;
    let secret = random_token();
    app.store
        .create_session(&username, &hash_secret(&secret), now + SESSION_LIFETIME)
        .map_err(store_failed)?;
    app.audit_record(
        app.new_record(
            Actor::Oidc(username.clone()),
            "sign_in",
            "oidc",
            Outcome::Success,
        )
        .client_ip(client),
    );
    let target = format!("{}{}", app.base_path(), pending.return_path);
    let mut response = landing_page(&target);
    response
        .headers_mut()
        .append(header::SET_COOKIE, app.cookie(&secret, SESSION_LIFETIME));
    Ok(response)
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
    // the Admin signs in with a password (or the header), never by a name
    // that a provider's directory may hand out
    if name == ADMIN {
        return Err(bad("the Admin cannot sign in through OIDC".into()).by(name));
    }
    Ok(name.to_string())
}

/// Logs why a sign-in failed (never a token or secret) and gives the
/// browser the bare error.
fn refuse(app: &AppState, client: IpAddr, failure: Refusal) -> ApiError {
    (app.log)(&format!("OIDC sign-in refused: {}", failure.reason));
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
