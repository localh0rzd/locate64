//! Exports and Chunks for sync (ADR-0004, ADR-0007): the caller's Chunk list
//! at `GET /api/v1/databases/{name}/export` and its Chunks at
//! `GET /api/v1/chunks/{hash}`.
//!
//! An Export is built lazily, once per (Database, Index version, Rule-set
//! identity): concurrent first requests wait on one build, and Users with
//! identical rules share the Chunk list and the stored Chunks. A Chunk is
//! served only when it is in a Chunk list built for a Rule set the caller
//! has now on some Database; anything else is a 404 that does not tell
//! whether the Chunk exists.
//!
//! The Chunk lists stay in memory for the life of the process and the Chunks
//! on disk under `chunks/` in the data directory; pruning them (retained
//! Index versions, a cache cap, "version gone") is a later ticket and extends
//! [`Exports`] (`lists` is keyed so that a version can be dropped alone).
use crate::access::Visibility;
use crate::api::{AppState, Shared};
use crate::auth::AuthUser;
use crate::error::ApiError;
use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use locate64_core::{ChunkHash, ChunkList, ChunkStore, ChunkStoreError, DirChunkStore, RuleSet};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::OnceCell;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/databases/{name}/export", get(export))
        .route("/api/v1/chunks/{hash}", get(chunk))
}

/// What a test may hook into the Export service: called with the Database's
/// name.
#[derive(Clone)]
pub struct ExportHook(pub Arc<dyn Fn(&str) + Send + Sync>);

impl std::fmt::Debug for ExportHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExportHook")
    }
}

/// One Export: its Chunk list, the hashes in it (to authorize a Chunk
/// request) and the list's JSON, kept so a repeat request costs no encoding.
struct Built {
    list: ChunkList,
    hashes: HashSet<ChunkHash>,
    body: String,
}

type Cell = Arc<OnceCell<Arc<Built>>>;

/// The directory Chunk store shared by every Export, opened once. A handle
/// is a cheap copy: each `put` is atomic on disk and `get` only reads, so
/// building an Export and serving a Chunk need no lock.
struct SharedStore {
    dir: PathBuf,
    open: OnceLock<DirChunkStore>,
}

impl SharedStore {
    fn handle(&self) -> Result<DirChunkStore, ChunkStoreError> {
        if let Some(store) = self.open.get() {
            return Ok(store.clone());
        }
        let store = DirChunkStore::open(&self.dir)?;
        Ok(self.open.get_or_init(|| store).clone())
    }
}

/// The Export cache and the Chunk store behind it.
pub struct Exports {
    store: SharedStore,
    data_dir: PathBuf,
    /// Keys the Rule-set part of an ETag, read (or made) on first use.
    etag_key: OnceLock<[u8; 32]>,
    /// Held while the key is read or made, so that two first requests do
    /// not see a half-written file.
    key_init: Mutex<()>,
    /// By (Database, Rule-set identity), then Index version.
    lists: Mutex<HashMap<(String, String), BTreeMap<u64, Cell>>>,
    requested: Option<ExportHook>,
    before_build: Option<ExportHook>,
}

impl Exports {
    pub fn new(
        data_dir: &std::path::Path,
        requested: Option<ExportHook>,
        before_build: Option<ExportHook>,
    ) -> Exports {
        Exports {
            store: SharedStore {
                dir: data_dir.join("chunks"),
                open: OnceLock::new(),
            },
            data_dir: data_dir.to_path_buf(),
            etag_key: OnceLock::new(),
            key_init: Mutex::new(()),
            lists: Mutex::default(),
            requested,
            before_build,
        }
    }

    fn cell(&self, database: &str, identity: &str, version: u64) -> Cell {
        let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists
            .entry((database.to_string(), identity.to_string()))
            .or_default()
            .entry(version)
            .or_default()
            .clone()
    }

    /// A built Export, if there is one for the pair.
    fn cached(&self, database: &str, identity: &str, version: u64) -> Option<Arc<Built>> {
        let lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists
            .get(&(database.to_string(), identity.to_string()))?
            .get(&version)?
            .get()
            .cloned()
    }

