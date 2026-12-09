//! Raw content: `GET /api/v1/databases/{name}/content?path=…[&download=1]`
//! streams the bytes of one file Entry the caller may read.
//!
//! The Published path must be an Entry of the current Index version in the
//! caller's Rule-set filtered view and the caller needs the `content`
//! Permission; only then is it mapped to the Scan path of its Root (ADR-0006,
//! which no response mentions) and opened without following symlinks.
use crate::access::{Permission, effective_all};
use crate::api::{AppState, Shared};
use crate::audit::{Kind, Outcome};
use crate::auth::Viewer;
use crate::error::ApiError;
use crate::guest_limits::ContentGrant;
use crate::stream::GuestEnd;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use locate64_core::EntryKind;
use serde::Deserialize;
use std::fs::File;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::mpsc;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/databases/{name}/content", get(content))
        .route("/api/v1/databases/{name}/preview", get(preview))
        .route("/api/v1/databases/{name}/thumbnail", get(thumbnail))
        .layer(axum::middleware::map_response(safety_headers))
}

/// Every response of the content, preview and thumbnail routes (errors
/// included) says that a browser must not sniff it and may not run anything
/// in it.
async fn safety_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    response
}

/// Runs `work` on the blocking pool with the shared state.
async fn blocking<T: Send + 'static>(
    app: &Arc<AppState>,
    work: impl FnOnce(&AppState) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let app = app.clone();
    crate::task::spawn_blocking(move || work(&app))
        .await
        .map_err(|_| ApiError::internal())?
}

/// Writes the audit record of a request: who read (or tried to read) which
/// Published path of which Database, and the kind of request (`action`).
/// There is one record per request, whatever its Range or method.
fn audit_read(
    app: &AppState,
    user: &Viewer,
    action: &'static str,
    database: &str,
    path: &str,
    outcome: Outcome,
) {
    app.audit_record(
        app.record_by(&user.requester(), action, path)
            .outcome(outcome)
            .detail(format!("database={database}")),
    );
}

/// Audits a request refused for lack of the `content` Permission, at most
/// once a minute per User and kind of request. Other errors (a 404 for
/// anything not visible) are not audited.
fn audit_refusal(
    app: &AppState,
    user: &Viewer,
    action: &'static str,
    database: &str,
    path: &str,
    error: &ApiError,
) {
    if !error.is_no_content_permission() {
        return;
    }
    let key = format!("{action}:{}", user.pool_key());
    if app.should_audit(Kind::ContentRefused, &[key], 60) {
        audit_read(app, user, action, database, path, Outcome::Failure);
    }
}

#[derive(Deserialize)]
struct ContentQuery {
    path: Option<String>,
    download: Option<String>,
}

/// A file opened for serving, with what the response says about it.
struct Opened {
    file: File,
    size: u64,
    mtime: SystemTime,
    name: String,
    /// Where the file is on disk; for cache keys only, never in a response.
    scan_path: std::path::PathBuf,
}

async fn content(
    axum::extract::State(app): Shared,
    user: Viewer,
    Path(database): Path<String>,
    Query(q): Query<ContentQuery>,
    method: Method,
    request_headers: HeaderMap,
) -> Result<Response, ApiError> {
    let path = q.path.ok_or_else(ApiError::invalid_request)?;
    // A Guest whose budget is spent is turned away before anything is done
    // or audited as served.
    app.guest_content_check(&user)?;
    // subscribed before the file is opened, so a switch-off cannot fall
    // between the check and the body
    let end = app.guest_end_of(&user);
    let (owner, db, published) = (user.owner().to_string(), database.clone(), path.clone());
    let opened = blocking(&app, move |app| open_for(app, &owner, &db, &published)).await;
    let opened = match opened {
        Ok(opened) => opened,
        Err(e) => {
            audit_refusal(&app, &user, "content.read", &database, &path, &e);
            return Err(e);
        }
    };
    if app.guest_gone(&user.principal) {
        return Err(ApiError::unauthenticated());
    }
    let response = respond(
        opened,
        &request_headers,
        q.download.is_some_and(|d| d == "1"),
        method == Method::HEAD,
        end,
        &|bytes| app.guest_content_admit(&user, bytes),
    )?;
    // served (admitted), so audited as served
    audit_read(
        &app,
        &user,
        "content.read",
        &database,
        &path,
        Outcome::Success,
    );
    Ok(response)
}

#[derive(Deserialize)]
struct ThumbnailQuery {
    path: Option<String>,
    size: Option<String>,
}

/// What the blocking half of a thumbnail request found.
enum Prepared {
    /// Nothing to show: not a file, not an image, too big, or a remembered
    /// failure.
    None,
    Cached(Vec<u8>, locate64_core::content::ThumbnailFormat),
    /// An image to decode under `key`.
    Generate {
        key: String,
    },
}

