//! An Admin's help for a User who lost a device or is locked out: the
//! User's API tokens and sessions, and one-time sign-in links. Never shows
//! a token, a session secret, a hash or (after creation) a link's value.
use crate::api::{AdminUser, AppState, Shared, admin_protected, start_session, token_json};
use crate::audit::{Actor, Kind, Outcome};
use crate::auth::random_token;
use crate::error::ApiError;
use crate::store::hash_secret;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;

/// How long a sign-in link can be redeemed, in seconds.
pub const SIGN_IN_LINK_TTL: u64 = 15 * 60;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/users/{name}/tokens", get(list_tokens))
        .route("/api/v1/users/{name}/tokens/{id}", delete(revoke_token))
        .route("/api/v1/users/{name}/sign-in-link", post(create_link))
        .route("/api/v1/sign-in/{secret}", get(redeem_link))
        .route("/api/v1/users/{name}/sessions", get(list_sessions))
        .route("/api/v1/users/{name}/sessions/{id}", delete(end_session))
}

/// 404 unless `name` is a User.
fn known(app: &AppState, name: &str) -> Result<(), ApiError> {
    if app.store.user_exists(name)? {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

async fn list_tokens(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    known(&app, &name)?;
    let tokens: Vec<Value> = app
        .store
        .list_api_tokens(&name)?
        .into_iter()
        .map(|t| token_json(&t))
        .collect();
    Ok(Json(Value::Array(tokens)))
}

async fn revoke_token(
    State(app): Shared,
    admin: AdminUser,
    Path((name, id)): Path<(String, i64)>,
) -> Result<StatusCode, ApiError> {
    known(&app, &name)?;
    if !app.store.delete_api_token(&name, id)? {
        return Err(ApiError::not_found());
    }
    app.audit_record(
        admin
            .record(&app, "user.token.revoke", &name)
            .detail(format!("token {id}")),
    );
    Ok(StatusCode::NO_CONTENT)
}

async fn list_sessions(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    known(&app, &name)?;
    let sessions: Vec<Value> = app
        .store
        .list_sessions(&name, app.clock.now())?
        .into_iter()
        .map(|s| json!({"id": s.id, "expires": s.expires}))
        .collect();
    Ok(Json(Value::Array(sessions)))
}

async fn end_session(
    State(app): Shared,
    admin: AdminUser,
    Path((name, id)): Path<(String, i64)>,
) -> Result<StatusCode, ApiError> {
    known(&app, &name)?;
    if !app.store.delete_session_by_id(&name, id, app.clock.now())? {
        return Err(ApiError::not_found());
    }
    app.audit_record(
        admin
            .record(&app, "user.session.end", &name)
            .detail(format!("session {id}")),
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Makes a single-use link that signs `name` in with a cookie session. Its
/// value is in this response only: the Server keeps a hash. The response's
/// `path` is relative to the Server's base URL (it starts with the base
/// path, if any): a client joins it with the Server URL it already uses. With
/// a Public URL set, `url` is the complete link on it (else `null`).
async fn create_link(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    known(&app, &name)?;
    if app.store.is_admin(&name)? {
        return Err(admin_protected());
    }
    let now = app.clock.now();
    let expires = now + SIGN_IN_LINK_TTL;
    let secret = random_token();
    // false: the User was deleted since the check above
    if !app
        .store
        .create_sign_in_link(&name, &hash_secret(&secret), now, expires)?
    {
        return Err(ApiError::not_found());
    }
    app.audit_record(admin.record(&app, "user.sign_in_link.create", &name));
    // the Public URL is the complete address of the web UI: nothing of the
    // base path is added to it
    let url = app
        .store
        .public_url()?
        .map(|public| format!("{public}/api/v1/sign-in/{secret}"));
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "path": format!("{}/api/v1/sign-in/{secret}", app.base_path()),
            "url": url,
            "expires": expires,
        })),
    ))
}

/// Spends a link: a cookie session for its User, then on to the web UI.
async fn redeem_link(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: crate::tunnel::ViaTunnel,
    headers: HeaderMap,
    Path(secret): Path<String>,
) -> Result<Response, ApiError> {
    let now = app.clock.now();
    let client = app.client_ip(via, peer.ip(), &headers);
    let Some(user) = app.store.redeem_sign_in_link(&hash_secret(&secret), now)? else {
        // one record a minute per address; never the link
        let key = format!("addr:{}", crate::ratelimit::key_of(client));
        if app.should_audit(Kind::LinkSignIn, &[key], 60) {
            app.audit_record(
                app.new_record(Actor::Anonymous, "sign_in", "link", Outcome::Failure)
                    .client_ip(client)
                    .detail("unknown, expired, spent or disabled-user link"),
            );
        }
        // with a web app, a page of it says so; without, the JSON 401
        if app.has_web_app() {
            let page = format!("{}/sign-in-link-invalid", app.base_path());
            return Ok(Redirect::to(&page).into_response());
        }
        return Err(ApiError::unauthenticated());
    };
    let cookie = start_session(&app, &user, now)?;
    app.log_sign_in(&user, "sign-in link");
    app.audit_record(
        app.new_record(Actor::User(user), "sign_in", "link", Outcome::Success)
            .client_ip(client),
    );
    let home = format!("{}/", app.base_path());
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&home)).into_response())
}
