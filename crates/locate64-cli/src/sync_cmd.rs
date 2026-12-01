//! `locate64 remote sync`: keeps Synced indexes of a Server's Databases in
//! the platform cache directory (see `locate64_core::SyncedStorage`), and
//! the loading of those Synced indexes as Sources of `search`.
use crate::cli::{Cli, SyncArgs};
use crate::remote_cmd::{
    Stop, config_dir, explain, finish, login_hint, pick_server, read_config_text, read_token,
    remove_synced_mark,
};
use crate::server_client::{Client, Request, Trust};
use crate::{Failure, resolve_config_path};
use hyper::Method;
use locate64_core::{
    Conditions, Config, DEFAULT_GC_GRACE, FetchError, HttpExport, HttpGet, HttpReply, SavedState,
    ServerDef, ServerStorage, StateError, SyncError, SyncOptions, SyncState, SyncedDatabaseDef,
    SyncedIndex, SyncedSource, SyncedStorage, default_sync_dir, valid_database_name,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Why a Synced index written by a newer build is left alone.
const NEWER_BUILD: &str = "its Synced index was written by a newer locate64; use that version, \
     or `locate64 remote sync --forget {db}`";

/// Exit status for a Database that failed to sync (as for other errors).
const EXIT_FAILED: u8 = 2;

fn storage() -> Result<SyncedStorage, Failure> {
    default_sync_dir()
        .map(SyncedStorage::new)
        .ok_or_else(|| Failure("cannot determine the cache directory".into()))
}

fn server_storage(storage: &SyncedStorage, server: &ServerDef) -> ServerStorage {
    storage.server(&server.url, server.tls_fingerprint.as_ref())
}

pub fn run(cli: &Cli, args: &SyncArgs) -> Result<u8, Failure> {
    finish(try_run(cli, args))
}

fn try_run(cli: &Cli, args: &SyncArgs) -> Result<u8, Stop> {
    if let Some(bad) = args.databases.iter().find(|d| !valid_database_name(d)) {
        return Err(Stop::Error(format!("`{bad}` is not a Database name")));
    }
    let config_path = resolve_config_path(cli)?;
    let text = read_config_text(&config_path)?;
    let servers = Config::parse_servers(&text)
        .map_err(|e| Failure(format!("{}: {e}", config_path.display())))?;
    let server = pick_server(cli, &servers, args.server.as_deref())?;
    let storage = storage()?;
    let here = server_storage(&storage, &server);
    if args.forget {
        return Ok(forget(&config_path, &text, &server, &here, &args.databases));
    }
    // the named Databases, else the marked ones; a named one that is not marked
    // is synced with the defaults
    let jobs: Vec<SyncedDatabaseDef> = if args.databases.is_empty() {
        server.synced.clone()
    } else {
        args.databases
            .iter()
            .map(|name| {
                server
                    .synced
                    .iter()
                    .find(|d| &d.database == name)
                    .cloned()
                    .unwrap_or(SyncedDatabaseDef {
                        database: name.clone(),
                        folded_names: true,
                        automatic: false,
                    })
            })
            .collect()
    };
    if jobs.is_empty() {
        return Err(Stop::Error(format!(
            "no Databases are marked for syncing; name them, or add a \
             [servers.\"{}\".synced.<database>] table to the config",
            server.url
        )));
    }
    let token = read_token(cli, &config_dir(&config_path), &server)?;
    let trust = match server.tls_fingerprint.clone() {
        Some(pin) => Trust::Pinned(pin),
        None => Trust::System,
    };
    let client = Client::new(&server.url, trust).map_err(|e| explain(cli, &server.url, e))?;
    // several threads fetch Chunks at once, each blocking on the runtime
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(Failure::from)?;
    let signed_out = Arc::new(AtomicBool::new(false));
    let transport = Transport {
        client: Arc::new(client),
        handle: runtime.handle().clone(),
        token,
        signed_out: signed_out.clone(),
    };
    let mut failed = false;
    for job in &jobs {
        let outcome = sync_one(&server, &here, transport.clone(), job);
        match outcome {
            Ok(line) => println!("{line}"),
            Err(message) => {
                eprintln!("error: {}: {message}", job.database);
                failed = true;
            }
        }
        if signed_out.load(Ordering::Relaxed) {
            break;
        }
    }
    if signed_out.load(Ordering::Relaxed) {
        return Err(Stop::SignIn(format!(
            "the Server {} does not accept the stored token (it was revoked or has expired); \
             run `{}`",
            server.url,
            login_hint(cli, &server.url)
        )));
    }
    Ok(if failed { EXIT_FAILED } else { 0 })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Syncs one Database and keeps the new state; the report line, or why it
/// failed. The previous Synced index stays unless the Server withdrew access.
fn sync_one(
    server: &ServerDef,
    here: &ServerStorage,
    transport: Transport,
    job: &SyncedDatabaseDef,
) -> Result<String, String> {
    let name = &job.database;
    let file = here.state(&server.username, name);
    let mut store = here.chunks().map_err(|e| e.to_string())?;
    // a state this build cannot read is as good as none, unless a newer build
    // wrote it: that one stays as it is
    let previous = match file.load() {
        Err(StateError::Unsupported) => return Err(NEWER_BUILD.to_string().replace("{db}", name)),
        other => other.ok().flatten(),
    };
    let http = match previous {
        Some(p) => HttpExport::with_held(transport, name, p.etag, p.list),
        None => HttpExport::new(transport, name),
    };
    let folded = job.folded_names.into();
    let state = SyncState::new(SyncedSource::new(&server.url, name));
    let when = now();
    let result = locate64_core::sync(
        &state,
        &http,
        &http,
        &mut store,
        SyncOptions::new().folded_names(folded),
        when,
        &mut |_| {},
    );
    match result {
        Ok(report) => {
            let (etag, list) = http
                .held()
                .ok_or_else(|| "the Server's Chunk list was not kept".to_string())?;
            let saved = SavedState {
                list,
                etag,
                last_synced: when,
                folded_names: folded,
            };
            // the Index file first, so a state never lacks its file
            file.store_index(&saved, &store)
                .map_err(|e| format!("cannot store the Synced index: {e}"))?;
            file.save(&saved)
                .map_err(|e| format!("cannot store the Synced index: {e}"))?;
            here.collect_garbage(DEFAULT_GC_GRACE);
            Ok(format!(
                "{name}: synced Index version {}: fetched {} chunks ({} bytes), reused {} chunks ({} bytes)",
                report.index_version,
                report.fetched_chunks,
                report.fetched_bytes,
                report.reused_chunks,
                report.reused_bytes
            ))
        }
        Err(SyncError::Source(FetchError::AccessWithdrawn)) => {
            // `sync` dropped the Synced index from memory; what is kept on
            // disk goes too, with the Chunks only it needed
            let removed = here
                .forget(&server.username, name)
                .map_err(|e| format!("cannot delete the Synced index: {e}"))?;
            Err(format!(
                "access withdrawn: the Server no longer lets {} have this Database; \
                 deleted its Synced index ({removed} chunks removed)",
                server.username
            ))
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Deletes the Synced indexes of `databases`, the Chunks only they used, and
/// their marks in the config.
fn forget(
    config_path: &Path,
    config_text: &str,
    server: &ServerDef,
    here: &ServerStorage,
    databases: &[String],
) -> u8 {
    let mut code = 0;
    for name in databases {
        let had = here.state(&server.username, name).path().exists();
        let removed = match here.forget(&server.username, name) {
            Ok(removed) => removed,
            Err(e) => {
                eprintln!("error: {name}: cannot delete the Synced index: {e}");
                code = EXIT_FAILED;
                continue;
            }
        };
        if had {
            println!("{name}: forgot the Synced index ({removed} chunks removed)");
        } else {
            println!("{name}: no Synced index to forget");
        }
        // each removal edits the text as it is now, not as it was read
        let current = std::fs::read_to_string(config_path).unwrap_or_else(|_| config_text.into());
        match remove_synced_mark(config_path, &current, &server.url, name) {
            Ok(true) => println!("{name}: removed its mark from {}", config_path.display()),
            Ok(false) => {}
            Err(Failure(message)) => {
                eprintln!("error: {name}: {message}");
                code = EXIT_FAILED;
            }
        }
    }
    code
}

/// The pinned [`Client`] as the sync engine's blocking transport.
#[derive(Clone)]
struct Transport {
    client: Arc<Client>,
    handle: tokio::runtime::Handle,
    token: String,
    /// Set when the Server answered 401.
    signed_out: Arc<AtomicBool>,
}

impl HttpGet for Transport {
    fn get(&self, path: &str, conditions: Conditions<'_>) -> Result<HttpReply, String> {
        let mut request = Request::new(Method::GET, path);
        request.bearer = Some(&self.token);
        if let Some(etag) = conditions.if_none_match {
            request.headers.push(("if-none-match", etag.to_string()));
        }
        if let Some(etag) = conditions.chunk_list {
            request
                .headers
                .push(("locate64-chunk-list", etag.to_string()));
        }
        self.handle
            .block_on(async {
                let reply = self.client.send(request).await?;
                let (status, etag) = (reply.status, reply.etag.clone());
                // a refusal's body is of no use
                let body = reply.bytes().await?;
                Ok::<_, crate::server_client::ClientError>(HttpReply { status, etag, body })
            })
            .inspect(|reply| {
                if reply.status == 401 {
                    self.signed_out.store(true, Ordering::Relaxed);
                }
            })
            .map_err(|e| e.to_string())
    }
}

/// The Synced indexes `config` has stored states for, opened from their
/// assembled Index files: one per (Server, Database) of the User each Server
/// is signed in as. Needs no network. A Synced index that cannot be loaded is
/// reported by the second part (warnings for stderr) and left out; one whose
/// file had to be assembled again from the Chunks says so there too.
pub fn load_synced_indexes(config: &Config) -> (Vec<SyncedIndex>, Vec<String>) {
    let mut indexes = Vec::new();
    let mut warnings = Vec::new();
    let Ok(storage) = storage() else {
        return (indexes, warnings);
    };
    for server in config.servers() {
        let here = server_storage(&storage, server);
        let names = here.databases(&server.username);
        if names.is_empty() {
            continue;
        }
        for name in names {
            let file = here.state(&server.username, &name);
            let opened = match file.load() {
                Ok(Some(state)) => file
                    .open_index(&here, &state, SyncedSource::new(&server.url, &name))
                    .map_err(|e| e.to_string()),
                Ok(None) => continue,
                Err(StateError::Unsupported) => {
                    warnings.push(format!(
                        "warning: the Synced index of `{name}` from {}: {}",
                        server.url,
                        NEWER_BUILD.replace("{db}", &name)
                    ));
                    continue;
                }
                Err(e) => Err(e.to_string()),
            };
            match opened {
                Ok(opened) => {
                    if opened.reassembled {
                        warnings.push(format!(
                            "note: the Index file of the Synced index of `{name}` from {} was \
                             missing or damaged and was assembled again from its Chunks",
                            server.url
                        ));
                    }
                    indexes.push(opened.index);
                }
                Err(e) => warnings.push(format!(
                    "warning: the Synced index of `{name}` from {} cannot be read ({e}); \
                     run `locate64 remote sync {name}`",
                    server.url
                )),
            }
        }
    }
    (indexes, warnings)
}
