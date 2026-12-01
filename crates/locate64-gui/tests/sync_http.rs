//! A Synced index kept up to date over HTTP: the real native transport and the
//! sync engine against an in-process Server (`.scratch/export-sync/issues/06`).
//! Updates are stood in for by replacing a Database's Index file and
//! restarting the Server on the same port and directories.

use locate64_core::{
    ChunkStore, Conditions, Direction, Entry, EntryKind, FetchError, HttpExport, HttpGet,
    HttpReply, IndexBuilder, MemoryChunkStore, Order, Query, SearchContext, SearchOptions, SortKey,
    SyncError, SyncOptions, SyncState, SyncedSource, collect_garbage, sync,
};
use locate64_gui::server::HttpTransport;
use locate64_gui::sync_http::TransportGet;
use locate64_server::{
    Effect, Permission, SearchSettings, Seed, SeedDatabase, SeedRoot, SeedRule, SeedUser, Server,
    ServerOptions,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn entry(path: &str, kind: EntryKind, size: u64) -> Entry {
    Entry {
        published_path: path.into(),
        kind,
        size,
        mtime: 2,
        btime: None,
        flags: Default::default(),
    }
}

/// `/r/pub` with many files, `/r/pub/private` with a few, and `/r/other`.
fn tree(extra: &[&str]) -> Vec<Entry> {
    let mut entries = vec![
        entry("/r", EntryKind::Dir, 0),
        entry("/r/pub", EntryKind::Dir, 0),
        entry("/r/pub/private", EntryKind::Dir, 0),
        entry("/r/other", EntryKind::Dir, 0),
    ];
    for i in 0..30000 {
        entries.push(entry(
            &format!("/r/pub/file-{i:05}-with-a-longer-name.dat"),
            EntryKind::File,
            i,
        ));
    }
    for i in 0..2000 {
        entries.push(entry(
            &format!("/r/pub/private/secret-{i:04}-with-a-longer-name.dat"),
            EntryKind::File,
            i,
        ));
    }
    entries.push(entry("/r/other/o.dat", EntryKind::File, 5));
    for path in extra {
        entries.push(entry(path, EntryKind::File, 1));
    }
    entries
}

fn index_bytes(entries: Vec<Entry>, version: u64) -> Vec<u8> {
    let mut builder = IndexBuilder::new().version(version);
    for e in entries {
        builder.add(e);
    }
    builder.build().unwrap()
}

struct World {
    // declared first, so dropped first (the safe order): the Server's tasks run on it,
    // and nothing here is dropped under a running runtime
    runtime: tokio::runtime::Runtime,
    server: Option<locate64_server::RunningServer>,
    addr: SocketAddr,
    state: tempfile::TempDir,
    fixtures: tempfile::TempDir,
    admin: String,
    alice: String,
}

/// A Database with `tree` as its Index, or (`scanned`) one with no Index yet
/// that an Update builds from real files under `<fixtures>/scan`.
fn seed(fixtures: &std::path::Path, scanned: bool) -> Seed {
    let index = fixtures.join("main.l64");
    let scan = fixtures.join("scan");
    if scanned {
        std::fs::create_dir_all(scan.join("pub")).unwrap();
        for i in 0..12000 {
            let name = format!("file-{i:05}-with-a-considerably-longer-name-to-fill-chunks.dat");
            std::fs::write(scan.join("pub").join(name), b"").unwrap();
        }
    } else {
        std::fs::write(&index, index_bytes(tree(&[]), 1)).unwrap();
    }
    let rule = |path: &str, effect| SeedRule {
        database: "main".into(),
        path: Some(path.into()),
        effect,
        permission: Permission::Metadata,
    };
    Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: (!scanned).then_some(index),
            roots: vec![SeedRoot {
                scan_path: scan,
                published_path: "/r".into(),
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }],
        users: vec![SeedUser {
            name: "alice".into(),
            password: Some("apw".into()),
            disabled: None,
            rules: Some(vec![rule("/r/pub", Effect::Allow)]),
        }],
        ..Seed::default()
    }
}

fn world() -> World {
    world_with(false)
}