/// `GET databases/{db}/thumbnail?path=…&size=…`: a thumbnail of an image
/// file whose longest side is at most `size` pixels (one of 128, 256 or 512;
/// any other is a 400), never enlarged and upright by its Exif orientation:
/// a JPEG, or a lossless WebP when the image has transparency. `204` says the
/// Entry has no thumbnail (not an image, over the size limit, undecodable, or
/// too slow to decode) and the client shows an icon; a failure is remembered
/// for a while. The errors are those of the preview endpoint.
async fn thumbnail(
    axum::extract::State(app): Shared,
    user: Viewer,
    Path(database): Path<String>,
    Query(q): Query<ThumbnailQuery>,
    method: Method,
) -> Result<Response, ApiError> {
    let head = method == Method::HEAD;
    use crate::thumbnails::{Limited, Lookup};
    use locate64_core::content::THUMBNAIL_BUCKETS;
    let path = q.path.ok_or_else(ApiError::invalid_request)?;
    let bucket: u32 = q
        .size
        .and_then(|s| s.parse().ok())
        .filter(|b| THUMBNAIL_BUCKETS.contains(b))
        .ok_or_else(ApiError::invalid_request)?;
    let none = || {
        let mut r = Response::new(Body::empty());
        *r.status_mut() = StatusCode::NO_CONTENT;
        r
    };
    app.guest_content_check(&user)?;
    let (owner, db, published) = (user.owner().to_string(), database.clone(), path.clone());
    let prepared = blocking(&app, move |app| {
        prepare_thumbnail(app, &owner, &db, &published, bucket)
    })
    .await;
    if let Err(e) = &prepared {
        audit_refusal(&app, &user, "content.thumbnail", &database, &path, e);
    }
    let prepared = prepared?;
    let key = match prepared {
        Prepared::None => return Ok(none()),
        Prepared::Cached(bytes, format) => return image_response(&app, &user, bytes, format, head),
        Prepared::Generate { key } => key,
    };
    // one decode per key at a time: a concurrent request for the same
    // thumbnail waits and then finds it cached. The guard is dropped only
    // after the outcome is recorded.
    let _flight = app.thumbnails.flight(&key).await;
    // the holder before us may have filled the cache: that needs no permit
    let cached = {
        let key = key.clone();
        blocking(&app, move |app| {
            Ok(app.thumbnails.lookup(&key, app.clock.now()))
        })
        .await?
    };
    match cached {
        Lookup::Hit(bytes, format) => return image_response(&app, &user, bytes, format, head),
        Lookup::Failed => return Ok(none()),
        Lookup::Miss => {}
    }
    // a miss that asked for generation is audited (a success only when an
    // image came out of it); a hit is only counted
    let audit_miss = |outcome| {
        audit_read(&app, &user, "content.thumbnail", &database, &path, outcome);
    };
    let worker = app.clone();
    let (owner, db, published) = (user.owner().to_string(), database.clone(), path.clone());
    let outcome = app
        .thumbnails
        .run(move || generate_thumbnail(&worker, &owner, &db, &published, bucket))
        .await;
    match outcome {
        Ok(result) => Ok(match result {
            Ok(Generated { made, from_cache }) => {
                let audited = |outcome| {
                    if !from_cache {
                        audit_miss(outcome);
                    }
                };
                match made {
                    Some((bytes, format)) => {
                        // admitted first: a refusal is not audited as served
                        match image_response(&app, &user, bytes, format, head) {
                            Ok(response) => {
                                audited(Outcome::Success);
                                response
                            }
                            Err(e) => {
                                audited(Outcome::RateLimited);
                                return Err(e);
                            }
                        }
                    }
                    None => {
                        audited(Outcome::Failure);
                        none()
                    }
                }
            }
            Err(e) => {
                if e.is_no_content_permission() {
                    audit_refusal(&app, &user, "content.thumbnail", &database, &path, &e);
                } else {
                    audit_miss(Outcome::Failure);
                }
                return Err(e);
            }
        }),
        // a job that never got a permit says nothing about the file; one that
        // ran too long is remembered (a finished job records its own outcome)
        Err(Limited::TimedOut { started }) => {
            audit_miss(Outcome::Failure);
            if started {
                app.thumbnails.store_failure(&key, app.clock.now());
            }
            Ok(none())
        }
        Err(Limited::Failed) => {
            audit_miss(Outcome::Failure);
            Err(ApiError::internal())
        }
    }
}

/// A thumbnail response; for the Guest it is admitted by its size against
/// the content budget, and all of it counts as sent.
fn image_response(
    app: &AppState,
    user: &Viewer,
    bytes: Vec<u8>,
    format: locate64_core::content::ThumbnailFormat,
    head: bool,
) -> Result<Response, ApiError> {
    // a HEAD sends no body, so it is charged nothing
    let sent = if head { 0 } else { bytes.len() as u64 };
    app.guest_content_admit(user, sent)?.sent(sent);
    let mut r = Response::new(Body::from(bytes));
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.content_type()),
    );
    Ok(r)
}

/// What a generation job came to.
struct Generated {
    made: Option<(Vec<u8>, locate64_core::content::ThumbnailFormat)>,
    /// Another request filled the cache while this one waited: nothing was
    /// generated, so nothing is audited.
    from_cache: bool,
}

/// What the shared first steps of a thumbnail request found.
enum Found {
    None,
    /// A failure remembered by the cache.
    Remembered,
    Cached(Vec<u8>, locate64_core::content::ThumbnailFormat),
    /// A file within the size limit that has no cached outcome yet.
    Miss {
        opened: Opened,
        key: String,
    },
}

