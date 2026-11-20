//! Who is making a request: bearer API tokens, session cookies and the CSRF
//! header, plus the helpers for secrets and the session cookie.
use crate::api::AppState;
use crate::error::ApiError;
use crate::store::hash_secret;
use axum::extract::FromRequestParts;
use axum::http::{HeaderValue, Method, StatusCode, header, request::Parts};
use rand::RngExt;
use std::sync::Arc;

/// The session cookie's name.
pub const SESSION_COOKIE: &str = "locate64_session";
/// The header a cookie-authenticated unsafe request must carry (any
/// non-empty value). A cross-site request cannot add a custom header
/// without a CORS preflight, which the Server never approves.
const CSRF_HEADER: &str = "x-locate64-csrf";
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
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={value}; Path={path}; HttpOnly; SameSite=Strict{secure}; Max-Age={max_age}"
    ))
    .expect("cookie characters are valid")
}

/// The secret a request presents.
pub enum Credential {
    /// An API token from the `Authorization` header (empty when the header
    /// is not a usable bearer one, which never matches a token).
    Bearer(String),
    /// A session cookie's value.
    Session(String),
    /// Nothing.
    None,
}

impl Credential {
    /// A bearer token wins when an `Authorization` header is sent, so a bad
    /// one is a 401 and never falls back to a cookie.
    fn of(parts: &Parts) -> Credential {
        if let Some(value) = parts.headers.get(header::AUTHORIZATION) {
            let token = value
                .to_str()
                .ok()
                .and_then(|v| v.split_once(' '))
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
                .map(|(_, token)| token.trim().to_string());
            return Credential::Bearer(token.unwrap_or_default());
        }
        parts
            .headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| *name == SESSION_COOKIE)
            .map_or(Credential::None, |(_, v)| {
                Credential::Session(v.to_string())
            })
    }
}

/// The signed-in user and the credential they used. Extracted from the
/// request head, so it runs (and fails with the shared 401) before any body
/// is read. A session cookie additionally needs the CSRF header on every
/// unsafe method; bearer requests are exempt.
pub struct AuthUser {
    pub username: String,
    pub credential: Credential,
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

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<AppState>) -> Result<Self, ApiError> {
        let credential = Credential::of(parts);
        let username = match &credential {
            Credential::Bearer(token) => app.store.api_token_user(&hash_secret(token))?,
            Credential::Session(secret) => {
                let user = app
                    .store
                    .session_user(&hash_secret(secret), app.clock.now())?;
                if user.is_some() && !is_safe(&parts.method) && !has_csrf_header(parts) {
                    return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_header_required"));
                }
                user
            }
            Credential::None => None,
        };
        username
            .map(|username| AuthUser {
                username,
                credential,
            })
            .ok_or_else(ApiError::unauthenticated)
    }
}
