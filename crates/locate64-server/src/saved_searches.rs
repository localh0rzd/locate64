//! Account Saved searches: a named Query with its view settings, private to
//! the signed-in User (another User's id is a 404). The Query text is stored
//! as given (the client validates it); the view settings are an opaque JSON
//! object defined by the search-window model.
use crate::api::{ApiJson, AppState, Shared};
use crate::auth::{AuthUser, checked_name};
use crate::error::ApiError;
use crate::events::{Audience, ConfigPart};
use crate::store::SavedSearch;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::sync::Arc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/saved-searches", get(list).post(create))
        .route(
            "/api/v1/saved-searches/{id}",
            get(read).put(update).delete(remove),
        )
}

#[derive(Deserialize)]
struct Body {
    name: String,
    #[serde(default)]
    query: String,
    #[serde(default, deserialize_with = "present")]
    view_settings: Option<Box<RawValue>>,
}

/// Keeps an explicit `null` as `Some(Null)` so it is rejected, while an
/// omitted field stays `None`.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(d).map(Some)
}

/// A checked body: trimmed name and the view settings as JSON text.
struct Checked {
    name: String,
    query: String,
    view_settings: String,
}

fn check(body: Body) -> Result<Checked, ApiError> {
    let name = checked_name(&body.name).ok_or_else(ApiError::invalid_request)?;
    // the settings' own text is kept byte for byte; only "an object" is checked
    let view_settings = match body.view_settings {
        None => "{}".to_string(),
        Some(raw) if raw.get().starts_with('{') => raw.get().to_string(),
        Some(_) => return Err(ApiError::invalid_request()),
    };
    Ok(Checked {
        name: name.to_string(),
        query: body.query,
        view_settings,
    })
}

/// A Saved search as sent; the view settings go out as the stored text.
#[derive(Serialize)]
struct Rendered {
    id: i64,
    name: String,
    query: String,
    view_settings: Box<RawValue>,
    created: u64,
    updated: u64,
}

fn render(s: SavedSearch) -> Result<Rendered, ApiError> {
    // the stored text was validated on the way in; a row that is not JSON
    // is corruption, not something to paper over
    let view_settings = RawValue::from_string(s.view_settings).map_err(|_| ApiError::internal())?;
    Ok(Rendered {
        id: s.id,
        name: s.name,
        query: s.query,
        view_settings,
        created: s.created,
        updated: s.updated,
    })
}

/// Tells the User's other clients that their account Saved searches changed.
fn changed(app: &AppState, owner: &str) {
    app.config_changed(
        ConfigPart::SavedSearches,
        None,
        Audience::Owners(std::iter::once(owner.to_string()).collect()),
    );
}

async fn list(State(app): Shared, user: AuthUser) -> Result<Json<Vec<Rendered>>, ApiError> {
    let all = app.store.list_saved_searches(&user.username)?;
    Ok(Json(all.into_iter().map(render).collect::<Result<_, _>>()?))
}

async fn create(
    State(app): Shared,
    user: AuthUser,
    ApiJson(body): ApiJson<Body>,
) -> Result<(StatusCode, Json<Rendered>), ApiError> {
    let c = check(body)?;
    let saved = app.store.create_saved_search(
        &user.username,
        &c.name,
        &c.query,
        &c.view_settings,
        app.clock.now(),
    )?;
    changed(&app, &user.username);
    Ok((StatusCode::CREATED, Json(render(saved)?)))
}

async fn read(
    State(app): Shared,
    user: AuthUser,
    Path(id): Path<i64>,
) -> Result<Json<Rendered>, ApiError> {
    app.store
        .saved_search(&user.username, id)?
        .ok_or_else(ApiError::not_found)
        .and_then(|s| Ok(Json(render(s)?)))
}

async fn update(
    State(app): Shared,
    user: AuthUser,
    Path(id): Path<i64>,
    ApiJson(body): ApiJson<Body>,
) -> Result<Json<Rendered>, ApiError> {
    let c = check(body)?;
    let saved = app
        .store
        .update_saved_search(
            &user.username,
            id,
            &c.name,
            &c.query,
            &c.view_settings,
            app.clock.now(),
        )?
        .ok_or_else(ApiError::not_found)?;
    changed(&app, &user.username);
    Ok(Json(render(saved)?))
}

async fn remove(
    State(app): Shared,
    user: AuthUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if app.store.delete_saved_search(&user.username, id)? {
        changed(&app, &user.username);
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}
