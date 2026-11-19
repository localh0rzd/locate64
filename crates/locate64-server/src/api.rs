//! The `/api/v1` routes and `/healthz`.
use crate::access::{
    Effect, Permission, Rule, ViewCache, Visibility, effective_all, normalise_path,
};
use crate::auth::{
    AuthUser, Credential, MAX_NAME_CHARS, SESSION_LIFETIME, random_token, session_cookie_header,
};
use crate::clock::Clock;
use crate::definitions::{
    DefinitionInput, FieldError, RemapInput, RootInput, check_definition, check_remap,
};
use crate::error::ApiError;
use crate::ratelimit::SignInLimiter;
use crate::results::{ResultStore, StoredResult, VisibleSet};
use crate::store::{
    Store, StoreError, StoredDatabase, UserChange, UserChanged, hash_secret, valid_user_name,
};
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Request, State};
use axum::http::{StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use locate64_core::{
    Databases, Direction, FilterError, Order, Query, SearchContext, SearchOptions, SearchWarning,
    SortKey,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// How many filtered views are kept; the least recently used go first.
const VIEW_CACHE_CAPACITY: usize = 64;

pub struct AppState {
    pub(crate) store: Store,
    data_dir: PathBuf,
    pub(crate) clock: Arc<dyn Clock>,
    sign_in_limiter: SignInLimiter,
    loaded: Mutex<Option<Loaded>>,
    /// Filtered views by (Database, Index version, Rule set).
    views: ViewCache,
    results: ResultStore,
    max_hits: usize,
    /// The one-time token that sets the Admin's password; present until used.
    setup_token: Mutex<Option<String>>,
    log: crate::LogSink,
}

/// Compares without stopping at the first difference.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Compares `given` with the setup token and, on a match, spends it, all
/// under one lock so that concurrent requests cannot both succeed.
fn take_setup_token(slot: &Mutex<Option<String>>, given: &str) -> bool {
    let mut slot = slot.lock().unwrap();
    if slot.as_deref().is_some_and(|t| same_secret(t, given)) {
        *slot = None;
        true
    } else {
        false
    }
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
    pub fn new(
        store: Store,
        data_dir: PathBuf,
        setup_token: Option<String>,
        clock: Arc<dyn Clock>,
        log: crate::LogSink,
        settings: &crate::SearchSettings,
    ) -> Arc<AppState> {
        Arc::new(AppState {
            store,
            data_dir,
            clock,
            sign_in_limiter: SignInLimiter::default(),
            loaded: Mutex::new(None),
            views: ViewCache::new(VIEW_CACHE_CAPACITY, log.clone()),
            log,
            results: ResultStore::new(settings.result_ttl, settings.max_stored_hits),
            max_hits: settings.max_hits,
            setup_token: Mutex::new(setup_token),
        })
    }

    /// The Databases to search, reopened only when an Index file was
    /// replaced (an Update swaps the file atomically).
    fn databases(&self) -> Result<(Arc<Databases>, Vec<String>), StoreError> {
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
            return Ok((l.databases.clone(), names));
        }
        let databases = Arc::new(Databases::open_named(&self.data_dir, &names));
        *loaded = Some(Loaded {
            signature,
            databases: databases.clone(),
        });
        Ok((databases, names))
    }
}

impl From<FilterError> for ApiError {
    fn from(_: FilterError) -> Self {
        ApiError::internal()
    }
}

impl AppState {
    /// What `username` may see of each Database; hidden ones are absent.
    fn visibility_of(&self, username: &str, databases: &[String]) -> Result<VisibleSet, ApiError> {
        Ok(effective_all(&self.store, username, databases)?
            .into_iter()
            .filter(|(_, e)| e.visibility != Visibility::Hidden)
            .map(|(d, e)| (d, e.visibility))
            .collect())
    }

    /// The Databases as `username` sees them (hidden ones omitted, the rest
    /// replaced by the cached view of their Rule set), limited to the
    /// Databases in `only` when given.
    /// A name that is unknown or hidden from `username` is refused the same
    /// way, so a request cannot probe for hidden Databases. Also returns what
    /// the User may see of each Database kept.
    fn databases_selected(
        &self,
        username: &str,
        only: Option<&[String]>,
    ) -> Result<(Arc<Databases>, VisibleSet), ApiError> {
        let (all, names) = self.databases()?;
        let mut visibility = self.visibility_of(username, &names)?;
        if let Some(only) = only {
            if let Some(bad) = only.iter().find(|n| !visibility.contains_key(*n)) {
                return Err(ApiError::unknown_database(bad));
            }
            visibility.retain(|n, _| only.contains(n));
        }
        if only.is_none()
            && names
                .iter()
                .all(|n| visibility.get(n) == Some(&Visibility::Full))
        {
            return Ok((all, visibility));
        }
        let restricted = all.restricted(
            |name| visibility.contains_key(name),
            |index| match index.database().and_then(|n| visibility.get(n)) {
                Some(Visibility::Restricted(rules)) => Ok(self.views.view(index, rules)?),
                Some(Visibility::Full) => Ok(index.clone()),
                // `visible` lets only Databases with a visibility through
                Some(Visibility::Hidden) | None => Err(ApiError::internal()),
            },
        )?;
        Ok((Arc::new(restricted), visibility))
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
        .route("/api/v1/session", post(sign_in).delete(sign_out))
        .route("/api/v1/user", get(current_user))
        .route("/api/v1/tokens", get(list_tokens).post(create_token))
        .route("/api/v1/tokens/{id}", delete(revoke_token))
        .route("/api/v1/search", post(search))
        .route("/api/v1/search/{id}", get(search_page))
        .route("/api/v1/setup/admin-password", post(set_admin_password))
        .route("/api/v1/databases", get(list_databases))
        .route(
            "/api/v1/admin/databases",
            get(admin_databases).post(create_database),
        )
        .route(
            "/api/v1/admin/databases/{name}",
            get(admin_database)
                .put(replace_database)
                .delete(delete_database),
        )
        .route("/api/v1/admin/databases/{name}/roots", post(add_root))
        .route(
            "/api/v1/admin/databases/{name}/roots/{index}",
            put(replace_root).delete(delete_root),
        )
        .route(
            "/api/v1/admin/databases/{name}/remap-suggestions",
            put(set_remap_suggestions),
        )
        .route(
            "/api/v1/databases/{name}/remap-suggestions",
            get(remap_suggestions),
        )
        .route("/api/v1/users", get(list_users).post(create_user))
        .route(
            "/api/v1/users/{name}",
            patch(change_user).delete(delete_user),
        )
        .route("/api/v1/users/{name}/rules", get(list_rules).post(add_rule))
        .route(
            "/api/v1/users/{name}/rules/{id}",
            put(replace_rule).delete(delete_rule),
        )
        .route("/api/v1/users/{name}/effective-rules", get(effective_rules))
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

/// The signed-in Admin; any other User is refused with 403.
struct AdminUser;

impl FromRequestParts<Arc<AppState>> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<AppState>) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, app).await?;
        if app.store.is_admin(&user.username)? {
            Ok(AdminUser)
        } else {
            Err(ApiError::new(StatusCode::FORBIDDEN, "forbidden"))
        }
    }
}

