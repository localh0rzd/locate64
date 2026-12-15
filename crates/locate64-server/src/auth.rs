//! Who is making a request: bearer API tokens, session cookies and the CSRF
//! header, plus the helpers for secrets and the session cookie.
use crate::api::AppState;
use crate::audit::{Actor, AuditRecord, Kind, Outcome, Requester};
use crate::error::ApiError;
use crate::events::{Audience, ConfigPart};
use crate::store::{GUEST, hash_secret};
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts};
use rand::RngExt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// The session cookie's name.
pub const SESSION_COOKIE: &str = "locate64_session";
/// The header a cookie-authenticated unsafe request must carry (any
/// non-empty value). A cross-site request cannot add a custom header
/// without a CORS preflight, which the Server never approves.
pub(crate) const CSRF_HEADER: &str = "x-locate64-csrf";
/// A session lasts this long, in seconds.
pub const SESSION_LIFETIME: u64 = 30 * 86_400;
/// The longest user name or token name accepted, in characters.
pub const MAX_NAME_CHARS: usize = 200;

/// A user-chosen name (of a token, a Saved search): trimmed, non-empty and
/// at most [`MAX_NAME_CHARS`] characters. `None` when it is not acceptable.
pub fn checked_name(name: &str) -> Option<&str> {
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= MAX_NAME_CHARS).then_some(name)
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn random_token() -> String {
    let bytes: [u8; 32] = rand::rng().random();
    to_hex(&bytes)
}

/// The `Set-Cookie` value of the session cookie; `max_age` 0 clears it.
///
/// `Secure` is set when the Server terminates TLS; behind a proxy that does
/// it, the browser sees HTTPS but the Server cannot, so it leaves it out.
/// The cookie is scoped to the base path (`/` when there is none).
pub fn session_cookie_header(
    value: &str,
    max_age: u64,
    secure: bool,
    base_path: &str,
) -> HeaderValue {
    let path = if base_path.is_empty() { "/" } else { base_path };
    cookie_header(
        SESSION_COOKIE,
        value,
        max_age,
        secure,
        path,
        SameSite::Strict,
    )
}

/// A cookie's `SameSite` mode.
#[derive(Clone, Copy)]
pub enum SameSite {
    Strict,
    /// For cookies a cross-site navigation must bring along (the OIDC
    /// callback).
    Lax,
}

/// A `Set-Cookie` value: HttpOnly, with the given path and `SameSite` mode.
pub fn cookie_header(
    name: &str,
    value: &str,
    max_age: u64,
    secure: bool,
    path: &str,
    same_site: SameSite,
) -> HeaderValue {
    let same_site = match same_site {
        SameSite::Strict => "Strict",
        SameSite::Lax => "Lax",
    };
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{name}={value}; Path={path}; HttpOnly; SameSite={same_site}{secure}; Max-Age={max_age}"
    ))
    .expect("cookie characters are valid")
}

/// The value of the cookie `name` among a request's `Cookie` headers.
pub fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v)
}

/// The secret a request presents.
pub enum Credential {
    /// An API token from the `Authorization` header (empty when the header
    /// is not a usable bearer one, which never matches a token).
    Bearer(String),
    /// A session cookie's value.
    Session(String),
    /// The User's name from the trusted auth header, sent by a trusted
    /// proxy.
    Header(String),
    /// The User whom the Cloudflare Access token's `email` names, when no
    /// bearer token or session signed the request in (tunnel port only).
    CloudflareAccess(String),
    /// The trusted auth header is there but unusable (several values, not
    /// text): never signs anybody in.
    Refused,
    /// Nothing.
    None,
}

impl Credential {
    /// How an outside party signed the request in, for audit records.
    pub(crate) fn via(&self) -> Option<&'static str> {
        match self.sign_in_kind() {
            kind @ ("trusted_header" | "cloudflare_access") => Some(kind),
            _ => None,
        }
    }

    /// How the request is signed in: `session`, `token`, `trusted_header`
    /// or `cloudflare_access`.
    pub(crate) fn sign_in_kind(&self) -> &'static str {
        match self {
            Credential::CloudflareAccess(_) => "cloudflare_access",
            Credential::Bearer(_) => "token",
            Credential::Header(_) => "trusted_header",
            Credential::Session(_) | Credential::Refused | Credential::None => "session",
        }
    }

    /// A bearer token wins when an `Authorization` header is sent, so a bad
    /// one is a 401 and never falls back to a cookie. Next comes the
    /// trusted auth header, when the peer may use it: its proxy has already
    /// signed the User in, and a header naming nobody known is a 401 as
    /// well. An empty header counts as absent. From any other peer the
    /// header is not looked at. Where the trusted header is in use, an
    /// `Authorization` of another scheme (a proxy may forward `Basic`) is
    /// not a bearer attempt and is ignored.
    fn of(parts: &Parts, app: &AppState) -> Credential {
        let from_header = Credential::trusted_header(parts, app);
        if let Some(value) = parts.headers.get(header::AUTHORIZATION) {
            let token = value
                .to_str()
                .ok()
                .and_then(|v| v.split_once(' '))
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
                .map(|(_, token)| token.trim().to_string());
            match token {
                Some(token) => return Credential::Bearer(token),
                None if from_header.is_none() => return Credential::Bearer(String::new()),
                None => {}
            }
        }
        if let Some(credential) = from_header {
            return credential;
        }
        cookie_value(&parts.headers, SESSION_COOKIE)
            .map_or(Credential::None, |v| Credential::Session(v.to_string()))
    }
}