/// Resolves the Entry for the caller, opens it and consults the cache.
fn find_thumbnail(
    app: &AppState,
    owner: &str,
    database: &str,
    path: &str,
    bucket: u32,
) -> Result<Found, ApiError> {
    use crate::thumbnails::{Lookup, Thumbnails};
    let Resolved { entry, .. } = resolve(app, owner, database, path)?;
    if entry.kind != EntryKind::File {
        return Ok(Found::None);
    }
    let opened = open_entry(app, database, &entry)?;
    let key = Thumbnails::key(&opened.scan_path, opened.size, opened.mtime, bucket);
    Ok(match app.thumbnails.lookup(&key, app.clock.now()) {
        Lookup::Hit(bytes, format) => Found::Cached(bytes, format),
        Lookup::Failed => Found::Remembered,
        Lookup::Miss => Found::Miss { opened, key },
    })
}

/// The kind of the opened file, read from its first bytes; the file is
/// rewound.
fn sniff_opened(opened: &mut Opened) -> Result<locate64_core::content::ContentKind, ApiError> {
    use locate64_core::content::{SNIFF_BYTES, sniff};
    use std::io::{Read, Seek};
    let mut head = Vec::new();
    (&mut opened.file)
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|_| ApiError::internal())?;
    opened.file.rewind().map_err(|_| ApiError::internal())?;
    Ok(sniff(&opened.name, &head))
}

/// Whether a file of this kind and size can be given a thumbnail here. The
/// size limit bounds the kinds that are decoded whole (images, SVG); a video
/// is streamed by ffmpeg, needs one to be present and is bounded by time.
fn thumbnailable(app: &AppState, kind: locate64_core::content::ContentKind, size: u64) -> bool {
    use locate64_core::content::ContentKind;
    match kind {
        ContentKind::Image => size <= app.thumbnails.max_source_bytes,
        ContentKind::Svg => {
            size <= app.thumbnails.max_source_bytes && app.thumbnails.has_svg_renderer()
        }
        ContentKind::Video => app.thumbnails.has_ffmpeg(),
        _ => false,
    }
}

/// Everything that needs no permit: the Entry, the cache, the sniff and the
/// size limit. The file is closed again; the worker opens it once it holds a
/// permit.
fn prepare_thumbnail(
    app: &AppState,
    owner: &str,
    database: &str,
    path: &str,
    bucket: u32,
) -> Result<Prepared, ApiError> {
    let (mut opened, key) = match find_thumbnail(app, owner, database, path, bucket)? {
        Found::None | Found::Remembered => return Ok(Prepared::None),
        Found::Cached(bytes, format) => return Ok(Prepared::Cached(bytes, format)),
        Found::Miss { opened, key } => (opened, key),
    };
    let kind = sniff_opened(&mut opened)?;
    Ok(if thumbnailable(app, kind, opened.size) {
        Prepared::Generate { key }
    } else {
        Prepared::None
    })
}

/// Decodes the image (rasterizes the SVG, takes a frame of the video) and
/// caches the outcome; `None` is "no thumbnail". Runs under a permit, so it
/// starts from the Entry again (the file may have changed while waiting, and
/// the request that held the key's turn before may have filled the cache).
fn generate_thumbnail(
    app: &AppState,
    owner: &str,
    database: &str,
    path: &str,
    bucket: u32,
) -> Result<Generated, ApiError> {
    use locate64_core::content::{ContentKind, ThumbnailLimits, thumbnail};
    let new = |made| Generated {
        made,
        from_cache: false,
    };
    let cached = |made| Generated {
        made,
        from_cache: true,
    };
    let (mut opened, key) = match find_thumbnail(app, owner, database, path, bucket)? {
        Found::None => return Ok(new(None)),
        Found::Remembered => return Ok(cached(None)),
        Found::Cached(bytes, format) => return Ok(cached(Some((bytes, format)))),
        Found::Miss { opened, key } => (opened, key),
    };
    let kind = sniff_opened(&mut opened)?;
    if !thumbnailable(app, kind, opened.size) {
        return Ok(new(None));
    }
    let limits = ThumbnailLimits {
        max_source_bytes: app.thumbnails.max_source_bytes,
        ..ThumbnailLimits::default()
    };
    // the encoded thumbnail, or none
    let made = match kind {
        // drawn in a process that is killed at the timeout
        ContentKind::Svg => app.thumbnails.svg_thumbnail(&opened.file, bucket),
        ContentKind::Video => app
            .thumbnails
            .video_frame(&opened.file, bucket)
            // the frame is an image like any other, made small by the same
            // path; its own limits are the defaults, not the file's
            .and_then(|png| {
                thumbnail(
                    std::io::Cursor::new(png),
                    bucket,
                    &ThumbnailLimits::default(),
                )
                .ok()
            })
            .map(|t| (t.bytes, t.format)),
        _ => thumbnail(&opened.file, bucket, &limits)
            .ok()
            .map(|t| (t.bytes, t.format)),
    };
    Ok(new(match made {
        Some((bytes, format)) => {
            app.thumbnails.store(&key, &bytes, format);
            Some((bytes, format))
        }
        None => {
            app.thumbnails.store_failure(&key, app.clock.now());
            None
        }
    }))
}

#[derive(Deserialize)]
struct PreviewQuery {
    path: Option<String>,
}