#[derive(Deserialize)]
struct SignIn {
    username: String,
    password: String,
}

async fn sign_in(
    State(app): Shared,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    ApiJson(body): ApiJson<SignIn>,
) -> Result<Response, ApiError> {
    // before the name is used as a limiter key
    if body.username.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::invalid_request());
    }
    let now = app.clock.now();
    let attempt = app
        .sign_in_limiter
        .begin(&body.username, peer.ip(), now)
        .map_err(|retry_after| {
            ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts")
                .with_args(json!({"retry_after": retry_after}))
                .with_retry_after(retry_after)
        })?;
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
    app.sign_in_limiter.succeeded(attempt);
    app.store.purge_expired_sessions(now)?;
    let secret = random_token();
    app.store
        .create_session(&username, &hash_secret(&secret), now + SESSION_LIFETIME)?;
    Ok((
        [(
            header::SET_COOKIE,
            session_cookie_header(&secret, SESSION_LIFETIME),
        )],
        Json(json!({"username": username})),
    )
        .into_response())
}

/// Ends the session the request's cookie belongs to. An API token has no
/// session to end: that is a 400 (revoke the token instead).
async fn sign_out(State(app): Shared, user: AuthUser) -> Result<Response, ApiError> {
    let Credential::Session(secret) = user.credential else {
        return Err(ApiError::invalid_request());
    };
    app.store.delete_session(&hash_secret(&secret))?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, session_cookie_header("", 0))],
    )
        .into_response())
}

async fn current_user(State(app): Shared, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let is_admin = app.store.is_admin(&user.username)?;
    Ok(Json(
        json!({"username": user.username, "is_admin": is_admin}),
    ))
}

#[derive(Deserialize)]
struct NewToken {
    name: String,
}