impl Credential {
    /// The trusted auth header's credential: `None` when header auth is
    /// off, the peer is not a trusted proxy, or the header is absent or
    /// empty.
    fn trusted_header(parts: &Parts, app: &AppState) -> Option<Credential> {
        let name = app.header_auth().header_name()?;
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>()?.0;
        // never on the tunnel port, whoever its peer is
        let via = crate::tunnel::ViaTunnel::of(&parts.extensions);
        if !app.peer_is_trusted_proxy(via, peer.ip()) {
            return None;
        }
        let mut values = parts.headers.get_all(name).iter();
        match (values.next(), values.next()) {
            (None, _) => None,
            (Some(v), None) if v.as_bytes().is_empty() => None,
            (Some(v), None) => Some(match std::str::from_utf8(v.as_bytes()) {
                Ok(name) => Credential::Header(name.to_string()),
                Err(_) => Credential::Refused,
            }),
            (Some(_), Some(_)) => Some(Credential::Refused),
        }
    }
}

/// The signed-in user and the credential they used. Extracted from the
/// request head, so it runs (and fails with the shared 401) before any body
/// is read. A session cookie additionally needs the CSRF header on every
/// unsafe method; bearer requests are exempt.
pub struct AuthUser {
    pub username: String,
    pub credential: Credential,
    /// The client's address (behind a trusted proxy, the one it forwards);
    /// `None` without connection info.
    pub client_ip: Option<IpAddr>,
}

impl AuthUser {
    /// Who this User is and from where, for records and Updates.
    pub(crate) fn requester(&self) -> Requester {
        Requester {
            actor: Actor::User(self.username.clone()),
            client_ip: self.client_ip,
            via: self.credential.via(),
        }
    }

    /// An audit record of an action by this User, from this address.
    pub(crate) fn record(&self, app: &AppState, action: &'static str, target: &str) -> AuditRecord {
        app.record_by(&self.requester(), action, target)
    }
}

/// The client's address (behind a trusted proxy, the one it forwards);
/// `None` without connection info.
fn client_ip_of(parts: &Parts, app: &AppState) -> Option<IpAddr> {
    parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| {
        let via = crate::tunnel::ViaTunnel::of(&parts.extensions);
        app.client_ip(via, c.0.ip(), &parts.headers)
    })
}

fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn has_csrf_header(parts: &Parts) -> bool {
    parts
        .headers
        .get(CSRF_HEADER)
        .is_some_and(|v| !v.as_bytes().is_empty())
}

/// How a request is signed in through something outside locate64 itself:
/// the trusted auth header or Cloudflare Access.
struct ExternalSignIn {
    actor: fn(String) -> Actor,
    /// The record target and the name of the method in `via`.
    method: &'static str,
    kind: Kind,
    /// "the trusted header", "Cloudflare Access".
    through: &'static str,
    /// The debug line's wording.
    log_as: &'static str,
    seen: fn(String) -> crate::api::Seen,
    /// Whether the Admin is never signed in this way.
    never_admin: bool,
}

const TRUSTED_HEADER: ExternalSignIn = ExternalSignIn {
    actor: Actor::TrustedHeader,
    method: "trusted_header",
    kind: Kind::HeaderSignIn,
    through: "the trusted header",
    log_as: "auth header",
    seen: crate::api::Seen::Header,
    never_admin: false,
};

const CLOUDFLARE_ACCESS: ExternalSignIn = ExternalSignIn {
    actor: Actor::CloudflareAccess,
    method: "cloudflare_access",
    kind: Kind::CloudflareAccessSignIn,
    through: "Cloudflare Access",
    log_as: "Cloudflare Access",
    seen: crate::api::Seen::CloudflareAccessSignIn,
    never_admin: true,
};