/// `GET databases/{db}/preview?path=…`: a JSON descriptor of what to show
/// for the Entry: `text`, `image`, `pdf`, `audio` or `video` (the last four
/// point at the raw-content URL), `folder`, or `none` with a reason
/// (`binary`, `symlink`, or for an archive that cannot be listed
/// `archive_encrypted`, `archive_corrupt`, `archive_unsupported` and
/// `archive_limit`). An `archive` descriptor carries `entries` (`name`,
/// `size`, `mtime` in Unix seconds or null, `is_dir`), `truncated`,
/// `remaining` (entries not listed) and `remaining_exact` (false when a
/// byte or time limit stopped the count, so there are at least that many).
///
/// There are two shapes of "nothing to show". A descriptor
/// `{"kind":"none","reason":…}` (200) says the Entry has no preview. An
/// error body (the shared `{code, …}` shape) says the request cannot be
/// served: 403 `no_content_permission` (the caller sees the Entry but lacks
/// `content`, for folders too), 404 `file_missing` (indexed, gone from
/// disk), plain 404 for anything that is not a visible Entry.
async fn preview(
    axum::extract::State(app): Shared,
    user: Viewer,
    Path(database): Path<String>,
    Query(q): Query<PreviewQuery>,
    method: Method,
) -> Result<Response, ApiError> {
    use axum::response::IntoResponse;
    let path = q.path.ok_or_else(ApiError::invalid_request)?;
    app.guest_content_check(&user)?;
    let (owner, db, published) = (user.owner().to_string(), database.clone(), path.clone());
    let descriptor = blocking(&app, move |app| describe(app, &owner, &db, &published)).await;
    let descriptor = match descriptor {
        Ok(d) => d,
        Err(e) => {
            audit_refusal(&app, &user, "content.preview", &database, &path, &e);
            return Err(e);
        }
    };
    let response = if user.principal == crate::auth::Principal::Guest {
        // the body is made once to know its size, which the Guest's budget
        // admits before it goes out; a User's is not counted
        let body = serde_json::to_vec(&descriptor).map_err(|_| ApiError::internal())?;
        // a HEAD sends no body, so it is charged nothing
        let sent = if method == Method::HEAD {
            0
        } else {
            body.len() as u64
        };
        app.guest_content_admit(&user, sent)?.sent(sent);
        let mut r = Response::new(Body::from(body));
        r.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        r
    } else {
        axum::Json(descriptor).into_response()
    };
    audit_read(
        &app,
        &user,
        "content.preview",
        &database,
        &path,
        Outcome::Success,
    );
    Ok(response)
}

fn describe(
    app: &AppState,
    owner: &str,
    database: &str,
    path: &str,
) -> Result<serde_json::Value, ApiError> {
    use locate64_core::content::{
        ArchiveError, ArchiveLimits, ContentKind, SNIFF_BYTES, archive_listing, sniff, text_preview,
    };
    use serde_json::json;
    use std::io::Read;

    let Resolved { entry, index } = resolve(app, owner, database, path)?;
    match entry.kind {
        EntryKind::Link => return Ok(json!({"kind": "none", "reason": "symlink"})),
        EntryKind::Dir => {
            // a directory Entry always has totals
            let totals = index
                .folder_totals_of(&entry.published_path)
                .unwrap_or_default();
            return Ok(json!({
                "kind": "folder",
                "entry_count": totals.entry_count,
                "folder_size": totals.size,
            }));
        }
        EntryKind::File => {}
    }
    let mut opened = open_entry(app, database, &entry)?;
    let mut head = Vec::new();
    (&mut opened.file)
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|_| ApiError::internal())?;
    let text_limit = app.deployment.content.text_preview_bytes;
    // the raw-content URL as the client reaches it, under the base path
    let url = || {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("path", &entry.published_path)
            .finish();
        format!(
            "{}/api/v1/databases/{database}/content?{query}",
            app.base_path()
        )
    };
    let kind = sniff(&opened.name, &head);
    let media = |kind: &str| json!({"kind": kind, "content_url": url()});
    Ok(match kind {
        // an SVG is shown through the browser's image path, which runs no script
        ContentKind::Image | ContentKind::Svg => media("image"),
        ContentKind::Pdf => media("pdf"),
        ContentKind::Audio => media("audio"),
        ContentKind::Video => media("video"),
        ContentKind::Archive => {
            use std::io::Seek;
            opened.file.rewind().map_err(|_| ApiError::internal())?;
            let limits = ArchiveLimits {
                max_entries: app.deployment.content.archive_listing_entries,
                ..ArchiveLimits::default()
            };
            match archive_listing(&opened.file, &opened.name, &limits) {
                Ok(l) => json!({
                    "kind": "archive",
                    "entries": l.entries.iter().map(|e| json!({
                        "name": e.name,
                        "size": e.size,
                        "mtime": e.mtime,
                        "is_dir": e.is_dir,
                    })).collect::<Vec<_>>(),
                    "truncated": l.remaining > 0 || l.remaining_is_lower_bound,
                    "remaining": l.remaining,
                    "remaining_exact": !l.remaining_is_lower_bound,
                }),
                Err(e) => json!({"kind": "none", "reason": match e {
                    ArchiveError::Encrypted => "archive_encrypted",
                    ArchiveError::Corrupt => "archive_corrupt",
                    ArchiveError::Unsupported => "archive_unsupported",
                    ArchiveError::LimitExceeded => "archive_limit",
                }}),
            }
        }
        ContentKind::Text | ContentKind::Other => {
            use std::io::Seek;
            opened.file.rewind().map_err(|_| ApiError::internal())?;
            match text_preview(&opened.file, text_limit).map_err(|_| ApiError::internal())? {
                Some(p) => json!({
                    "kind": "text",
                    "text": p.text,
                    "encoding": p.encoding.label(),
                    "truncated": p.truncated,
                }),
                None => json!({"kind": "none", "reason": "binary"}),
            }
        }
    })
}