fn world_with(scanned: bool) -> World {
    world_keeping(scanned, SearchSettings::default())
}

fn world_keeping(scanned: bool, search: SearchSettings) -> World {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = tempfile::tempdir().unwrap();
    let fixtures = tempfile::tempdir().unwrap();
    let server = runtime.block_on(async {
        let mut options =
            ServerOptions::new(state.path().to_path_buf(), seed(fixtures.path(), scanned));
        options.search = search;
        Server::start(options).await.unwrap()
    });
    let addr = server.addr();
    let base = format!("http://{addr}");
    let (admin, alice) = (
        crate::support::sign_in_token(&base, "admin", "pw"),
        crate::support::sign_in_token(&base, "alice", "apw"),
    );
    World {
        runtime,
        server: Some(server),
        addr,
        state,
        fixtures,
        admin,
        alice,
    }
}

impl World {
    fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn stop(&mut self) {
        let server = self.server.take().expect("the Server runs");
        self.runtime.block_on(server.shutdown());
    }

    /// Stops the Server and starts it again on the same port and directories,
    /// with `entries` (Index version `version`) as the Database's Index.
    fn update_to(&mut self, entries: Vec<Entry>, version: u64) {
        self.stop();
        let index = locate64_core::index_path(self.state.path(), "main");
        std::fs::write(index, index_bytes(entries, version)).unwrap();
        let mut options = ServerOptions::new(
            self.state.path().to_path_buf(),
            seed(self.fixtures.path(), false),
        );
        options.bind = self.addr;
        self.server = Some(
            self.runtime
                .block_on(Server::start(options))
                .expect("the Server restarts"),
        );
    }

    /// An Access rule for alice, added as the Admin.
    fn rule(&self, path: &str, effect: &str) {
        let r = reqwest::blocking::Client::new()
            .post(format!("{}/api/v1/users/alice/rules", self.base()))
            .bearer_auth(&self.admin)
            .json(&json!({"database": "main", "path": path, "effect": effect}))
            .send()
            .unwrap();
        assert_eq!(r.status(), 201);
    }

    /// The paths of the Hits the Server finds for alice.
    fn server_hits(&self, query: &str, order: Order) -> Vec<String> {
        let (sort, direction) = match order {
            Order::Ranked => ("ranked", "asc"),
            Order::By(SortKey::Size, d) => ("size", d.wire_name()),
            Order::By(SortKey::Name, d) => ("name", d.wire_name()),
            Order::By(..) => unimplemented!("a column the tests do not sort by"),
        };
        let r = reqwest::blocking::Client::new()
            .post(format!("{}/api/v1/search", self.base()))
            .bearer_auth(&self.alice)
            .json(&json!({"query": query, "sort": sort, "direction": direction, "stream": false}))
            .send()
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json::<Value>().unwrap()["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["path"].as_str().unwrap().to_string())
            .collect()
    }

    fn export(&self) -> HttpExport<Counting> {
        HttpExport::new(
            Counting {
                inner: TransportGet::new(Arc::new(HttpTransport::new()), &self.base(), &self.alice),
                log: Mutex::default(),
            },
            "main",
        )
    }
}

/// Records every request and its status.
struct Counting {
    inner: TransportGet,
    log: Mutex<Vec<(String, u16)>>,
}

impl Counting {
    fn requests(&self, prefix: &str) -> Vec<u16> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(_, status)| *status)
            .collect()
    }

    fn clear(&self) {
        self.log.lock().unwrap().clear();
    }
}

impl HttpGet for Counting {
    fn get(&self, path: &str, conditions: Conditions<'_>) -> Result<HttpReply, String> {
        let reply = self.inner.get(path, conditions);
        if let Ok(r) = &reply {
            self.log.lock().unwrap().push((path.to_string(), r.status));
        }
        reply
    }
}

fn run(
    state: &SyncState,
    export: &HttpExport<Counting>,
    store: &mut MemoryChunkStore,
    now: u64,
) -> Result<locate64_core::SyncReport, SyncError> {
    sync(
        state,
        export,
        export,
        store,
        SyncOptions::new().max_in_flight(4),
        now,
        &mut |_| {},
    )
}