/// Signs in the User an outside party vouches for by `name`: created on
/// first sight when `auto_create` is on (and audited), refused (and audited,
/// at most once a minute per name) when unknown or disabled.
fn external_sign_in(
    app: &AppState,
    how: &ExternalSignIn,
    name: &str,
    auto_create: bool,
    client_ip: Option<IpAddr>,
) -> Result<Option<String>, ApiError> {
    // the Admin signs in with the password, never by a name a directory hands out
    let found = if how.never_admin && name.eq_ignore_ascii_case(crate::store::ADMIN) {
        None
    } else {
        app.store.external_user(name, auto_create)?
    };
    if let Some(user) = found.as_ref().filter(|u| u.created) {
        app.audit_record(
            app.new_record(
                (how.actor)(user.name.clone()),
                "user.create",
                &user.name,
                Outcome::Success,
            )
            .maybe_client_ip(client_ip)
            .detail(format!("created on first sign-in through {}", how.through)),
        );
        app.config_changed(ConfigPart::Users, None, Audience::Admins);
    }
    if found.is_none() {
        // the party vouches for a name that may not sign in:
        // one record a minute per name
        let key = format!("name:{}", name.to_lowercase());
        if app.should_audit(how.kind, &[key], 60) {
            app.audit_record(
                app.new_record(
                    (how.actor)(name.to_string()),
                    "sign_in",
                    how.method,
                    Outcome::Failure,
                )
                .maybe_client_ip(client_ip)
                .detail("unknown or disabled User"),
            );
        }
    }
    if let Some(user) = &found
        && app.debug_first_seen((how.seen)(user.name.clone()))
    {
        app.log_sign_in(&user.name, how.log_as);
    }
    Ok(found.map(|u| u.name))
}

/// What the request's Cloudflare Access token says about the User.
enum CloudflareAccessUser {
    /// No token identity, or one without an `email`: it names nobody.
    Nobody,
    /// It names an `email` that no User may sign in as.
    Refused,
    User(String),
}

/// The User the request's Cloudflare Access token names by its `email`. Only
/// the gate of the tunnel port puts the identity on a request.
fn cloudflare_access_user(
    parts: &Parts,
    app: &AppState,
    client_ip: Option<IpAddr>,
) -> Result<CloudflareAccessUser, ApiError> {
    let (Some(access), Some(identity)) = (
        app.cloudflare_access(),
        parts
            .extensions
            .get::<crate::cf_access::CloudflareAccessIdentity>(),
    ) else {
        return Ok(CloudflareAccessUser::Nobody);
    };
    let Some(name) = identity.email.as_deref() else {
        return Ok(CloudflareAccessUser::Nobody);
    };
    Ok(
        match external_sign_in(
            app,
            &CLOUDFLARE_ACCESS,
            name,
            access.auto_create(),
            client_ip,
        )? {
            Some(user) => CloudflareAccessUser::User(user),
            None => CloudflareAccessUser::Refused,
        },
    )
}

/// The outcome of looking at a request's credentials.
struct Identity {
    username: Option<String>,
    credential: Credential,
    client_ip: Option<IpAddr>,
    /// Cloudflare Access named a User who may not sign in: a 401, never
    /// the Guest.
    refused: bool,
}

/// Who a request is: the one place that decides how each credential is
/// looked up, which need the CSRF header, and where Cloudflare Access
/// comes in (after a bearer token and a valid session, also when the
/// session is stale or missing).
fn identify(
    parts: &Parts,
    app: &AppState,
    mut credential: Credential,
) -> Result<Identity, ApiError> {
    let client_ip = client_ip_of(parts, app);
    let mut username = match &credential {
        Credential::Bearer(token) => app.store.api_token_user(&hash_secret(token))?,
        Credential::Session(secret) => app
            .store
            .session_user(&hash_secret(secret), app.clock.now())?,
        Credential::Header(name) => external_sign_in(
            app,
            &TRUSTED_HEADER,
            name,
            app.header_auth().auto_create(),
            client_ip,
        )?,
        Credential::CloudflareAccess(_) | Credential::Refused | Credential::None => None,
    };
    let mut refused = false;
    // a stale or missing session does not block the User Cloudflare Access
    // names; a bearer token that failed is final
    if username.is_none() && matches!(credential, Credential::Session(_) | Credential::None) {
        match cloudflare_access_user(parts, app, client_ip)? {
            CloudflareAccessUser::User(name) => {
                credential = Credential::CloudflareAccess(name.clone());
                username = Some(name);
            }
            CloudflareAccessUser::Refused => refused = true,
            CloudflareAccessUser::Nobody => {}
        }
    }
    // a browser sends a cookie or the proxy's sign-in along by itself,
    // so those need the CSRF header on unsafe methods; bearer does not
    let ambient = matches!(
        credential,
        Credential::Session(_) | Credential::Header(_) | Credential::CloudflareAccess(_)
    );
    if username.is_some() && ambient && !is_safe(&parts.method) && !has_csrf_header(parts) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_header_required"));
    }
    if let Some(username) = &username {
        app.log_access(username);
    }
    Ok(Identity {
        username,
        credential,
        client_ip,
        refused,
    })
}

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<AppState>) -> Result<Self, ApiError> {
        let credential = Credential::of(parts, app);
        let identity = identify(parts, app, credential)?;
        identity
            .username
            .map(|username| AuthUser {
                username,
                credential: identity.credential,
                client_ip: identity.client_ip,
            })
            .ok_or_else(ApiError::unauthenticated)
    }
}