/// Whether `path` is a plain absolute Published path: segments only (after
/// an optional UNC `//`, see `published_segments`), none empty, `.` or `..`,
/// no NUL, no trailing slash. On Windows also no `\` and no `:` in the first
/// segment (the host of a UNC path, else the drive) other than a drive
/// Root's `/C:` (ADR-0006): those are refused before anything is looked up
/// or opened.
fn plain_path(path: &str) -> Option<Vec<&str>> {
    let parsed = locate64_core::published_segments(path)?;
    let segments = &parsed.segments;
    if segments.iter().any(|s| s.contains('\0')) {
        return None;
    }
    // `\` separates folders on Windows, and a `:` in the first segment names
    // a drive or a stream: only a drive Root's own `/C:/...` form is a path
    #[cfg(windows)]
    {
        let first = segments[0];
        let drive = !parsed.unc && first.len() == 2 && first.as_bytes()[0].is_ascii_alphabetic();
        if path.contains('\\') || (first.contains(':') && !(drive && first.ends_with(':'))) {
            return None;
        }
    }
    Some(parsed.segments)
}

/// An Entry the caller may read the content of, with the Roots to find it in.
struct Resolved {
    entry: locate64_core::Entry,
    /// The caller's view of the Database's Index (Rule-set filtered).
    index: Arc<locate64_core::Index>,
}

/// Resolves `path` for the caller: an Entry of the current Index version in
/// their Rule-set filtered view, to which they hold the `content` Permission.
/// Everything that serves bytes starts here.
fn resolve(app: &AppState, owner: &str, database: &str, path: &str) -> Result<Resolved, ApiError> {
    plain_path(path).ok_or_else(ApiError::not_found)?;
    let only = [database.to_string()];
    let (databases, _) = app.databases_selected(owner, Some(&only)).map_err(|e| {
        // a hidden Database is indistinguishable from an unknown one
        if e.code() == "unknown_database" {
            ApiError::not_found()
        } else {
            e
        }
    })?;
    let index = databases
        .indexes()
        .find(|i| i.database() == Some(database))
        .ok_or_else(ApiError::not_found)?
        .clone();
    let entry = index.find(path).ok_or_else(ApiError::not_found)?;

    let effective = effective_all(&app.store, owner, &only)?
        .remove(database)
        .ok_or_else(ApiError::not_found)?;
    if effective.permission_at(&entry.published_path) != Some(Permission::Content) {
        return Err(ApiError::no_content_permission());
    }
    Ok(Resolved { entry, index })
}

/// Resolves and opens the file: Entry of the caller's view, `content`
/// Permission, regular file inside its Root.
fn open_for(app: &AppState, owner: &str, database: &str, path: &str) -> Result<Opened, ApiError> {
    let Resolved { entry, .. } = resolve(app, owner, database, path)?;
    match entry.kind {
        EntryKind::File => {}
        EntryKind::Dir | EntryKind::Link => return Err(ApiError::not_downloadable(entry.kind)),
    }
    open_entry(app, database, &entry)
}

/// Opens the file of a file Entry from its Root, without following symlinks.
fn open_entry(
    app: &AppState,
    database: &str,
    entry: &locate64_core::Entry,
) -> Result<Opened, ApiError> {
    let path = entry.published_path.as_str();
    let stored = app
        .store
        .database_definition(database)?
        .ok_or_else(ApiError::not_found)?;
    // the Root definitions as they are now, with their compiled exclusions
    let global = app.store.global_exclude()?;
    let definition =
        crate::definitions::database_def(&stored, &global).map_err(|_| ApiError::internal())?;
    // The Roots in the order the scan lets them win a Published path; the
    // first that has the file (and does not exclude it) is its source. If
    // the winning Root's file was deleted after the Update, a shadowed file
    // at the same Published path in a later Root may be served instead:
    // accepted, both are files of the same Database that the caller may read.
    let published: Vec<&str> = definition
        .roots()
        .iter()
        .map(|r| r.published_path())
        .collect();
    let mut opened = Err(OpenFailure::Missing);
    let mut scan_path = std::path::PathBuf::new();
    for (i, relative) in locate64_core::roots_covering(&published, path) {
        let root = &definition.roots()[i];
        let segments: Vec<&str> = relative.split('/').collect();
        match open_beneath(root, definition.one_filesystem(), &segments) {
            Err(OpenFailure::Missing) => continue,
            other => {
                scan_path = root.scan_path().join(&*relative);
                opened = other.map(|file| {
                    (
                        file,
                        segments.last().copied().unwrap_or_default().to_string(),
                    )
                });
                break;
            }
        }
    }
    let (file, name) = match opened {
        Ok(found) => found,
        Err(OpenFailure::Missing) => return Err(ApiError::file_missing()),
        Err(OpenFailure::Refused) => return Err(ApiError::not_found()),
        Err(OpenFailure::Io) => return Err(ApiError::internal()),
        Err(OpenFailure::Unsupported) => return Err(ApiError::content_unsupported()),
    };
    let metadata = file.metadata().map_err(|_| ApiError::internal())?;
    Ok(Opened {
        file,
        size: metadata.len(),
        mtime: metadata.modified().unwrap_or(UNIX_EPOCH),
        name,
        scan_path,
    })
}