fn local_hits(state: &SyncState, query: &str, order: Order) -> Vec<String> {
    state
        .current()
        .expect("a Synced index")
        .index()
        .search_with_options(
            &Query::parse(query).unwrap(),
            &SearchContext::system_clock(),
            &SearchOptions::new().order(order),
        )
        .iter()
        .map(|h| h.published_path().to_string())
        .collect()
}

fn state() -> SyncState {
    SyncState::new(SyncedSource::new("http://srv.test", "main"))
}

#[test]
fn synced_index_hits_equal_the_servers_for_the_same_user_query_and_version() {
    let w = world();
    let (export, state, mut store) = (w.export(), state(), MemoryChunkStore::new());
    let report = run(&state, &export, &mut store, 10).unwrap();
    assert_eq!(report.index_version, 1);
    for query in ["file-00042", "secret-0042", "o.dat", "file-0004", "private"] {
        for order in [
            Order::Ranked,
            Order::By(SortKey::Size, Direction::Descending),
        ] {
            let server = w.server_hits(query, order);
            assert_eq!(
                local_hits(&state, query, order),
                server,
                "{query} {order:?}"
            );
        }
    }
    // enough Hits for the order to matter
    assert!(w.server_hits("file-0004", Order::Ranked).len() >= 10);
    // the denied-by-omission subtree is not in either
    assert!(local_hits(&state, "o.dat", Order::Ranked).is_empty());
    assert!(!local_hits(&state, "secret-0042", Order::Ranked).is_empty());
}

#[test]
fn a_resync_gets_a_304_and_after_an_update_fetches_only_the_changed_chunks() {
    let mut w = world();
    let (export, state, mut store) = (w.export(), state(), MemoryChunkStore::new());
    let first = run(&state, &export, &mut store, 10).unwrap();
    assert!(first.fetched_chunks > 4, "{first:?}");
    let log = export.transport();
    assert_eq!(log.requests("/api/v1/databases/"), [200]);
    assert_eq!(log.requests("/api/v1/chunks/").len(), first.fetched_chunks);

    log.clear();
    let again = run(&state, &export, &mut store, 20).unwrap();
    assert_eq!(again.fetched_chunks, 0);
    assert_eq!(log.requests("/api/v1/databases/"), [304]);
    assert!(log.requests("/api/v1/chunks/").is_empty());
    assert_eq!(state.last_synced(), Some(20));

    w.update_to(tree(&["/r/pub/file-new.dat"]), 2);
    log.clear();
    let after = run(&state, &export, &mut store, 30).unwrap();
    assert_eq!(after.index_version, 2);
    assert_eq!(log.requests("/api/v1/databases/"), [200]);
    let chunk_requests = log.requests("/api/v1/chunks/");
    assert_eq!(chunk_requests.len(), after.fetched_chunks);
    assert!(!chunk_requests.is_empty());
    assert!(after.fetched_chunks <= 3, "{after:?}");
    assert!(after.reused_chunks > after.fetched_chunks, "{after:?}");
    assert!(!w.server_hits("file-new", Order::Ranked).is_empty());
    assert_eq!(
        local_hits(&state, "file-new", Order::Ranked),
        w.server_hits("file-new", Order::Ranked)
    );
}

#[test]
fn narrowing_the_rules_replaces_the_synced_index_and_drops_the_hidden_chunks() {
    let w = world();
    let (export, state, mut store) = (w.export(), state(), MemoryChunkStore::new());
    run(&state, &export, &mut store, 10).unwrap();
    assert!(!local_hits(&state, "secret-0042", Order::Ranked).is_empty());

    w.rule("/r/pub/private", "deny");
    run(&state, &export, &mut store, 20).unwrap();
    assert!(local_hits(&state, "secret-0042", Order::Ranked).is_empty());
    assert_eq!(
        local_hits(&state, "secret-0042", Order::Ranked),
        w.server_hits("secret-0042", Order::Ranked)
    );
    assert!(!local_hits(&state, "file-00042", Order::Ranked).is_empty());
    let removed = collect_garbage(&mut store, state.live_hashes(), Duration::ZERO);
    assert!(removed > 0);
    // what is left is exactly what the new Synced index needs
    let have: BTreeSet<_> = store.list().unwrap().into_iter().collect();
    assert_eq!(have, state.live_hashes());
}

