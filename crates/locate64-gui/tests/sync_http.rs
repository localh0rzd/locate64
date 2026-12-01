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
