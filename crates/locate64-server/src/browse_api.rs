//! The Admin's folder browser: the subfolders of a folder on the Server's
//! own filesystem (not the Index: the folder may not be indexed yet).
use crate::api::{AdminUser, AppState, Shared};
use crate::audit::Outcome;
use crate::error::ApiError;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// Entries one listing carries at most.
const MAX_ENTRIES: usize = 2000;

#[cfg(windows)]
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/admin/browse", get(browse))
}

#[derive(Deserialize)]
struct Params {
    path: Option<String>,
}

struct Entry {
    name: String,
    symlink: bool,
    hidden: bool,
}

struct Listing {
    entries: Vec<Entry>,
    truncated: bool,
}

/// Hidden by the platform's rule: the Hidden attribute on Windows, a
/// leading dot elsewhere. Unknown (no metadata) counts as not hidden on
/// Windows.
fn is_hidden(name: &str, meta: Option<&std::fs::Metadata>) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let _ = name;
        meta.is_some_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        name.starts_with('.')
    }
}

/// Whether `path` names a folder by walking up and down: a `.` or `..`
/// segment would let `parent` point back down.
fn has_dot_segment(path: &str) -> bool {
    let is_sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    path.split(is_sep).any(|s| s == "." || s == "..")
}

fn list(path: &Path, log: &crate::LogSink) -> Result<Listing, ApiError> {
    use std::io::ErrorKind;
    let map = |e: std::io::Error| match e.kind() {
        // a file in the middle of the path, or a name the OS cannot hold
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidFilename => {
            ApiError::not_found()
        }
        ErrorKind::PermissionDenied => ApiError::new(StatusCode::FORBIDDEN, "permission_denied"),
        _ => {
            log(&format!("browse {}: {e}", path.display()));
            ApiError::internal()
        }
    };
    if !std::fs::metadata(path).map_err(map)?.is_dir() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "not_a_directory"));
    }
    let mut entries = Vec::new();
    for item in std::fs::read_dir(path).map_err(map)? {
        let Ok(item) = item else { continue };
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        let symlink = file_type.is_symlink();
        // a symlink is listed when it points at a folder; never entered
        let is_dir = if symlink {
            std::fs::metadata(item.path()).is_ok_and(|m| m.is_dir())
        } else {
            file_type.is_dir()
        };
        if !is_dir {
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        let hidden = is_hidden(&name, item.metadata().ok().as_ref());
        entries.push(Entry {
            name,
            symlink,
            hidden,
        });
    }
    // ASCII case folded, ties broken by bytes
    entries.sort_by(|a, b| {
        let fold = |s: &str| s.to_ascii_lowercase();
        fold(&a.name)
            .cmp(&fold(&b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    let truncated = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    Ok(Listing { entries, truncated })
}

async fn browse(
    State(app): Shared,
    admin: AdminUser,
    Query(params): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let path = params.path.unwrap_or_default();
    let p = Path::new(&path);
    let result = if path.is_empty() || !p.is_absolute() || has_dot_segment(&path) {
        Err(ApiError::invalid_request())
    } else {
        let (owned, log) = (p.to_path_buf(), app.log.clone());
        tokio::task::spawn_blocking(move || list(&owned, &log))
            .await
            .map_err(|_| ApiError::internal())?
    };
    let record = admin.record(&app, "folder.browse", &path);
    app.audit_record(match &result {
        Ok(_) => record,
        Err(_) => record.outcome(Outcome::Failure),
    });
    let listing = result?;
    Ok(Json(json!({
        "path": path,
        "parent": p.parent().map(|d| d.to_string_lossy().into_owned()),
        "entries": listing.entries.iter().map(|e| json!({
            "name": e.name,
            "is_dir": true,
            "symlink": e.symlink,
            "hidden": e.hidden,
        })).collect::<Vec<_>>(),
        "truncated": listing.truncated,
    })))
}