#[test]
fn withdrawing_access_deletes_the_synced_index_on_the_next_sync() {
    let w = world();
    let (export, state, mut store) = (w.export(), state(), MemoryChunkStore::new());
    run(&state, &export, &mut store, 10).unwrap();
    assert!(state.current().is_some());

    w.rule("/r", "deny");
    let result = run(&state, &export, &mut store, 20);
    assert!(matches!(
        result,
        Err(SyncError::Source(FetchError::AccessWithdrawn))
    ));
    assert!(state.current().is_none());
    assert_eq!(state.last_synced(), None);
}

#[test]
fn a_stopped_server_leaves_the_synced_index_searchable_with_its_last_synced() {
    let mut w = world();
    let (export, state, mut store) = (w.export(), state(), MemoryChunkStore::new());
    run(&state, &export, &mut store, 10).unwrap();
    let expected = local_hits(&state, "file-00042", Order::Ranked);
    assert!(!expected.is_empty());

    w.stop();
    let result = run(&state, &export, &mut store, 20);
    assert!(matches!(
        result,
        Err(SyncError::Source(FetchError::Network(_)))
    ));
    assert_eq!(state.last_synced(), Some(10));
    assert_eq!(local_hits(&state, "file-00042", Order::Ranked), expected);
}

impl World {
    /// Asks the Admin's Update of `main` to run and waits until the history
    /// has `finished` entries.
    fn update(&self, finished: usize) {
        let http = reqwest::blocking::Client::new();
        let r = http
            .post(format!(
                "{}/api/v1/admin/databases/main/update",
                self.base()
            ))
            .bearer_auth(&self.admin)
            .send()
            .unwrap();
        assert_eq!(r.status(), 202);
        crate::support::until("the Update is in the history", || {
            let history: Value = http
                .get(format!(
                    "{}/api/v1/admin/databases/main/updates",
                    self.base()
                ))
                .bearer_auth(&self.admin)
                .send()
                .unwrap()
                .json()
                .unwrap();
            let done = history.as_array().unwrap();
            assert!(done.iter().all(|u| u["state"] == "succeeded"), "{done:?}");
            done.len() == finished
        });
    }
}

#[test]
fn after_a_real_update_the_list_is_new_and_a_resync_fetches_only_a_few_chunks() {
    let w = world_with(true);
    w.update(1);
    let (export, state, mut store) = (w.export(), state(), MemoryChunkStore::new());
    let first = run(&state, &export, &mut store, 10).unwrap();
    assert!(first.fetched_chunks > 4, "{first:?}");
    let log = export.transport();
    log.clear();
    assert_eq!(
        run(&state, &export, &mut store, 11).unwrap().fetched_chunks,
        0
    );
    assert_eq!(log.requests("/api/v1/databases/"), [304]);

    std::fs::write(
        w.fixtures
            .path()
            .join("scan/pub/file-new-with-a-considerably-longer-name.dat"),
        b"",
    )
    .unwrap();
    w.update(2);
    log.clear();
    let after = run(&state, &export, &mut store, 20).unwrap();
    assert_ne!(after.index_version, first.index_version);
    // a new ETag: no 304
    assert_eq!(log.requests("/api/v1/databases/"), [200]);
    assert_eq!(log.requests("/api/v1/chunks/").len(), after.fetched_chunks);
    assert!(after.fetched_chunks <= 3, "{after:?}");
    assert!(after.reused_chunks > after.fetched_chunks, "{after:?}");
    let hits = w.server_hits("file-new", Order::Ranked);
    assert_eq!(hits.len(), 1);
    assert_eq!(local_hits(&state, "file-new", Order::Ranked), hits);
    assert_eq!(
        local_hits(&state, "file-0004", Order::Ranked),
        w.server_hits("file-0004", Order::Ranked)
    );
}