// `open_beneath` (the only producer of `Refused`/`Io`) exists on unix and
// windows only
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
enum OpenFailure {
    /// A component does not exist.
    Missing,
    /// A symlink, a non-directory in the way, or a file that is not a
    /// regular file.
    Refused,
    Io,
    /// This platform has no safe way to open the file.
    #[cfg_attr(any(unix, windows), allow(dead_code))]
    Unsupported,
}

/// Whether a directory on another filesystem than the Root's is out of the
/// Root: the scan does not descend into one when `one_filesystem` is set.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
fn leaves_root_filesystem(one_filesystem: bool, root_device: u64, directory_device: u64) -> bool {
    one_filesystem && root_device != directory_device
}

/// Opens `segments` beneath `root`, refusing any symlink on the way (the
/// Root's own path may be one: it is the Admin's) and anything but a regular
/// file at the end. Each component is looked at without following symlinks
/// before it is opened, so a FIFO or device is never opened; the opened file
/// must then be the one looked at. A component that is missing under its NFC
/// spelling is looked up by the one directory name that has that NFC form
/// (several such names refuse: none is the right one). The Root's exclusions
/// are matched against the names as found on disk, like the scan does, even
/// where a normalizing filesystem finds a name under another spelling, and a
/// directory on another filesystem counts as missing under `one_filesystem`.
#[cfg(unix)]
fn open_beneath(
    root: &locate64_core::RootDef,
    one_filesystem: bool,
    segments: &[&str],
) -> Result<File, OpenFailure> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    fn is_kind(mode: libc::mode_t, kind: libc::mode_t) -> bool {
        mode & libc::S_IFMT == kind
    }
    fn look(dir: &OwnedFd, name: &CString) -> Result<libc::stat, OpenFailure> {
        // SAFETY: `st` is written by `fstatat` before it is read; the
        // descriptor is open and `name` is NUL-terminated.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &mut st,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc == 0 {
            return Ok(st);
        }
        Err(match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ENOENT | libc::ENOTDIR) => OpenFailure::Missing,
            _ => OpenFailure::Io,
        })
    }
    /// The names in the directory whose NFC form is `wanted`.
    fn nfc_matches(dir: &OwnedFd, wanted: &str) -> Result<Vec<CString>, OpenFailure> {
        // SAFETY: a duplicate of the descriptor is handed to `fdopendir`,
        // which owns it until `closedir`; entries are read before the next
        // `readdir` call.
        let dup = unsafe { libc::dup(dir.as_raw_fd()) };
        if dup < 0 {
            return Err(OpenFailure::Io);
        }
        let stream = unsafe { libc::fdopendir(dup) };
        if stream.is_null() {
            unsafe { libc::close(dup) };
            return Err(OpenFailure::Io);
        }
        let mut found = Vec::new();
        loop {
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            if name.to_str().is_ok_and(|n| locate64_core::nfc(n) == wanted) {
                found.push(name.to_owned());
            }
        }
        unsafe { libc::closedir(stream) };
        Ok(found)
    }

    use std::os::unix::fs::MetadataExt;
    let root_file = File::open(root.scan_path()).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => OpenFailure::Missing,
        _ => OpenFailure::Io,
    })?;
    let root_device = root_file.metadata().map_err(|_| OpenFailure::Io)?.dev();
    let mut dir: OwnedFd = root_file.into();
    let mut relative = String::new();
    for (i, segment) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        let mut name = CString::new(*segment).map_err(|_| OpenFailure::Refused)?;
        let st = match look(&dir, &name) {
            Err(OpenFailure::Missing) => {
                let mut matches = nfc_matches(&dir, &locate64_core::nfc(segment))?;
                if matches.len() > 1 {
                    return Err(OpenFailure::Refused);
                }
                name = matches.pop().ok_or(OpenFailure::Missing)?;
                look(&dir, &name)?
            }
            Ok(st) if segment.is_ascii() => st,
            Ok(_) => {
                // a normalizing filesystem (ZFS `normalization=formD`, APFS)
                // finds a name under spellings other than the one on disk,
                // and the exclusions must see the one on disk
                let mut matches = nfc_matches(&dir, &locate64_core::nfc(segment))?;
                if !matches.contains(&name) {
                    if matches.len() > 1 {
                        return Err(OpenFailure::Refused);
                    }
                    name = matches.pop().ok_or(OpenFailure::Missing)?;
                }
                look(&dir, &name)?
            }
            Err(other) => return Err(other),
        };
        // the name on disk, which is what the scan matched its exclusions on
        let Ok(disk_name) = name.to_str() else {
            return Err(OpenFailure::Missing);
        };
        if !relative.is_empty() {
            relative.push('/');
        }
        relative.push_str(disk_name);
        if root.excludes(&relative, is_kind(st.st_mode, libc::S_IFDIR)) {
            return Err(OpenFailure::Missing);
        }
        let wanted = if last { libc::S_IFREG } else { libc::S_IFDIR };
        if !is_kind(st.st_mode, wanted) {
            return Err(OpenFailure::Refused);
        }
        // `st_dev` is a narrower type on some platforms
        #[allow(clippy::unnecessary_cast)]
        let directory_device = st.st_dev as u64;
        if !last && leaves_root_filesystem(one_filesystem, root_device, directory_device) {
            return Err(OpenFailure::Missing);
        }
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | if last {
                libc::O_NONBLOCK
            } else {
                libc::O_DIRECTORY
            };
        // SAFETY: `dir` is an open descriptor and `name` a NUL-terminated
        // string that outlives the call.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err(match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::ENOENT) => OpenFailure::Missing,
                Some(libc::ELOOP | libc::ENOTDIR | libc::EISDIR | libc::ENXIO) => {
                    OpenFailure::Refused
                }
                _ => OpenFailure::Io,
            });
        }
        // SAFETY: `fd` was just returned by `openat` and is owned by no one else.
        let opened = unsafe { OwnedFd::from_raw_fd(fd) };
        // the name must still lead to what was looked at (it may have been
        // swapped in between)
        // SAFETY: `fstat` fills `now` for the open descriptor.
        let mut now: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(opened.as_raw_fd(), &mut now) } != 0 {
            return Err(OpenFailure::Io);
        }
        if now.st_dev != st.st_dev || now.st_ino != st.st_ino || !is_kind(now.st_mode, wanted) {
            return Err(OpenFailure::Refused);
        }
        dir = opened;
    }
    Ok(File::from(dir))
}