/// Creates an API token; its value is shown here, once.
async fn create_token(
    State(app): Shared,
    user: AuthUser,
    ApiJson(body): ApiJson<NewToken>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(ApiError::invalid_request());
    }
    let secret = format!("l64_{}", random_token());
    let info =
        app.store
            .create_api_token(&user.username, name, &hash_secret(&secret), app.clock.now())?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": info.id,
            "name": info.name,
            "created": info.created,
            "token": secret,
        })),
    ))
}

async fn list_tokens(State(app): Shared, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let tokens: Vec<Value> = app
        .store
        .list_api_tokens(&user.username)?
        .into_iter()
        .map(|t| json!({"id": t.id, "name": t.name, "created": t.created}))
        .collect();
    Ok(Json(Value::Array(tokens)))
}

async fn revoke_token(
    State(app): Shared,
    user: AuthUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    if app.store.delete_api_token(&user.username, id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct SetAdminPassword {
    token: String,
    password: String,
}

fn invalid_setup_token() -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "invalid_setup_token")
}

/// First run: the holder of the one-time setup token chooses the Admin's
/// password, once.
async fn set_admin_password(
    State(app): Shared,
    ApiJson(body): ApiJson<SetAdminPassword>,
) -> Result<StatusCode, ApiError> {
    if body.password.is_empty() {
        return Err(ApiError::invalid_request());
    }
    if !take_setup_token(&app.setup_token, &body.token) {
        return Err(invalid_setup_token());
    }
    // From here on the token is spent; give it back if the write fails.
    let restore = |app: &AppState| *app.setup_token.lock().unwrap() = Some(body.token.clone());
    let password = body.password.clone();
    let hash = tokio::task::spawn_blocking(move || crate::store::hash_password(&password))
        .await
        .ok()
        .and_then(Result::ok);
    let Some(hash) = hash else {
        restore(&app);
        return Err(ApiError::internal());
    };
    match app.store.set_admin_password_if_unset(&hash) {
        Ok(true) => {}
        Ok(false) => return Err(invalid_setup_token()),
        Err(e) => {
            restore(&app);
            return Err(e.into());
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The Databases `user` can see, with what the User's own view of each
/// holds. A Database that is hidden from them is absent, name included.
async fn list_databases(State(app): Shared, user: AuthUser) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let (databases, visibility) = app.databases_selected(&user.username, None)?;
        let mut out = Vec::new();
        for def in app.store.database_definitions()? {
            if !visibility.contains_key(&def.name) {
                continue;
            }
            let index = databases
                .indexes()
                .find(|i| i.database() == Some(def.name.as_str()));
            let file = locate64_core::index_path(&app.data_dir, &def.name);
            let modified = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
            let (state, last_updated) = match (index, modified) {
                (Some(_), modified) => ("idle", modified),
                (None, Some(_)) => ("unreadable", None),
                (None, None) => ("never_updated", None),
            };
            out.push(json!({
                "name": def.name,
                "index_version": index.map(|i| i.version()),
                "last_updated": last_updated
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
                "entries": index.map_or(0, |i| i.len()),
                "transform": def.transform,
                "update_state": state,
            }));
        }
        Ok::<_, ApiError>(Json(Value::Array(out)))
    })
    .await
    .map_err(|_| ApiError::internal())?
}

fn definition_json(d: &StoredDatabase) -> Value {
    json!({
        "name": d.name,
        "transform": d.transform,
        "one_filesystem": d.one_filesystem,
        "schedule": d.schedule,
        "roots": d.roots.iter().map(|r| json!({
            "scan_path": r.scan_path.display().to_string(),
            "published_path": r.published_path,
            "exclude": r.exclude,
        })).collect::<Vec<_>>(),
        "remap_suggestions": d.remap_suggestions,
    })
}

/// The stored definition of every Database, Scan paths included, so Admin
/// only (ADR-0006). Users get [`list_databases`].
async fn admin_databases(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let databases: Vec<Value> = app
        .store
        .database_definitions()?
        .iter()
        .map(definition_json)
        .collect();
    Ok(Json(Value::Array(databases)))
}

async fn admin_database(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let db = app
        .store
        .database_definition(&name)?
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(definition_json(&db)))
}

/// A Database definition as the Admin sends it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DatabaseBody {
    /// Required to create; when given on replace it must match the path.
    name: Option<String>,
    transform: Option<String>,
    #[serde(default = "default_one_filesystem")]
    one_filesystem: bool,
    schedule: Option<String>,
    #[serde(default)]
    roots: Vec<RootInput>,
}

fn default_one_filesystem() -> bool {
    true
}