    /// The Export of `index` for `rules`, built on first request. Callers
    /// asking for the same pair meanwhile wait for that one build; a failed
    /// build is not kept. The build runs in a task of its own, so it
    /// finishes (and is kept) even if every caller has gone.
    async fn get(
        &self,
        database: &str,
        index: Arc<locate64_core::Index>,
        rules: RuleSet,
    ) -> Result<Arc<Built>, ApiError> {
        let identity = rules.identity();
        if let Some(hook) = &self.requested {
            (hook.0)(database);
        }
        if let Some(built) = self.cached(database, &identity, index.version()) {
            return Ok(built);
        }
        let cell = self.cell(database, &identity, index.version());
        let store = self.store.handle().map_err(|_| ApiError::internal())?;
        let hook = self.before_build.clone();
        let name = database.to_string();
        tokio::spawn(async move {
            cell.get_or_try_init(|| async move {
                tokio::task::spawn_blocking(move || {
                    if let Some(hook) = hook {
                        (hook.0)(&name);
                    }
                    build(&index, &rules, store)
                })
                .await
                .map_err(|_| ApiError::internal())?
            })
            .await
            .cloned()
        })
        .await
        .map_err(|_| ApiError::internal())?
    }

    /// The ETag of an Export: the Index version and a keyed hash of the
    /// Rule-set identity. The identity alone is an unkeyed hash of the rules'
    /// paths, which a restricted User could use to confirm guesses of hidden
    /// folder names, so it never leaves the Server. The key is a secret in
    /// the data directory, made on first use.
    fn etag(&self, version: u64, rules: &RuleSet) -> Result<String, ApiError> {
        let key = match self.etag_key.get() {
            Some(key) => *key,
            None => {
                let _init = self.key_init.lock().unwrap_or_else(|e| e.into_inner());
                let key = read_or_make_key(&self.data_dir).map_err(|_| ApiError::internal())?;
                *self.etag_key.get_or_init(|| key)
            }
        };
        let tag = blake3::keyed_hash(&key, rules.identity().as_bytes());
        Ok(format!("\"{version}-{}\"", tag.to_hex()))
    }

    /// Whether a Chunk list built for `rules` on `database` holds `hash`.
    fn sees(&self, database: &str, rules: &RuleSet, hash: &ChunkHash) -> bool {
        let lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
        lists
            .get(&(database.to_string(), rules.identity()))
            .is_some_and(|versions| {
                versions
                    .values()
                    .filter_map(|cell| cell.get())
                    .any(|built| built.hashes.contains(hash))
            })
    }
}

/// The secret that keys ETags, derived from a random seed kept in
/// `export-etag.key` of the data directory (made on first use, readable by
/// the Server's user only). A separate derived key, so the seed is never
/// used raw.
fn read_or_make_key(dir: &std::path::Path) -> std::io::Result<[u8; 32]> {
    use std::io::Write;
    let path = dir.join("export-etag.key");
    let seed = loop {
        match std::fs::read(&path) {
            Ok(bytes) if bytes.len() == 32 => break bytes,
            Ok(_) => return Err(std::io::Error::other("export-etag.key is damaged")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let seed: [u8; 32] = rand::RngExt::random(&mut rand::rng());
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                match options.open(&path) {
                    Ok(mut file) => {
                        file.write_all(&seed)?;
                        file.sync_all()?;
                        break seed.to_vec();
                    }
                    // another thread made it first: read theirs
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        }
    };
    Ok(blake3::derive_key("locate64 export etag v1", &seed))
}

fn build(
    index: &locate64_core::Index,
    rules: &RuleSet,
    mut store: DirChunkStore,
) -> Result<Arc<Built>, ApiError> {
    let export = index.export(rules).map_err(|_| ApiError::internal())?;
    let list = export.chunk(&mut store).map_err(|_| ApiError::internal())?;
    let hashes = list
        .main()
        .iter()
        .chain(list.folded().unwrap_or_default())
        .map(|c| c.hash)
        .collect();
    let body = list.to_json().to_string();
    Ok(Arc::new(Built { list, hashes, body }))
}

/// The rules a Visibility stands for; `None` for a Database hidden from the
/// User.
fn rules_of(visibility: &Visibility) -> Option<RuleSet> {
    match visibility {
        Visibility::Hidden => None,
        Visibility::Full => Some(RuleSet::new().allow("/").expect("`/` is a rule path")),
        Visibility::Restricted(rules) => Some(rules.clone()),
    }
}

/// What a request for an Export starts from.
struct Resolved {
    index: Arc<locate64_core::Index>,
    rules: RuleSet,
    etag: String,
}

/// The current Index of `database` and the Rule set `username` has on it, as
/// they are now. A Database that is unknown, hidden from the User (access
/// withdrawn), or never updated is the same 404, which a client takes as
/// "delete this Synced index".
fn resolve(app: &AppState, username: &str, database: &str) -> Result<Resolved, ApiError> {
    let (databases, names) = app.databases()?;
    let visibility = app.visibility_of(username, &names)?;
    let rules = visibility
        .get(database)
        .and_then(rules_of)
        .ok_or_else(ApiError::not_found)?;
    let index = databases
        .indexes()
        .find(|i| i.database() == Some(database))
        .ok_or_else(ApiError::not_found)?
        .clone();
    let etag = app.exports.etag(index.version(), &rules)?;
    Ok(Resolved { index, rules, etag })
}

/// [`resolve`] on the blocking pool (it reads the store and maybe a file).
async fn resolve_now(
    app: &Arc<AppState>,
    username: &str,
    database: &str,
) -> Result<Resolved, ApiError> {
    let (app, username, database) = (app.clone(), username.to_string(), database.to_string());
    tokio::task::spawn_blocking(move || resolve(&app, &username, &database))
        .await
        .map_err(|_| ApiError::internal())?
}

/// Whether an `If-None-Match` header names `etag` (or `*`), in either its
/// strong or weak form.
fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == etag)
}