/// On Windows every component is opened from the handle of the one before
/// it, as itself, so links on the way are refused: see `content/windows.rs`.
#[cfg(windows)]
use windows::open_beneath;

#[cfg(windows)]
mod windows;

/// Not supported elsewhere: there is no race-free way here to refuse
/// symlinks on the way, and the content endpoint must not follow them.
#[cfg(not(any(unix, windows)))]
fn open_beneath(
    _root: &locate64_core::RootDef,
    _one_filesystem: bool,
    _segments: &[&str],
) -> Result<File, OpenFailure> {
    Err(OpenFailure::Unsupported)
}

/// What a `Range` header asks for.
#[derive(Debug, PartialEq, Eq)]
enum RangeRequest {
    /// No usable range: answer with the whole file.
    Whole,
    /// Inclusive byte positions inside the file.
    Bytes(u64, u64),
    Unsatisfiable,
}

/// A single `bytes=` range; anything malformed or with several ranges is
/// ignored (the whole file is sent), which HTTP allows.
fn parse_range(value: &str, size: u64) -> RangeRequest {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return RangeRequest::Whole;
    };
    if spec.contains(',') {
        return RangeRequest::Whole;
    }
    let Some((from, to)) = spec.trim().split_once('-') else {
        return RangeRequest::Whole;
    };
    let number = |t: &str| {
        (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse::<u64>().ok())
    };
    match (number(from), number(to)) {
        (None, Some(Some(suffix))) if from.is_empty() => {
            if suffix == 0 || size == 0 {
                RangeRequest::Unsatisfiable
            } else {
                RangeRequest::Bytes(size.saturating_sub(suffix), size - 1)
            }
        }
        (Some(Some(start)), None) if to.is_empty() => {
            if start >= size {
                RangeRequest::Unsatisfiable
            } else {
                RangeRequest::Bytes(start, size - 1)
            }
        }
        (Some(Some(start)), Some(Some(end))) => {
            if end < start {
                RangeRequest::Whole
            } else if start >= size {
                RangeRequest::Unsatisfiable
            } else {
                RangeRequest::Bytes(start, end.min(size - 1))
            }
        }
        _ => RangeRequest::Whole,
    }
}

/// Builds the response. `admit` is asked, once the bytes to send are known,
/// whether they may go out (see `GuestLimits::content_admit`: a response of
/// no bytes, which a HEAD, a 416 and an empty file all are, asks with 0, so
/// they are refused only when the budget is spent and charge nothing); its
/// error is the answer, and its grant is told what the body hands out.
fn respond(
    opened: Opened,
    request: &HeaderMap,
    download: bool,
    head: bool,
    end: GuestEnd,
    admit: &dyn Fn(u64) -> Result<ContentGrant, ApiError>,
) -> Result<Response, ApiError> {
    let Opened {
        file,
        size,
        mtime,
        name,
        ..
    } = opened;
    let since_epoch = mtime.duration_since(UNIX_EPOCH).unwrap_or_default();
    let etag = format!(
        "\"{size:x}-{:x}{:09x}\"",
        since_epoch.as_secs(),
        since_epoch.subsec_nanos()
    );
    let last_modified = http_date(since_epoch.as_secs());
    let header_text = |name: header::HeaderName| {
        request
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
    };
    // a range is honoured only while If-Range names the file as it is now;
    // only a strong ETag does (the date form is too coarse to trust)
    let range_applies = header_text(header::IF_RANGE).is_none_or(|v| v == etag);
    let range = match header_text(header::RANGE) {
        Some(v) if range_applies => parse_range(v, size),
        _ => RangeRequest::Whole,
    };

    let mut response = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, etag)
        .header(header::LAST_MODIFIED, last_modified)
        .header(header::CACHE_CONTROL, "private, no-cache");
    let (kind, executable) = content_type(&name);
    response = response.header(header::CONTENT_TYPE, kind);
    if download || executable {
        response = response.header(header::CONTENT_DISPOSITION, disposition(&name));
    }
    let (status, start, length) = match range {
        RangeRequest::Whole => (StatusCode::OK, 0, size),
        RangeRequest::Bytes(start, end) => {
            response =
                response.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"));
            (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
        }
        RangeRequest::Unsatisfiable => {
            let _no_bytes = admit(0)?;
            return Ok(response
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .header(header::CONTENT_LENGTH, 0)
                .body(Body::empty())
                .expect("valid response"));
        }
    };
    // a HEAD sends no body, so it costs no bytes
    let grant = admit(if head { 0 } else { length })?;
    let body = if head {
        Body::empty()
    } else {
        Body::from_stream(FileStream::start(file, start, length, end, grant))
    };
    Ok(response
        .status(status)
        .header(header::CONTENT_LENGTH, length)
        .body(body)
        .expect("valid response"))
}