impl DatabaseBody {
    fn input<'a>(&'a self, name: &'a str) -> DefinitionInput<'a> {
        DefinitionInput {
            name,
            transform: self.transform.as_deref(),
            one_filesystem: self.one_filesystem,
            schedule: self.schedule.as_deref(),
            roots: &self.roots,
        }
    }
}

fn database_exists() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "database_exists")
}

/// Where a deleted Database's file waits until the row delete is committed.
fn tombstone(file: &std::path::Path) -> PathBuf {
    let mut tomb = file.as_os_str().to_owned();
    tomb.push(TOMBSTONE_SUFFIX);
    tomb.into()
}

const TOMBSTONE_SUFFIX: &str = ".deleted";

/// Removes a file, treating "already gone" as success.
fn remove_if_exists(file: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes the tombstones of deleted Databases left in `data_dir` (by a
/// crash between moving a file aside and removing it), logging each.
pub(crate) fn sweep_tombstones(data_dir: &std::path::Path, log: &crate::LogSink) {
    let Ok(entries) = std::fs::read_dir(data_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(&format!(".l64{TOMBSTONE_SUFFIX}"))
            || name.ends_with(&format!(".l64.totals{TOMBSTONE_SUFFIX}"))
        {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => log(&format!("removed leftover {name} of a deleted Database")),
                Err(e) => log(&format!("cannot remove leftover {name}: {e}")),
            }
        }
    }
}

fn invalid_database(errors: Vec<FieldError>) -> ApiError {
    ApiError::invalid_fields("invalid_database", errors)
}

fn definition_or_errors(input: &DefinitionInput) -> Result<StoredDatabase, Vec<FieldError>> {
    let c = check_definition(input)?;
    Ok(StoredDatabase {
        name: input.name.to_string(),
        transform: c.transform,
        one_filesystem: input.one_filesystem,
        roots: c.roots,
        schedule: c.schedule,
        remap_suggestions: Vec::new(),
    })
}

fn checked_definition(input: &DefinitionInput) -> Result<StoredDatabase, ApiError> {
    definition_or_errors(input).map_err(invalid_database)
}

/// Field errors of one submitted Root, named from that Root (`scan_path`)
/// rather than from the Database's list (`roots[3].scan_path`).
fn relative_to_root(errors: Vec<FieldError>) -> Vec<FieldError> {
    errors
        .into_iter()
        .map(|mut e| {
            if let Some((_, rest)) = e
                .field
                .strip_prefix("roots[")
                .and_then(|r| r.split_once("]."))
            {
                e.field = rest.to_string();
            }
            e
        })
        .collect()
}

async fn create_database(
    State(app): Shared,
    _admin: AdminUser,
    ApiJson(body): ApiJson<DatabaseBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let Some(name) = body.name.as_deref() else {
        return Err(invalid_database(vec![FieldError {
            field: "name".into(),
            problem: "a name is required".into(),
        }]));
    };
    let db = checked_definition(&body.input(name))?;
    if app.store.database_exists(name)? {
        return Err(database_exists());
    }
    // a leftover Index of an earlier Database of this name must not return
    for file in locate64_core::index_files(&app.data_dir, name) {
        remove_if_exists(&tombstone(&file)).map_err(|_| ApiError::internal())?;
        remove_if_exists(&file).map_err(|_| ApiError::internal())?;
    }
    if !app.store.create_database(&db)? {
        return Err(database_exists());
    }
    Ok((StatusCode::CREATED, Json(definition_json(&db))))
}

/// Replaces a Database's definition (Roots, Transform, options, schedule);
/// its name, Index and suggested Remap rules stay.
async fn replace_database(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<DatabaseBody>,
) -> Result<Json<Value>, ApiError> {
    if body.name.as_deref().is_some_and(|n| n != name) {
        return Err(invalid_database(vec![FieldError {
            field: "name".into(),
            problem: "a Database cannot be renamed".into(),
        }]));
    }
    let new = checked_definition(&body.input(&name))?;
    let db = app
        .store
        .change_database(&name, |db| {
            db.transform = new.transform;
            db.one_filesystem = new.one_filesystem;
            db.roots = new.roots;
            db.schedule = new.schedule;
            Ok::<_, ApiError>(())
        })?
        .ok_or_else(ApiError::not_found)??;
    Ok(Json(definition_json(&db)))
}

/// Deletes a Database with its Index and the Access rules that name it.
async fn delete_database(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    if !app.store.database_exists(&name)? {
        return Err(ApiError::not_found());
    }
    // Move the Index files aside first: if that fails nothing has changed,
    // and once the row is gone the Index cannot come back under that name.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for file in locate64_core::index_files(&app.data_dir, &name) {
        let tomb = tombstone(&file);
        match std::fs::rename(&file, &tomb) {
            Ok(()) => moved.push((file, tomb)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                undo_moves(&moved, &app.log);
                return Err(ApiError::internal());
            }
        }
    }
    match app.store.delete_database(&name) {
        Ok(true) => {}
        Ok(false) => {
            // deleted by someone else meanwhile: the files are no one's
            discard(&moved, &app.log);
            return Err(ApiError::not_found());
        }
        Err(e) => {
            undo_moves(&moved, &app.log);
            return Err(e.into());
        }
    }
    discard(&moved, &app.log);
    Ok(StatusCode::NO_CONTENT)
}