/// A client that took its Chunk list before some Updates: the first list
/// request answers with that stale list, the later ones ask the Server.
struct Pinned<'a> {
    stale: Mutex<Option<locate64_core::ChunkList>>,
    live: &'a HttpExport<Counting>,
}

impl locate64_core::ChunkListSource for Pinned<'_> {
    fn chunk_list(&self) -> Result<locate64_core::ChunkList, FetchError> {
        match self.stale.lock().unwrap().take() {
            Some(list) => Ok(list),
            None => self.live.chunk_list(),
        }
    }
}

impl locate64_core::ChunkFetcher for Pinned<'_> {
    fn fetch(&self, hash: &locate64_core::ChunkHash) -> Result<Vec<u8>, FetchError> {
        self.live.fetch(hash)
    }
}

#[test]
fn a_client_pinned_to_a_removed_version_recovers_in_one_sync() {
    use locate64_core::ChunkListSource;
    let w = world_keeping(
        true,
        SearchSettings {
            export_retained_versions: 2,
            export_gc_grace: Duration::ZERO,
            ..SearchSettings::default()
        },
    );
    w.update(1);
    let export = w.export();
    let pinned = Pinned {
        stale: Mutex::new(Some(export.chunk_list().unwrap())),
        live: &export,
    };
    for (i, name) in ["file-new-a.dat", "file-new-b.dat"].into_iter().enumerate() {
        std::fs::write(w.fixtures.path().join("scan/pub").join(name), b"").unwrap();
        w.update(i + 2);
    }
    export.transport().clear();
    let (state, mut store) = (state(), MemoryChunkStore::new());
    let report = sync(
        &state,
        &pinned,
        &pinned,
        &mut store,
        SyncOptions::new().max_in_flight(4),
        10,
        &mut |_| {},
    )
    .unwrap();
    // the stale list's Chunks are gone: a Chunk was refused, and then the
    // current list was asked for and fetched
    let log = export.transport();
    // a client that names its stale list is told so distinctly
    assert!(log.requests("/api/v1/chunks/").contains(&410));
    assert_eq!(log.requests("/api/v1/databases/"), [200]);
    assert_ne!(report.index_version, 0);
    let hits = w.server_hits("file-new-b", Order::Ranked);
    assert_eq!(hits.len(), 1);
    assert_eq!(local_hits(&state, "file-new-b", Order::Ranked), hits);
}

// ---------------------------------------------------------------- the GUI host's
// sync coordinator (.scratch/export-sync/issues/09)

mod coordinator {
    use super::*;
    use locate64_core::search_window::SearchWindowEvent as Ev;
    use locate64_core::{SyncedDatabaseDef, SyncedStorage, server_source_id};
    use locate64_gui::server::{BytesResponse, Request, Transport};
    use locate64_gui::sync_host::SyncService;
    use locate64_gui::update_host::ServerLink;
    use std::sync::Condvar;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Records the paths asked for, and holds Chunk requests while the gate
    /// is closed.
    #[derive(Default)]
    struct Spy {
        inner: HttpTransport,
        paths: Mutex<Vec<String>>,
        closed: Mutex<bool>,
        opened: Condvar,
        held: AtomicUsize,
    }

    impl Spy {
        fn close_gate(&self) {
            *self.closed.lock().unwrap() = true;
        }

        fn open_gate(&self) {
            *self.closed.lock().unwrap() = false;
            self.opened.notify_all();
        }