fn not_modified(etag: &str, cache_control: &'static str) -> Response {
    let mut r = Response::new(axum::body::Body::empty());
    *r.status_mut() = StatusCode::NOT_MODIFIED;
    r.headers_mut()
        .insert(header::ETAG, HeaderValue::from_str(etag).expect("ascii"));
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    r
}

/// For each Database the User sees whose Export for their Rule set and the
/// current Index version is already built, `(export size, has Folded names)`.
/// Never builds one: the Databases list is on the path of every page load.
pub(crate) fn cached_summaries(
    app: &AppState,
    username: &str,
) -> Result<HashMap<String, (u64, bool)>, ApiError> {
    let (databases, names) = app.databases()?;
    let mut out = HashMap::new();
    for (name, visibility) in app.visibility_of(username, &names)? {
        let (Some(rules), Some(index)) = (
            rules_of(&visibility),
            databases
                .indexes()
                .find(|i| i.database() == Some(name.as_str())),
        ) else {
            continue;
        };
        if let Some(built) = app
            .exports
            .cached(&name, &rules.identity(), index.version())
        {
            out.insert(
                name,
                (built.list.export_size(), built.list.folded().is_some()),
            );
        }
    }
    Ok(out)
}

/// `GET databases/{name}/export`: the Chunk list of the caller's Export of
/// the current Index version, with an `ETag` of that version and a keyed
/// hash of the Rule-set identity. A matching `If-None-Match` is a `304`; if
/// this process has not built that Export yet (after a restart) it is built
/// (or awaited) first, so the Chunks a resumed sync asks for next are
/// served.
async fn export(
    axum::extract::State(app): Shared,
    user: AuthUser,
    Path(database): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    const CACHE: &str = "private, no-cache";
    let Resolved { index, rules, etag } = resolve_now(&app, &user.username, &database).await?;
    let unchanged = matches_etag(&headers, &etag);
    let built = app.exports.get(&database, index, rules).await?;
    if unchanged {
        return Ok(not_modified(&etag, CACHE));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, CACHE.to_string()),
        ],
        built.body.clone(),
    )
        .into_response())
}

/// A hash as written in a URL: 64 lowercase hex digits and nothing else.
fn parse_hash(text: &str) -> Option<ChunkHash> {
    let canonical =
        text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    canonical.then(|| ChunkHash::from_hex(text)).flatten()
}

/// `GET chunks/{hash}`: the stored (zstd) bytes of a Chunk the caller's Rule
/// set can see in a retained Chunk list; any other hash is a 404.
async fn chunk(
    axum::extract::State(app): Shared,
    user: AuthUser,
    Path(text): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    const CACHE: &str = "private, max-age=31536000, immutable";
    let hash = parse_hash(&text).ok_or_else(ApiError::invalid_request)?;
    let etag = format!("\"{hash}\"");
    let revalidating = matches_etag(&headers, &etag);
    let worker = app.clone();
    let username = user.username.clone();
    // authorised first, so a Chunk the User may not see is a 404 whatever
    // they send; a revalidation then reads no file
    let bytes = tokio::task::spawn_blocking(move || {
        let (_, names) = worker.databases()?;
        let mut visible = worker
            .visibility_of(&username, &names)?
            .into_iter()
            .filter_map(|(d, v)| rules_of(&v).map(|r| (d, r)));
        if !visible.any(|(d, r)| worker.exports.sees(&d, &r, &hash)) {
            return Err(ApiError::not_found());
        }
        if revalidating {
            return Ok(None);
        }
        match worker.exports.store.handle().map(|s| s.get(&hash)) {
            Ok(Ok(Some(bytes))) => Ok(Some(bytes)),
            Ok(Ok(None)) => Err(ApiError::not_found()),
            _ => Err(ApiError::internal()),
        }
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let Some(bytes) = bytes else {
        return Ok(not_modified(&etag, CACHE));
    };
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, CACHE.to_string()),
        ],
        bytes,
    )
        .into_response())
}
