//! The Databases list for Users and the Admin's Database, Root, suggested
//! Remap rule and Update endpoints.
use crate::access::Visibility;
use crate::api::{AdminUser, ApiJson, AppState, Shared};
use crate::auth::{AuthUser, Viewer};
use crate::definitions::{
    DefinitionInput, FieldError, RemapInput, RootInput, check_definition, check_remap,
};
use crate::error::ApiError;
use crate::events::{Audience, ConfigPart};
use crate::store::{StoredDatabase, Trigger, UpdateOutcome};
use crate::updates::{Phase, StopError, TriggerError};
use axum::extract::{Path, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read as _, Seek as _};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/databases", get(list_databases))
        .route("/api/v1/admin/exclude", get(get_exclude).put(put_exclude))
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
        .route(
            "/api/v1/admin/databases/{name}/update",
            post(trigger_update).delete(stop_update),
        )
        .route(
            "/api/v1/admin/databases/{name}/updates",
            get(update_history),
        )
        .route("/api/v1/admin/databases/{name}/errors", get(error_list))
}

/// The Databases `user` can see, with what the User's own view of each
/// holds. A Database that is hidden from them is absent, name included.
async fn list_databases(State(app): Shared, user: Viewer) -> Result<Json<Value>, ApiError> {
    crate::task::spawn_blocking(move || {
        let (databases, visibility) = app.databases_selected(user.owner(), None)?;
        let summaries = crate::exports::cached_summaries(&app, user.owner())?;
        let defs = app.store.database_definitions()?;
        let names: Vec<String> = defs.iter().map(|d| d.name.clone()).collect();
        let effective = crate::access::effective_all(&app.store, user.owner(), &names)?;
        let mut out = Vec::new();
        for def in defs {
            if !visibility.contains_key(&def.name) {
                continue;
            }
            let index = databases
                .indexes()
                .find(|i| i.database() == Some(def.name.as_str()));
            let file = locate64_core::index_path(&app.data_dir, &def.name);
            let file_exists = std::fs::metadata(&file).is_ok();
            let last_ok = app.store.last_successful_update(&def.name)?;
            let phase = app.updates.phase(&def.name);
            let state = match phase {
                Some(phase) if phase.is_update_in_progress() => phase.name(),
                // an Admin change in progress is not an Update state
                _ => match app.store.last_update(&def.name)? {
                    Some(u) if matches!(u.outcome, UpdateOutcome::Failed { .. }) => "failed",
                    _ => match (index, file_exists) {
                        (Some(_), _) => "idle",
                        (None, true) => "unreadable",
                        (None, false) => "never_updated",
                    },
                },
            };
            // Without a recorded Update (a seeded Index), the file's age.
            let last_updated = match last_ok {
                Some(u) => Some(u.finished),
                None if index.is_some() => std::fs::metadata(&file)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
                None => None,
            };
            // what `update_detail` last said, for a view opened mid-Update:
            // counts and paths, so only to unrestricted viewers
            let progress = match phase {
                Some(Phase::Running | Phase::Finishing)
                    if visibility[&def.name] == Visibility::Full =>
                {
                    app.events.held_detail(&def.name)
                }
                _ => None,
            };
            out.push(json!({
                "name": def.name,
                "update_progress": progress,
                "index_version": index.map(|i| i.version()),
                "last_updated": last_updated,
                "entries": index.map_or(0, |i| i.len()),
                "transform": def.transform,
                "update_state": state,
                // only once this Rule set has asked for its Export
                "export_size": summaries.get(&def.name).map(|s| s.0),
                "has_folded_names": summaries.get(&def.name).map(|s| s.1),
                // only whether, never where: a flag per listed Database
                "content": effective.get(&def.name).is_some_and(|e| e.has_content()),
            }));
        }
        Ok::<_, ApiError>(Json(Value::Array(out)))
    })
    .await
    .map_err(|_| ApiError::internal())?
}

fn exclude_json(app: &AppState, patterns: &[String]) -> Value {
    json!({"patterns": patterns, "managed_by": app.deployment.managed.exclude()})
}