/// Bytes queued for a client that is not reading yet.
const QUEUED_CHUNKS: usize = 4;
const CHUNK: u64 = 64 * 1024;

/// The response body: a range of the file read in chunks by a task that
/// stops when the body is dropped (the client went away).
struct FileStream {
    rx: mpsc::Receiver<std::io::Result<Bytes>>,
}

impl FileStream {
    /// With a Guest's `end`, the task stops reading at the switch-off, even
    /// while the client is not reading; the body then ends short, after any
    /// chunks already queued (at most `QUEUED_CHUNKS`).
    fn start(
        file: File,
        start: u64,
        length: u64,
        mut end: GuestEnd,
        mut grant: ContentGrant,
    ) -> FileStream {
        let (tx, rx) = mpsc::channel(QUEUED_CHUNKS);
        crate::task::spawn(async move {
            let mut file = tokio::fs::File::from_std(file);
            if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
                let _ = tx.send(Err(std::io::ErrorKind::Other.into())).await;
                return;
            }
            let mut left = length;
            while left > 0 {
                let mut buf = vec![0u8; left.min(CHUNK) as usize];
                // a file that shrank mid-download ends the body early, which
                // the client sees as a broken response, not as a shorter file
                if let Err(e) = file.read_exact(&mut buf).await {
                    let _ = tx.send(Err(e)).await;
                    return;
                }
                let chunk = buf.len() as u64;
                left -= chunk;
                tokio::select! {
                    biased;
                    () = end.fired() => return,
                    sent = tx.send(Ok(Bytes::from(buf))) => {
                        if sent.is_err() {
                            return;
                        }
                        grant.sent(chunk);
                    }
                }
            }
        });
        FileStream { rx }
    }
}

impl futures_core::Stream for FileStream {
    type Item = std::io::Result<Bytes>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.get_mut().rx.poll_recv(cx)
    }
}

/// The media type by extension, and whether a browser could execute the
/// type (so it is only ever served as an attachment).
fn content_type(name: &str) -> (&'static str, bool) {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => ("text/html; charset=utf-8", true),
        "xhtml" => ("application/xhtml+xml", true),
        "svg" => ("image/svg+xml", true),
        "xml" => ("application/xml", true),
        "txt" | "log" | "md" => ("text/plain; charset=utf-8", false),
        "json" => ("application/json", false),
        "pdf" => ("application/pdf", false),
        "png" => ("image/png", false),
        "jpg" | "jpeg" => ("image/jpeg", false),
        "gif" => ("image/gif", false),
        "webp" => ("image/webp", false),
        "mp3" => ("audio/mpeg", false),
        "ogg" | "oga" => ("audio/ogg", false),
        "wav" => ("audio/wav", false),
        "flac" => ("audio/flac", false),
        "mp4" | "m4v" => ("video/mp4", false),
        "webm" => ("video/webm", false),
        "mkv" => ("video/x-matroska", false),
        "zip" => ("application/zip", false),
        _ => ("application/octet-stream", false),
    }
}

/// `attachment` with an ASCII fallback name and the real one as RFC 5987
/// `filename*`.
fn disposition(name: &str) -> HeaderValue {
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}"
    ))
    .expect("ASCII only, no control characters")
}

/// An HTTP date (IMF-fixdate) for seconds since the epoch.
fn http_date(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let t = locate64_core::civil_from_unix(secs as i64);
    // 1970-01-01 was a Thursday
    let weekday = ((secs / 86_400 + 4) % 7) as usize;
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        DAYS[weekday],
        t.day,
        MONTHS[(t.month - 1) as usize],
        t.year,
        t.hour,
        t.minute,
        t.second
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_on_another_filesystem_is_out_of_the_root_only_under_one_filesystem() {
        assert!(leaves_root_filesystem(true, 1, 2));
        assert!(!leaves_root_filesystem(true, 1, 1));
        assert!(!leaves_root_filesystem(false, 1, 2));
    }

    #[test]
    fn dates_are_imf_fixdate() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_date(1_700_000_000), "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(http_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    }
}

#[cfg(all(test, windows))]
mod plain_path_tests {
    use super::plain_path;

    #[test]
    fn a_unc_host_with_a_colon_is_refused_and_plain_ones_pass() {
        for bad in ["//C:/x", "//host:s/x", "/C:x/y", "/a:b"] {
            assert!(plain_path(bad).is_none(), "{bad}");
        }
        for good in ["//host/share/x", "/C:/x", "/a/b"] {
            assert!(plain_path(good).is_some(), "{good}");
        }
        assert!(plain_path("///x").is_none());
    }
}