        /// Requests to the paths that start with `prefix` (after the host).
        fn count(&self, prefix: &str) -> usize {
            self.paths
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.starts_with(prefix))
                .count()
        }
    }

    impl Transport for Spy {
        fn send(&self, request: &Request) -> Result<locate64_gui::server::Response, String> {
            self.inner.send(request)
        }

        fn send_bytes(&self, request: &Request) -> Result<BytesResponse, String> {
            let path = request.url.split_once("/api/").map_or("", |(_, p)| p);
            self.paths.lock().unwrap().push(format!("/api/{path}"));
            if path.starts_with("v1/chunks/") {
                self.held.fetch_add(1, Ordering::SeqCst);
                let mut closed = self.closed.lock().unwrap();
                while *closed {
                    let (guard, timeout) = self
                        .opened
                        .wait_timeout(closed, Duration::from_secs(10))
                        .unwrap();
                    closed = guard;
                    assert!(!timeout.timed_out(), "the gate was never opened");
                }
            }
            self.inner.send_bytes(request)
        }
    }

    struct Fixture {
        w: World,
        spy: Arc<Spy>,
        storage: locate64_core::ServerStorage,
        events: Arc<Mutex<Vec<Ev>>>,
        searcher: Arc<locate64_gui::LocalSearcher>,
        _cache: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Fixture {
            let w = world();
            let cache = tempfile::tempdir().unwrap();
            let storage = SyncedStorage::new(cache.path()).server(&w.base(), None);
            Fixture {
                w,
                spy: Arc::new(Spy::default()),
                storage,
                events: Arc::default(),
                searcher: Arc::new(locate64_gui::LocalSearcher::open(
                    std::path::Path::new("/nonexistent"),
                    &locate64_core::Config::parse("").unwrap(),
                )),
                _cache: cache,
            }
        }

        fn service(&self, automatic: bool, run_inline: bool) -> Arc<SyncService> {
            let events = self.events.clone();
            let service = SyncService::new(
                ServerLink {
                    url: self.w.base(),
                    token: self.w.alice.clone(),
                },
                "alice",
                self.storage.clone(),
                vec![SyncedDatabaseDef {
                    database: "main".into(),
                    folded_names: true,
                    automatic,
                }],
                self.spy.clone(),
                Box::new(move |event| events.lock().unwrap().push(event)),
            )
            .with_clock(Arc::new(|| 1_000))
            .with_searcher(self.searcher.clone());
            if run_inline {
                service.with_runner(Arc::new(|job| job()))
            } else {
                service
            }
        }

        /// The paths the Source's fallback search finds for `query`.
        fn fallback_hits(&self, query: &str) -> Vec<String> {
            let events =
                self.searcher
                    .run(1, &id(self), &Query::parse(query).unwrap(), Order::Ranked);
            events
                .into_iter()
                .find_map(|e| match e {
                    Ev::LocalHitsReceived { hits, .. } => Some(
                        hits.iter()
                            .map(|h| h.published_path().to_string())
                            .collect(),
                    ),
                    _ => None,
                })
                .unwrap_or_default()
        }

        fn events(&self) -> Vec<Ev> {
            self.events.lock().unwrap().clone()
        }

        fn finished(&self) -> usize {
            self.events()
                .iter()
                .filter(|e| matches!(e, Ev::SyncFinished { .. } | Ev::SyncFailed { .. }))
                .count()
        }

        /// The Index version of the stored Synced index a reader opens now.
        fn stored_version(&self) -> Option<u64> {
            let file = self.storage.state("alice", "main");
            let state = file.load().unwrap()?;
            let opened = file
                .open_index(
                    &self.storage,
                    &state,
                    SyncedSource::new(&self.w.base(), "main"),
                )
                .unwrap();
            Some(opened.index.header().index_version)
        }
    }

    fn id(f: &Fixture) -> locate64_core::search_window::SourceId {
        server_source_id(&f.w.base(), "main")
    }

    #[test]
    fn start_up_syncs_an_automatic_database_with_progress_then_last_synced() {
        let f = Fixture::new();
        f.service(true, true).start_up();
        let source = id(&f);
        let events = f.events();
        assert_eq!(
            events.first(),
            Some(&Ev::SyncProgressChanged {
                source: source.clone(),
                percent: Some(0)
            }),
            "the row shows a sync at once"
        );
        let percents: Vec<u8> = events
            .iter()
            .filter_map(|e| match e {
                Ev::SyncProgressChanged {
                    percent: Some(p), ..
                } => Some(*p),
                _ => None,
            })
            .collect();
        assert!(percents.windows(2).all(|w| w[0] < w[1]), "{percents:?}");
        assert_eq!(percents.last(), Some(&100));
        // the swap is reported, then the end
        assert_eq!(
            &events[events.len() - 2..],
            [
                Ev::LastSyncedChanged {
                    source: source.clone(),
                    age_secs: Some(0)
                },
                Ev::SyncFinished { source }
            ]
        );
        assert_eq!(f.stored_version(), Some(1));
        assert_eq!(
            f.storage
                .state("alice", "main")
                .load()
                .unwrap()
                .unwrap()
                .last_synced,
            1_000
        );
    }

    #[test]
    fn index_updated_starts_a_sync_only_for_a_database_marked_automatic() {
        let f = Fixture::new();
        let service = f.service(false, true);
        service.index_updated("main");
        service.index_updated("elsewhere");
        service.start_up();
        assert!(f.events().is_empty());
        assert_eq!(f.spy.count("/api/"), 0, "the Server was not asked");

        let service = f.service(true, true);
        service.index_updated("elsewhere");
        assert_eq!(f.spy.count("/api/"), 0);
        service.index_updated("main");
        assert_eq!(f.finished(), 1);
        assert_eq!(f.spy.count("/api/v1/databases/main/export"), 1);
    }

    #[test]
    fn on_demand_syncs_a_database_that_is_not_automatic() {
        let f = Fixture::new();
        f.service(false, true).request("main");
        assert_eq!(f.stored_version(), Some(1));
        assert_eq!(f.finished(), 1);
    }

    #[test]
    fn overlapping_triggers_make_one_running_sync_and_one_follow_up() {
        let f = Fixture::new();
        let service = f.service(true, false);
        f.spy.close_gate();
        service.index_updated("main");
        crate::support::until("the first sync holds a Chunk request", || {
            f.spy.held.load(Ordering::SeqCst) > 0
        });
        // while it runs, a burst of triggers
        service.index_updated("main");
        service.index_updated("main");
        service.request("main");
        f.spy.open_gate();
        crate::support::until("two syncs ended", || f.finished() >= 2);
        // and no third: a later trigger is the third and the last
        service.request("main");
        crate::support::until("the third sync ended", || f.finished() >= 3);
        assert_eq!(f.spy.count("/api/v1/databases/main/export"), 3);
    }

    #[test]
    fn searches_use_the_previous_synced_index_until_the_swap() {
        let mut f = Fixture::new();
        f.service(true, true).start_up();
        assert_eq!(f.stored_version(), Some(1));
        f.w.update_to(tree(&["/r/pub/file-new.dat"]), 2);
        let before = f.finished();

        let service = f.service(true, false);
        f.spy.close_gate();
        let held = f.spy.held.load(Ordering::SeqCst);
        service.index_updated("main");
        crate::support::until("the sync holds a Chunk request", || {
            f.spy.held.load(Ordering::SeqCst) > held
        });
        assert_eq!(
            f.stored_version(),
            Some(1),
            "mid-sync, searches see version 1"
        );
        assert_eq!(f.finished(), before);
        f.spy.open_gate();
        crate::support::until("the sync ended", || f.finished() > before);
        assert_eq!(f.stored_version(), Some(2));
    }

    #[test]
    fn a_failing_server_reports_failure_and_keeps_the_previous_synced_index() {
        let mut f = Fixture::new();
        f.service(true, true).start_up();
        f.w.stop();
        f.events.lock().unwrap().clear();
        f.service(true, true).index_updated("main");
        let source = id(&f);
        let events = f.events();
        assert_eq!(events.last(), Some(&Ev::SyncFailed { source }));
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Ev::LastSyncedChanged { .. })),
            "last synced is what it was: {events:?}"
        );
        assert_eq!(f.stored_version(), Some(1));
        // the next trigger tries again
        f.service(true, true).request("main");
        assert_eq!(f.finished(), 2);
    }

    #[test]
    fn withdrawn_access_deletes_the_synced_index_and_clears_last_synced() {
        let f = Fixture::new();
        f.service(true, true).start_up();
        f.w.rule("/r", "deny");
        f.events.lock().unwrap().clear();
        f.service(true, true).request("main");
        let source = id(&f);
        let events = f.events();
        assert!(events.contains(&Ev::LastSyncedChanged {
            source: source.clone(),
            age_secs: None
        }));
        assert_eq!(events.last(), Some(&Ev::SyncFailed { source }));
        assert_eq!(f.stored_version(), None);
    }

    #[test]
    fn stored_synced_indexes_report_their_age_at_start_up() {
        let f = Fixture::new();
        f.service(true, true).start_up();
        let later = f.service(true, true).with_clock(Arc::new(|| 1_090));
        assert_eq!(
            later.restored_events(),
            [Ev::LastSyncedChanged {
                source: id(&f),
                age_secs: Some(90)
            }]
        );
        let empty = tempfile::tempdir().unwrap();
        let none = SyncService::new(
            ServerLink {
                url: f.w.base(),
                token: String::new(),
            },
            "alice",
            SyncedStorage::new(empty.path()).server(&f.w.base(), None),
            vec![],
            f.spy.clone(),
            Box::new(|_| {}),
        );
        assert!(none.restored_events().is_empty());
    }

    #[test]
    fn a_failing_server_search_falls_back_to_the_synced_index_hits() {
        let mut f = Fixture::new();
        assert!(
            f.fallback_hits("file-00042").is_empty(),
            "nothing synced yet"
        );
        f.service(true, true).start_up();
        let expected = f.w.server_hits("file-00042", Order::Ranked);
        assert!(!expected.is_empty());
        f.w.stop();
        f.service(true, true).request("main");
        assert_eq!(f.fallback_hits("file-00042"), expected);
        // a restart finds the stored index again
        let again = Fixture {
            searcher: Arc::new(locate64_gui::LocalSearcher::open(
                std::path::Path::new("/nonexistent"),
                &locate64_core::Config::parse("").unwrap(),
            )),
            ..f
        };
        assert!(again.fallback_hits("file-00042").is_empty());
        again.service(true, true).load_stored_indexes();
        assert_eq!(again.fallback_hits("file-00042"), expected);
    }

    #[test]
    fn the_fallback_search_uses_the_previous_index_until_the_swap() {
        let mut f = Fixture::new();
        f.service(true, true).start_up();
        f.w.update_to(tree(&["/r/pub/file-new.dat"]), 2);
        let before = f.finished();
        let service = f.service(true, false);
        f.spy.close_gate();
        let held = f.spy.held.load(Ordering::SeqCst);
        service.index_updated("main");
        crate::support::until("the sync holds a Chunk request", || {
            f.spy.held.load(Ordering::SeqCst) > held
        });
        assert!(f.fallback_hits("file-new").is_empty());
        assert!(!f.fallback_hits("file-00042").is_empty());
        f.spy.open_gate();
        crate::support::until("the sync ended", || f.finished() > before);
        assert_eq!(f.fallback_hits("file-new").len(), 1);
    }

    #[test]
    fn withdrawn_access_also_removes_the_fallback_index() {
        let f = Fixture::new();
        f.service(true, true).start_up();
        assert!(!f.fallback_hits("file-00042").is_empty());
        f.w.rule("/r", "deny");
        f.service(true, true).request("main");
        assert!(f.fallback_hits("file-00042").is_empty());
    }

    #[test]
    fn a_panic_in_a_sync_is_a_failure_and_the_next_trigger_syncs_again() {
        let f = Fixture::new();
        let events = f.events.clone();
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let trap = armed.clone();
        let service = SyncService::new(
            ServerLink {
                url: f.w.base(),
                token: f.w.alice.clone(),
            },
            "alice",
            f.storage.clone(),
            vec![SyncedDatabaseDef {
                database: "main".into(),
                folded_names: true,
                automatic: true,
            }],
            f.spy.clone(),
            Box::new(move |event| {
                assert!(!trap.swap(false, Ordering::SeqCst), "the host panics once");
                events.lock().unwrap().push(event);
            }),
        )
        .with_runner(Arc::new(|job| job()));
        service.start_up();
        assert_eq!(f.events(), [Ev::SyncFailed { source: id(&f) }]);
        assert!(!service.is_running("main"));
        service.request("main");
        assert_eq!(f.stored_version(), Some(1));
    }
}