/// Whose Rule set, results and streams a request works with: a User, or the
/// Guest. Kept as a type of its own so the two cannot be mixed up, and the
/// Guest's reserved store id never reaches a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Principal {
    User(String),
    Guest,
}

impl Principal {
    /// The id the store keys the principal's rules and results by.
    pub(crate) fn owner(&self) -> &str {
        match self {
            Principal::User(name) => name,
            Principal::Guest => GUEST,
        }
    }

    /// What an audit line of a change to this principal's own things (its
    /// Access rules) names as its target; for the Guest, with
    /// [`AuditRecord::guest_target`] set, since no User name is reserved.
    pub(crate) fn audit_target(&self) -> &str {
        match self {
            Principal::User(name) => name,
            Principal::Guest => "guest",
        }
    }

    pub(crate) fn actor(&self) -> Actor {
        match self {
            Principal::User(name) => Actor::User(name.clone()),
            Principal::Guest => Actor::Guest,
        }
    }
}

/// Who a request is for the endpoints a Guest may use (search, events, the
/// Databases list, content): the signed-in User, or the Guest when guest
/// access is on and the request carries no credentials at all. Bad
/// credentials are a 401 and never fall back to the Guest.
pub struct Viewer {
    pub principal: Principal,
    pub credential: Credential,
    pub client_ip: Option<IpAddr>,
}

impl Viewer {
    /// The id the store keys this Viewer's rules and results by.
    pub(crate) fn owner(&self) -> &str {
        self.principal.owner()
    }

    /// What per-User limits (running searches, open streams) count this
    /// Viewer as: the User's name, or for the Guest the client's address,
    /// keyed as sign-in limiting keys it, so one visitor cannot use up
    /// every Guest's share.
    pub(crate) fn pool_key(&self) -> String {
        match (&self.principal, self.client_ip) {
            (Principal::User(name), _) => format!("user:{name}"),
            (Principal::Guest, Some(ip)) => format!("guest:{}", crate::ratelimit::key_of(ip)),
            (Principal::Guest, None) => "guest:".to_string(),
        }
    }

    /// Who this is and from where, for records.
    pub(crate) fn requester(&self) -> Requester {
        Requester {
            actor: self.principal.actor(),
            client_ip: self.client_ip,
            via: self.credential.via(),
        }
    }
}

impl From<AuthUser> for Viewer {
    fn from(user: AuthUser) -> Viewer {
        Viewer {
            principal: Principal::User(user.username),
            credential: user.credential,
            client_ip: user.client_ip,
        }
    }
}

impl FromRequestParts<Arc<AppState>> for Viewer {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<AppState>) -> Result<Self, ApiError> {
        let credential = Credential::of(parts, app);
        let no_credential = matches!(credential, Credential::None);
        let identity = identify(parts, app, credential)?;
        if let Some(username) = identity.username {
            return Ok(Viewer {
                principal: Principal::User(username),
                credential: identity.credential,
                client_ip: identity.client_ip,
            });
        }
        // bad credentials, and a User Cloudflare Access named who may not
        // sign in, are a 401 and never fall back to the Guest
        if !no_credential || identity.refused || !app.store.guest_access()? {
            return Err(ApiError::unauthenticated());
        }
        let client_ip = identity.client_ip;
        let viewer = Viewer {
            principal: Principal::Guest,
            credential: Credential::None,
            client_ip,
        };
        // the Access line is once per Server process (the Guest is one
        // principal); the request line is once per visitor
        if app.debug_first_seen(crate::api::Seen::Guest(viewer.pool_key())) {
            tracing::debug!(
                "Guest request from {}",
                client_ip.map_or("an unknown address".to_string(), |ip| ip.to_string())
            );
        }
        app.log_access(crate::store::GUEST);
        Ok(viewer)
    }
}