fn undo_moves(moved: &[(PathBuf, PathBuf)], log: &crate::LogSink) {
    for (file, tomb) in moved {
        if let Err(e) = std::fs::rename(tomb, file) {
            log(&format!(
                "cannot restore {} from {}: {e}",
                file.display(),
                tomb.display()
            ));
        }
    }
}

fn discard(moved: &[(PathBuf, PathBuf)], log: &crate::LogSink) {
    for (_, tomb) in moved {
        if let Err(e) = std::fs::remove_file(tomb) {
            log(&format!("cannot remove {}: {e}", tomb.display()));
        }
    }
}

/// Changes a Database's Roots with `change`, checking the result as a whole.
fn change_roots(
    app: &AppState,
    name: &str,
    change: impl FnOnce(&mut Vec<RootInput>) -> Result<(), ApiError>,
) -> Result<Json<Value>, ApiError> {
    let db = app
        .store
        .change_database(name, |db| {
            let mut roots: Vec<RootInput> = db.roots.iter().map(RootInput::from).collect();
            change(&mut roots)?;
            let new = definition_or_errors(&DefinitionInput {
                name,
                transform: db.transform.as_deref(),
                one_filesystem: db.one_filesystem,
                schedule: None,
                roots: &roots,
            })
            .map_err(|e| invalid_database(relative_to_root(e)))?;
            db.roots = new.roots;
            Ok::<_, ApiError>(())
        })?
        .ok_or_else(ApiError::not_found)??;
    Ok(Json(definition_json(&db)))
}

async fn add_root(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(root): ApiJson<RootInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let db = change_roots(&app, &name, |roots| {
        roots.push(root);
        Ok(())
    })?;
    Ok((StatusCode::CREATED, db))
}

/// Roots are addressed by their position in the Database's list.
async fn replace_root(
    State(app): Shared,
    _admin: AdminUser,
    Path((name, index)): Path<(String, usize)>,
    ApiJson(root): ApiJson<RootInput>,
) -> Result<Json<Value>, ApiError> {
    change_roots(&app, &name, |roots| {
        *roots.get_mut(index).ok_or_else(ApiError::not_found)? = root;
        Ok(())
    })
}

