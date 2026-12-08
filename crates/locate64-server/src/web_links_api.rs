//! Web links (ADR-0016): the Admin's list and, per signed-in viewer, what
//! applies to them. Resolution onto Hits is core's `web_link`.
use crate::api::{AdminUser, ApiJson, AppState, Shared};
use crate::auth::{Principal, Viewer};
use crate::definitions::check_web_links;
use crate::error::ApiError;
use crate::store::StoredWebLink;
use axum::extract::State;
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/web-links", get(list))
        .route("/api/v1/admin/web-links", put(replace_admin))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListBody {
    links: Vec<StoredWebLink>,
}

/// `GET /api/v1/web-links`: the Admin's links, and for a User their own.
/// The Guest gets none yet: showing only the prefixes it may see needs the
/// per-prefix visibility check of the own-links ticket.
async fn list(State(app): Shared, viewer: Viewer) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || match &viewer.principal {
        Principal::User(name) => Ok(json!({
            "admin": app.store.web_links(None)?,
            "own": app.store.web_links(Some(name))?,
        })),
        Principal::Guest => Ok(json!({"admin": []})),
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map(Json)
}

/// `PUT /api/v1/admin/web-links`: replaces the Admin's list.
async fn replace_admin(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<ListBody>,
) -> Result<Json<Value>, ApiError> {
    let checked = check_web_links(&body.links)
        .map_err(|e| ApiError::invalid_fields("invalid_web_links", e))?;
    app.store.replace_web_links(None, &checked)?;
    app.audit_record(
        admin
            .record(&app, "web_links.change", "admin")
            .detail(format!("{} links", checked.len())),
    );
    Ok(Json(json!({"admin": checked})))
}