/// The Server's Global exclusion list, applied to every Root of every
/// Database at its next Update, and what manages it.
async fn get_exclude(State(app): Shared, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    Ok(Json(exclude_json(&app, &app.store.global_exclude()?)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExcludeBody {
    patterns: Vec<String>,
}

/// Replaces the Global exclusion list: refused while the seed file or an
/// environment variable manages it, a 400 naming each invalid pattern.
async fn put_exclude(
    State(app): Shared,
    admin: AdminUser,
    ApiJson(body): ApiJson<ExcludeBody>,
) -> Result<Json<Value>, ApiError> {
    if app.deployment.managed.exclude().is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "exclude_managed"));
    }
    crate::definitions::check_exclude(&body.patterns)
        .map_err(|e| ApiError::invalid_fields("invalid_exclude", e))?;
    app.store.set_global_exclude(&body.patterns)?;
    app.config_changed(ConfigPart::Settings, None, Audience::Admins);
    app.audit_record(admin.record(&app, "exclude.change", "global"));
    Ok(Json(exclude_json(&app, &body.patterns)))
}

fn definition_json(app: &AppState, d: &StoredDatabase) -> Value {
    let managed = app.deployment.managed.database(&d.name);
    json!({
        "managed_by": managed.definition,
        "schedule_managed_by": managed.schedule,
        "name": d.name,
        "transform": d.transform,
        "one_filesystem": d.one_filesystem,
        "schedule": d.schedule,
        "roots": d.roots.iter().map(|r| json!({
            "scan_path": r.scan_path.display().to_string(),
            "published_path": r.published_path,
            "exclude": r.exclude,
            "global_exclude": r.global_exclude,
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
        .map(|d| definition_json(&app, d))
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
    Ok(Json(definition_json(&app, &db)))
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

/// The Database has an Update in progress.
fn update_in_progress(name: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "update_already_running")
        .with_args(json!({"database": name}))
}

/// Another create or delete of the Database is running.
fn database_busy(name: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "database_busy").with_args(json!({"database": name}))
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
pub(crate) fn sweep_tombstones(data_dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(data_dir) else {
        return;
    };
    let suffixes = locate64_core::index_file_suffixes();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name
            .strip_suffix(TOMBSTONE_SUFFIX)
            .is_some_and(|file| suffixes.iter().any(|s| file.ends_with(s.as_str())))
        {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => tracing::info!("removed leftover {name} of a deleted Database"),
                Err(e) => tracing::warn!("cannot remove leftover {name}: {e}"),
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
    admin: AdminUser,
    ApiJson(body): ApiJson<DatabaseBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let Some(name) = body.name.as_deref() else {
        return Err(invalid_database(vec![FieldError {
            field: "name".into(),
            problem: "a name is required".into(),
        }]));
    };
    let db = checked_definition(&body.input(name))?;
    // held until the Database is stored: a delete or Update of the name
    // that is still finishing must not meet the new Database
    let _busy = app
        .updates
        .try_reserve(name, Phase::Busy)
        .ok_or_else(|| database_busy(name))?;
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
    app.reconcile_schedules();
    database_changed(&app, name);
    app.audit_record(admin.record(&app, "database.create", name));
    Ok((StatusCode::CREATED, Json(definition_json(&app, &db))))
}

/// Replaces a Database's definition (Roots, Transform, options, schedule);
/// its name, Index and suggested Remap rules stay.
async fn replace_database(
    State(app): Shared,
    admin: AdminUser,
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
    app.reconcile_schedules();
    database_changed(&app, &name);
    app.audit_record(admin.record(&app, "database.change", &name));
    Ok(Json(definition_json(&app, &db)))
}

/// Deletes a Database with its Index and the Access rules that name it.
async fn delete_database(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    if !app.store.database_exists(&name)? {
        return Err(ApiError::not_found());
    }
    // An Update would write the Index file of a Database that is gone; the
    // reservation also keeps one from starting while the delete runs.
    let _busy = app
        .updates
        .reserve(&name, Phase::Busy)
        .map_err(|blocking| match blocking {
            Phase::Busy => database_busy(&name),
            _ => update_in_progress(&name),
        })?;
    // Move the Index files aside first: if that fails nothing has changed,
    // and once the row is gone the Index cannot come back under that name.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for file in locate64_core::index_files(&app.data_dir, &name) {
        let tomb = tombstone(&file);
        match std::fs::rename(&file, &tomb) {
            Ok(()) => moved.push((file, tomb)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                undo_moves(&moved);
                return Err(ApiError::internal());
            }
        }
    }
    let seen_by = app.owners_seeing(&name);
    match app.store.delete_database(&name) {
        Ok(true) => {}
        Ok(false) => {
            // deleted by someone else meanwhile: the files are no one's
            discard(&moved);
            return Err(ApiError::not_found());
        }
        Err(e) => {
            undo_moves(&moved);
            return Err(e.into());
        }
    }
    discard(&moved);
    app.exports.forget_database(&name).await;
    app.reconcile_schedules();
    app.config_changed(
        ConfigPart::Databases,
        Some(&name),
        Audience::Owners(seen_by),
    );
    // the Access rules that named it are gone too
    app.config_changed(ConfigPart::Access, Some(&name), Audience::Admins);
    app.audit_record(admin.record(&app, "database.delete", &name));
    Ok(StatusCode::NO_CONTENT)
}

fn undo_moves(moved: &[(PathBuf, PathBuf)]) {
    for (file, tomb) in moved {
        if let Err(e) = std::fs::rename(tomb, file) {
            tracing::warn!(
                "cannot restore {} from {}: {e}",
                file.display(),
                tomb.display()
            );
        }
    }
}

fn discard(moved: &[(PathBuf, PathBuf)]) {
    for (_, tomb) in moved {
        if let Err(e) = std::fs::remove_file(tomb) {
            tracing::warn!("cannot remove {}: {e}", tomb.display());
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
    database_changed(app, name);
    Ok(Json(definition_json(app, &db)))
}

/// A Database was created or its definition changed.
fn database_changed(app: &AppState, name: &str) {
    app.config_changed(
        ConfigPart::Databases,
        Some(name),
        Audience::Database(name.to_string()),
    );
}

async fn add_root(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
    ApiJson(root): ApiJson<RootInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let db = change_roots(&app, &name, |roots| {
        roots.push(root);
        Ok(())
    })?;
    app.audit_record(
        admin
            .record(&app, "root.add", &name)
            .detail("root added at the end of the list"),
    );
    Ok((StatusCode::CREATED, db))
}

/// Roots are addressed by their position in the Database's list.
async fn replace_root(
    State(app): Shared,
    admin: AdminUser,
    Path((name, index)): Path<(String, usize)>,
    ApiJson(root): ApiJson<RootInput>,
) -> Result<Json<Value>, ApiError> {
    let db = change_roots(&app, &name, |roots| {
        *roots.get_mut(index).ok_or_else(ApiError::not_found)? = root;
        Ok(())
    })?;
    app.audit_record(
        admin
            .record(&app, "root.replace", &name)
            .detail(format!("root {index}")),
    );
    Ok(db)
}

async fn delete_root(
    State(app): Shared,
    admin: AdminUser,
    Path((name, index)): Path<(String, usize)>,
) -> Result<Json<Value>, ApiError> {
    let db = change_roots(&app, &name, |roots| {
        if index >= roots.len() {
            return Err(ApiError::not_found());
        }
        roots.remove(index);
        Ok(())
    })?;
    app.audit_record(
        admin
            .record(&app, "root.delete", &name)
            .detail(format!("root {index}")),
    );
    Ok(db)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemapBody {
    rules: Vec<RemapInput>,
}

/// Replaces a Database's suggested Remap rules (ADR-0006).
async fn set_remap_suggestions(
    State(app): Shared,
    admin: AdminUser,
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
    database_changed(&app, &name);
    app.audit_record(
        admin
            .record(&app, "database.change", &name)
            .detail("suggested Remap rules"),
    );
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

/// Starts an Update of a Database now. It runs in the background (202); one
/// already queued or running for the Database is reported (409), not queued
/// twice. One that has just finished and is only writing its history entry is
/// waited for, so the trigger is accepted (202) as soon as the entry shows.
async fn trigger_update(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    match app
        .trigger_update_when_free(&name, Trigger::Manual, admin.requester())
        .await
    {
        Ok(phase) => Ok((StatusCode::ACCEPTED, Json(json!({"state": phase.name()})))),
        Err(TriggerError::UnknownDatabase) => Err(ApiError::not_found()),
        Err(TriggerError::Reserved(Phase::Busy)) => Err(database_busy(&name)),
        Err(TriggerError::Reserved(_)) => Err(update_in_progress(&name)),
        Err(TriggerError::Store(e)) => Err(e.into()),
    }
}

/// Stops the Database's Update, running or queued (202). The previous Index
/// stays in place and the history records `cancelled`. 409 `not_running`
/// when there is none.
async fn stop_update(
    State(app): Shared,
    admin: AdminUser,
    Path(name): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    match app.stop_update(&name) {
        Ok(()) => {
            app.audit_record(app.record_by(&admin.requester(), "update.stop", &name));
            Ok((StatusCode::ACCEPTED, Json(json!({"state": "stopping"}))))
        }
        Err(StopError::UnknownDatabase) => Err(ApiError::not_found()),
        Err(StopError::NotRunning) => {
            Err(ApiError::new(StatusCode::CONFLICT, "not_running")
                .with_args(json!({"database": name})))
        }
        Err(StopError::Store(e)) => Err(e.into()),
    }
}

#[derive(Deserialize)]
struct HistoryParams {
    limit: Option<usize>,
}

/// The Database's finished Updates, newest first (at most `limit`, default
/// 20). Admin only: failures name Scan paths (ADR-0006).
async fn update_history(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
    axum::extract::Query(params): axum::extract::Query<HistoryParams>,
) -> Result<Json<Value>, ApiError> {
    if !app.store.database_exists(&name)? {
        return Err(ApiError::not_found());
    }
    let limit = params
        .limit
        .unwrap_or(20)
        .min(crate::store::HISTORY_LIMIT as usize);
    let records = app.store.update_history(&name, limit)?;
    // The Index version the stored Error list states itself: a crash after
    // the Index was written leaves an older list beside the newer Index.
    let path = locate64_core::error_list_path(&app.data_dir, &name);
    let database = name.clone();
    let listed_version = crate::task::spawn_blocking(move || {
        // without the list there is no mark, and the history still answers
        let list = open_error_list(&path, &database).ok().flatten();
        list.map(|(version, _)| version)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    let updates: Vec<Value> = records
        .iter()
        .map(|u| {
            let state = match &u.outcome {
                UpdateOutcome::Succeeded { .. } => "succeeded",
                UpdateOutcome::Failed { .. } => "failed",
                UpdateOutcome::Cancelled => "cancelled",
            };
            let f = u.outcome.facts();
            let mut record = json!({
                "started": u.started,
                "finished": u.finished,
                "duration_ms": u.duration_ms,
                "trigger": u.trigger.name(),
                "state": state,
                "entries": f.entries,
                "error_count": f.error_count,
                "excluded_dirs": f.excluded_dirs,
                "errors": f.errors.iter().map(|e| json!({"path": e.path, "message": e.message})).collect::<Vec<_>>(),
                "failure": f.failure,
            });
            if u.index_version.is_some() && u.index_version == listed_version {
                record["error_list"] = Value::Bool(true);
            }
            record
        })
        .collect();
    Ok(Json(Value::Array(updates)))
}

/// Opens the stored Error list at `path` and reads the Index version its
/// header states. `None` if there is no list, or its header cannot be read.
/// All but a missing file is logged.
fn open_error_list(path: &std::path::Path, database: &str) -> std::io::Result<Option<(u64, File)>> {
    let warn = |e: &dyn std::fmt::Display| {
        tracing::warn!("cannot read the error list of `{database}`: {e}");
    };
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            warn(&e);
            return Err(e);
        }
    };
    Ok(
        match locate64_core::read_error_list_index_version(&mut file) {
            Ok(version) => Some((version, file)),
            Err(e) => {
                warn(&e);
                None
            }
        },
    )
}

/// The header naming the Index version of the Error list sent.
const INDEX_VERSION_HEADER: &str = "x-locate64-index-version";

/// The Database's stored Error list (ADR-0020), byte for byte. Admin only:
/// it names Scan paths, also ones outside every Access rule.
async fn error_list(
    State(app): Shared,
    _admin: AdminUser,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    // only a stored name, which is a plain file name, reaches the file system
    if !app.store.database_exists(&name)? {
        return Err(ApiError::not_found());
    }
    let path = locate64_core::error_list_path(&app.data_dir, &name);
    let read = crate::task::spawn_blocking(move || {
        // one handle, so that the header and the bytes are of one list even
        // if an Update replaces the file meanwhile
        let Some((version, mut file)) = open_error_list(&path, &name)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.rewind()
            .and_then(|()| file.read_to_end(&mut bytes))
            .inspect_err(|e| tracing::warn!("cannot read the error list of `{name}`: {e}"))?;
        Ok::<_, std::io::Error>(Some((version, bytes)))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    let Some((version, bytes)) = read else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "no_error_list"));
    };
    Ok((
        [
            (header::CONTENT_TYPE, "application/zstd".to_string()),
            (header::CACHE_CONTROL, "private, no-store".to_string()),
            (
                HeaderName::from_static(INDEX_VERSION_HEADER),
                version.to_string(),
            ),
        ],
        bytes,
    )
        .into_response())
}
