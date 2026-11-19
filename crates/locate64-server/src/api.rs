//! The `/api/v1` routes and `/healthz`.
use crate::error::ApiError;
use crate::store::{Store, StoreError};
use axum::extract::{FromRequest, FromRequestParts, Request, State};
use axum::http::{StatusCode, header, request::Parts};
use axum::routing::{get, post};
use axum::{Json, Router};
use locate64_core::{Databases, Query, SearchContext, SearchOptions, SearchWarning};
use rand::RngExt;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Hits per page of a Server search.
const PAGE_SIZE: usize = 1000;

pub struct AppState {
    store: Store,
    data_dir: PathBuf,
    /// Placeholder: bearer tokens held in memory, token -> user name. The
    /// persistent, hashed sessions and API tokens of server/03 replace it.
    tokens: Mutex<HashMap<String, String>>,
    loaded: Mutex<Option<Loaded>>,
}

/// The opened Indexes, kept until a Database's Index file changes.
struct Loaded {
    signature: Vec<(String, Option<FileStamp>)>,
    databases: Arc<Databases>,
}

/// Identifies one version of an Index file. An Update replaces the file by
/// renaming a new one over it, which changes the inode on unix.
#[derive(PartialEq, Eq)]
struct FileStamp {
    #[cfg(unix)]
    dev_ino: (u64, u64),
    len: u64,
    modified: SystemTime,
}

fn stamp(path: &std::path::Path) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let dev_ino = {
        use std::os::unix::fs::MetadataExt;
        (m.dev(), m.ino())
    };
    Some(FileStamp {
        #[cfg(unix)]
        dev_ino,
        len: m.len(),
        modified: m.modified().ok()?,
    })
}

impl AppState {
    pub fn new(store: Store, data_dir: PathBuf) -> Arc<AppState> {
        Arc::new(AppState {
            store,
            data_dir,
            tokens: Mutex::new(HashMap::new()),
            loaded: Mutex::new(None),
        })
    }

    /// The Databases to search, reopened only when an Index file was
    /// replaced (an Update swaps the file atomically).
    fn databases(&self) -> Result<Arc<Databases>, StoreError> {
        let names = self.store.database_names()?;
        let signature: Vec<_> = names
            .iter()
            .map(|n| {
                let stat = stamp(&locate64_core::index_path(&self.data_dir, n));
                (n.clone(), stat)
            })
            .collect();
        let mut loaded = self.loaded.lock().unwrap();
        if let Some(l) = loaded.as_ref()
            && l.signature == signature
        {
            return Ok(l.databases.clone());
        }
        let databases = Arc::new(Databases::open_named(&self.data_dir, &names));
        *loaded = Some(Loaded {
            signature,
            databases: databases.clone(),
        });
        Ok(databases)
    }
}

impl From<StoreError> for ApiError {
    fn from(_: StoreError) -> Self {
        ApiError::internal()
    }
}

type Shared = State<Arc<AppState>>;

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/v1/session", post(sign_in))
        .route("/api/v1/search", post(search))
        .fallback(|| async { ApiError::not_found() })
        .method_not_allowed_fallback(|| async { ApiError::method_not_allowed() })
        .with_state(state)
}

/// A JSON body whose rejection is the shared error shape.
struct ApiJson<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(v)| ApiJson(v))
            .map_err(|_| ApiError::invalid_request())
    }
}

/// The signed-in user. Extracted from the request head, so it runs (and
/// fails with the shared 401) before any body is read.
struct AuthUser {
    // Unused until the per-User Access rules of server/03 and server/04.
    #[allow(dead_code)]
    username: String,
}

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<AppState>) -> Result<Self, ApiError> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, token)| token.trim())
            .ok_or_else(ApiError::unauthenticated)?;
        let username = app.tokens.lock().unwrap().get(token).cloned();
        username
            .map(|username| AuthUser { username })
            .ok_or_else(ApiError::unauthenticated)
    }
}

#[derive(Deserialize)]
struct SignIn {
    username: String,
    password: String,
}

async fn sign_in(
    State(app): Shared,
    ApiJson(body): ApiJson<SignIn>,
) -> Result<Json<Value>, ApiError> {
    let store_app = app.clone();
    let user = tokio::task::spawn_blocking(move || {
        store_app
            .store
            .verify_password(&body.username, &body.password)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let Some(username) = user else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
        ));
    };
    let bytes: [u8; 32] = rand::rng().random();
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    app.tokens
        .lock()
        .unwrap()
        .insert(token.clone(), username.clone());
    Ok(Json(json!({"token": token, "username": username})))
}

#[derive(Deserialize)]
struct SearchRequest {
    query: String,
}

async fn search(
    State(app): Shared,
    _user: AuthUser,
    ApiJson(req): ApiJson<SearchRequest>,
) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || run_search(&app, &req.query))
        .await
        .map_err(|_| ApiError::internal())?
        .map(Json)
}

fn warning_json(w: &SearchWarning) -> Value {
    match w {
        SearchWarning::NeverUpdated { database } => {
            json!({"kind": "never_updated", "database": database})
        }
        SearchWarning::Unreadable { database, message } => {
            json!({"kind": "unreadable", "database": database, "message": message})
        }
        SearchWarning::SourceUnavailable { source, position } => {
            json!({"kind": "source_unavailable", "source": source, "position": position})
        }
    }
}

fn run_search(app: &AppState, text: &str) -> Result<Value, ApiError> {
    let bad_query = |e: locate64_core::QueryError| {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_query")
            .with_args(json!({"problem": e.message}))
            .at_position(e.position)
    };
    let query = Query::parse(text).map_err(bad_query)?;
    let databases = app.databases()?;
    let ctx = SearchContext::system_clock();
    // Core offers no count-and-page in one pass, so the Query is evaluated
    // twice (count, then the first page).
    let total = databases.count(&query, &ctx).map_err(bad_query)?.count;
    let results = databases
        .search(&query, &ctx, &SearchOptions::new().limit(PAGE_SIZE))
        .map_err(bad_query)?;
    let hits = results
        .hits
        .iter()
        .map(|h| serde_json::to_value(h.json_view()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ApiError::internal())?;
    Ok(json!({
        "hits": hits,
        "total": total,
        "complete": results.warnings.is_empty(),
        "warnings": results.warnings.iter().map(warning_json).collect::<Vec<_>>(),
    }))
}