async fn delete_root(
    State(app): Shared,
    _admin: AdminUser,
    Path((name, index)): Path<(String, usize)>,
) -> Result<Json<Value>, ApiError> {
    change_roots(&app, &name, |roots| {
        if index >= roots.len() {
            return Err(ApiError::not_found());
        }
        roots.remove(index);
        Ok(())
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemapBody {
    rules: Vec<RemapInput>,
}

/// Replaces a Database's suggested Remap rules (ADR-0006).
async fn set_remap_suggestions(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<RemapBody>,
) -> Result<Json<Value>, ApiError> {
    let roots = app
        .store
        .database_definition(&name)?
        .ok_or_else(ApiError::not_found)?
        .roots;
    let rules = check_remap(&body.rules, &roots)
        .map_err(|e| ApiError::invalid_fields("invalid_remap_suggestions", e))?;
    app.store
        .change_database(&name, |db| {
            db.remap_suggestions = rules.clone();
            Ok::<_, ApiError>(())
        })?
        .ok_or_else(ApiError::not_found)??;
    Ok(Json(json!({"database": name, "rules": rules})))
}

/// The suggested Remap rules of a Database the User can see. A Database that
/// is hidden from them is as unknown as one that does not exist. A restricted
/// User gets only the rules about what they may see or its ancestors, so a
/// rule cannot show them a path outside their area.
async fn remap_suggestions(
    State(app): Shared,
    user: AuthUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let names = app.store.database_names()?;
    let visibility = app
        .visibility_of(&user.username, &names)?
        .remove(&name)
        .ok_or_else(ApiError::not_found)?;
    let db = app
        .store
        .database_definition(&name)?
        .ok_or_else(ApiError::not_found)?;
    let rules: Vec<_> = db
        .remap_suggestions
        .into_iter()
        .filter(|r| match &visibility {
            Visibility::Restricted(rules) => rules.concerns_prefix(&r.from),
            _ => true,
        })
        .collect();
    Ok(Json(json!({"database": name, "rules": rules})))
}

fn admin_protected() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "admin_protected")
}

fn user_json(u: &crate::store::UserInfo) -> Value {
    json!({"name": u.name, "is_admin": u.is_admin, "disabled": u.disabled})
}

async fn list_users(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let users: Vec<Value> = app.store.list_users()?.iter().map(user_json).collect();
    Ok(Json(Value::Array(users)))
}

#[derive(Deserialize)]
struct NewUser {
    name: String,
    password: String,
}

async fn hash_in_background(password: String) -> Result<String, ApiError> {
    tokio::task::spawn_blocking(move || crate::store::hash_password(&password))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

async fn create_user(
    State(app): Shared,
    _admin: AdminUser,
    ApiJson(body): ApiJson<NewUser>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if !valid_user_name(&body.name) || body.password.is_empty() {
        return Err(ApiError::invalid_request());
    }
    let hash = hash_in_background(body.password).await?;
    if !app.store.create_user(&body.name, &hash)? {
        return Err(ApiError::new(StatusCode::CONFLICT, "user_exists"));
    }
    Ok((
        StatusCode::CREATED,
        Json(json!({"name": body.name, "is_admin": false, "disabled": false})),
    ))
}

#[derive(Deserialize)]
struct UserPatch {
    name: Option<String>,
    disabled: Option<bool>,
    password: Option<String>,
}

async fn change_user(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<UserPatch>,
) -> Result<Json<Value>, ApiError> {
    if body.name.as_deref().is_some_and(|n| !valid_user_name(n))
        || body.password.as_deref().is_some_and(str::is_empty)
    {
        return Err(ApiError::invalid_request());
    }
    if app.store.is_admin(&name)? && (body.name.is_some() || body.disabled == Some(true)) {
        return Err(admin_protected());
    }
    let password_hash = match body.password {
        Some(p) => Some(hash_in_background(p).await?),
        None => None,
    };
    let change = UserChange {
        new_name: body.name.clone(),
        disabled: body.disabled,
        password_hash,
    };
    match app.store.change_user(&name, &change)? {
        UserChanged::Done => {}
        UserChanged::NotFound => return Err(ApiError::not_found()),
        UserChanged::NameTaken => return Err(ApiError::new(StatusCode::CONFLICT, "user_exists")),
    }
    let current = body.name.unwrap_or(name);
    let user = app
        .store
        .list_users()?
        .into_iter()
        .find(|u| u.name == current)
        .ok_or_else(ApiError::internal)?;
    Ok(Json(user_json(&user)))
}

async fn delete_user(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    if app.store.is_admin(&name)? {
        return Err(admin_protected());
    }
    if app.store.delete_user(&name)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct RuleBody {
    database: String,
    /// A Published path; absent for the whole Database.
    path: Option<String>,
    effect: String,
    permission: Option<String>,
}

fn rule_json(id: i64, r: &Rule) -> Value {
    json!({
        "id": id,
        "database": r.database,
        "path": r.path,
        "effect": r.effect.as_str(),
        "permission": r.permission.as_str(),
    })
}

/// Checks a rule's body against the stored Databases and path rules.
fn checked_rule(app: &AppState, user: &str, body: RuleBody) -> Result<Rule, ApiError> {
    let effect = Effect::parse(&body.effect).ok_or_else(ApiError::invalid_request)?;
    let permission = match body.permission.as_deref() {
        None => Permission::Metadata,
        Some(p) => Permission::parse(p).ok_or_else(ApiError::invalid_request)?,
    };
    let path = body
        .path
        .as_deref()
        .map(normalise_path)
        .transpose()
        .map_err(|_| ApiError::invalid_request())?;
    if !app.store.user_exists(user)? {
        return Err(ApiError::not_found());
    }
    if app.store.is_admin(user)? {
        // the Admin sees everything whatever the rules say
        return Err(admin_protected());
    }
    if !app.store.database_exists(&body.database)? {
        return Err(ApiError::unknown_database(&body.database));
    }
    Ok(Rule {
        database: body.database,
        path,
        effect,
        permission,
    })
}

async fn list_rules(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !app.store.user_exists(&name)? {
        return Err(ApiError::not_found());
    }
    let rules: Vec<Value> = app
        .store
        .rules_of(&name)?
        .iter()
        .map(|r| rule_json(r.id, &r.rule))
        .collect();
    Ok(Json(Value::Array(rules)))
}

async fn add_rule(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<RuleBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let rule = checked_rule(&app, &name, body)?;
    let id = app
        .store
        .add_rule(&name, &rule)?
        .ok_or_else(ApiError::not_found)?;
    Ok((StatusCode::CREATED, Json(rule_json(id, &rule))))
}

async fn replace_rule(
    State(app): Shared,
    _admin: AdminUser,
    Path((name, id)): Path<(String, i64)>,
    ApiJson(body): ApiJson<RuleBody>,
) -> Result<Json<Value>, ApiError> {
    let rule = checked_rule(&app, &name, body)?;
    if app.store.replace_rule(&name, id, &rule)? {
        Ok(Json(rule_json(id, &rule)))
    } else {
        Err(ApiError::not_found())
    }
}

async fn delete_rule(
    State(app): Shared,
    _admin: AdminUser,
    Path((name, id)): Path<(String, i64)>,
) -> Result<StatusCode, ApiError> {
    if app.store.delete_rule(&name, id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

#[derive(Deserialize)]
struct PreviewQuery {
    database: Option<String>,
}

/// What `name` can see of each Database (or of one): the effective Rule set
/// and how many Entries it leaves visible, computed on the same filtered
/// views that searches use.
async fn effective_rules(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    axum::extract::Query(q): axum::extract::Query<PreviewQuery>,
) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || preview(&app, &name, q.database.as_deref()))
        .await
        .map_err(|_| ApiError::internal())?
        .map(Json)
}

fn preview(app: &AppState, name: &str, only: Option<&str>) -> Result<Value, ApiError> {
    if !app.store.user_exists(name)? {
        return Err(ApiError::not_found());
    }
    let names: Vec<String> = app
        .store
        .database_names()?
        .into_iter()
        .filter(|n| only.is_none_or(|o| o == n))
        .collect();
    if let Some(o) = only
        && names.is_empty()
    {
        return Err(ApiError::unknown_database(o));
    }
    let mut effective = effective_all(&app.store, name, &names)?;
    let (databases, _) = app.databases()?;
    let mut out = Vec::new();
    for db in names {
        let e = effective.remove(&db).ok_or_else(ApiError::internal)?;
        let index = databases
            .indexes()
            .find(|i| i.database() == Some(db.as_str()));
        let entries = match (&e.visibility, index) {
            (Visibility::Hidden, _) => Some(0),
            (_, None) => None,
            (Visibility::Full, Some(i)) => Some(i.len()),
            (Visibility::Restricted(rules), Some(i)) => Some(app.views.view(i, rules)?.len()),
        };
        out.push(json!({
            "database": db,
            "access": match e.visibility {
                Visibility::Hidden => "none",
                Visibility::Full => "full",
                Visibility::Restricted(_) => "restricted",
            },
            "allow": e.allow.iter().map(|(p, perm)| json!({"path": p, "permission": perm.as_str()})).collect::<Vec<_>>(),
            "deny": e.deny,
            "entries": entries,
        }));
    }
    Ok(Value::Array(out))
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum SortColumn {
    Ranked,
    Name,
    Path,
    Size,
    Modified,
    Created,
}

#[derive(Deserialize, Clone, Copy, Default)]
enum SortDirection {
    #[default]
    #[serde(rename = "asc")]
    Ascending,
    #[serde(rename = "desc")]
    Descending,
}

#[derive(Deserialize)]
struct SearchRequest {
    query: String,
    /// Databases to search; all that the User can see when absent.
    databases: Option<Vec<String>>,
    /// `ranked` (the default when absent), `name`, `path`, `size`,
    /// `modified` or `created`.
    #[serde(default = "ranked")]
    sort: SortColumn,
    /// `asc` (the default) or `desc`; ignored in Ranked order.
    #[serde(default)]
    direction: SortDirection,
}

fn ranked() -> SortColumn {
    SortColumn::Ranked
}

impl SearchRequest {
    fn order(&self) -> Order {
        let direction = match self.direction {
            SortDirection::Ascending => Direction::Ascending,
            SortDirection::Descending => Direction::Descending,
        };
        let key = match self.sort {
            SortColumn::Ranked => return Order::Ranked,
            SortColumn::Name => SortKey::Name,
            SortColumn::Path => SortKey::Path,
            SortColumn::Size => SortKey::Size,
            SortColumn::Modified => SortKey::Modified,
            SortColumn::Created => SortKey::Created,
        };
        Order::By(key, direction)
    }
}

#[derive(Deserialize)]
struct PageParams {
    offset: Option<usize>,
}

async fn search(
    State(app): Shared,
    user: AuthUser,
    ApiJson(req): ApiJson<SearchRequest>,
) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || run_search(&app, &user.username, &req))
        .await
        .map_err(|_| ApiError::internal())?
        .map(Json)
}

/// A later page of a result: `GET /api/v1/search/{id}?offset=N`.
async fn search_page(
    State(app): Shared,
    user: AuthUser,
    Path(id): Path<String>,
    axum::extract::Query(params): axum::extract::Query<PageParams>,
) -> Result<Json<Value>, ApiError> {
    let offset = params.offset.unwrap_or(0);
    tokio::task::spawn_blocking(move || {
        let result = app
            .results
            .get(&id, &user.username, app.clock.now())
            .ok_or_else(ApiError::result_expired)?;
        // rule changes apply to the next request, also to a kept result
        let names: Vec<String> = result.visibility.keys().cloned().collect();
        if app.visibility_of(&user.username, &names)? != result.visibility {
            app.results.remove(&id);
            return Err(ApiError::result_expired());
        }
        result.page(&id, offset).map_err(|_| ApiError::internal())
    })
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

fn run_search(app: &AppState, username: &str, req: &SearchRequest) -> Result<Value, ApiError> {
    let bad_query = |e: locate64_core::QueryError| {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_query")
            .with_args(json!({"problem": e.message}))
            .at_position(e.position)
    };
    let order = req.order();
    let query = Query::parse(&req.query).map_err(bad_query)?;
    if req.databases.as_ref().is_some_and(Vec::is_empty) {
        return Err(ApiError::invalid_request());
    }
    let (databases, visibility) = app.databases_selected(username, req.databases.as_deref())?;
    let ctx = SearchContext::system_clock();
    // one more than the cap tells whether the cap cut anything off
    let results = databases
        .search(
            &query,
            &ctx,
            &SearchOptions::new()
                .order(order)
                .limit(app.max_hits.saturating_add(1)),
        )
        .map_err(bad_query)?;
    let capped = results.hits.len() > app.max_hits;
    let mut hits = results.hits;
    hits.truncate(app.max_hits);
    let index_versions: serde_json::Map<String, Value> = databases
        .indexes()
        .filter_map(|i| Some((i.database()?.to_string(), json!(i.version()))))
        .collect();
    let id = random_token();
    let result = StoredResult {
        owner: username.to_string(),
        total: hits.len(),
        hits,
        capped,
        warnings: results.warnings.iter().map(warning_json).collect(),
        index_versions: Value::Object(index_versions),
        visibility,
    };
    let mut page = result.page(&id, 0).map_err(|_| ApiError::internal())?;
    if !app.results.insert(id, result, app.clock.now()) {
        // too big to keep: there are no later pages to ask for
        page["result_id"] = Value::Null;
    }
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds the non-Admin User directly in the store, so this stays a
    /// check of the Admin extractor alone.
    #[tokio::test]
    async fn admin_databases_is_forbidden_for_a_non_admin_user() {
        let dir = std::env::temp_dir().join(format!("l64-api-test-{}", random_token()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("state.sqlite3")).unwrap();
        store.insert_user_for_test("admin", true);
        store.insert_user_for_test("kid", false);
        store
            .create_api_token("kid", "t", &hash_secret("kid-token"), 0)
            .unwrap();
        store
            .create_api_token("admin", "t", &hash_secret("admin-token"), 0)
            .unwrap();
        let app = AppState::new(
            store,
            dir.clone(),
            None,
            Arc::new(crate::SystemClock),
            Arc::new(|_: &str| {}),
            &crate::SearchSettings::default(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router(app).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        let get = |token: &'static str| {
            reqwest::Client::new()
                .get(format!("http://{addr}/api/v1/admin/databases"))
                .bearer_auth(token)
                .send()
        };
        let kid = get("kid-token").await.unwrap();
        assert_eq!(kid.status(), 403);
        let body: Value = kid.json().await.unwrap();
        assert_eq!(body["code"], "forbidden");
        assert_eq!(get("admin-token").await.unwrap().status(), 200);
        task.abort();
        std::fs::remove_dir_all(dir).ok();
    }
}
