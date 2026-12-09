//! Chunk lists and Chunks for sync: `GET /api/v1/databases/{db}/export` and
//! `GET /api/v1/chunks/{hash}` (`.scratch/export-sync/issues/05`).
use crate::common;
use crate::support;
use locate64_core::{
    ChunkHash, ChunkList, ChunkStore, MemoryChunkStore, RuleSet, SyncedIndex, SyncedSource,
};
use locate64_server::{
    Effect, ExportHook, Permission, SearchSettings, Seed, SeedDatabase, SeedRoot, SeedRule,
    SeedUser, Server, ServerOptions,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const TRANSFORM: &str = "und-t-und-latn-d0-ascii";

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
    twin: String,
    /// Has a password, and the whole of `main`.
    whole: String,
    state_dir: std::path::PathBuf,
    fixtures_dir: std::path::PathBuf,
    /// Builds started, from the Server's hook.
    builds: Arc<AtomicUsize>,
    /// Requests that reached the Export cache.
    requests: Arc<AtomicUsize>,
    /// What the Server logged.
    log: crate::test_log::LogCapture,
}

fn tree() -> Vec<locate64_core::Entry> {
    use common::{dir, file};
    vec![
        dir("/r", 1),
        file("/r/top.bin", 1, 2),
        dir("/r/pub", 1),
        file("/r/pub/a.bin", 10, 2),
        dir("/r/pub/secret", 1),
        file("/r/pub/secret/s.bin", 1000, 2),
        dir("/r/other", 1),
        file("/r/other/o.bin", 5, 2),
    ]
}

fn rule(path: &str, effect: Effect) -> SeedRule {
    SeedRule {
        database: "main".into(),
        path: Some(path.into()),
        effect,
        permission: Permission::Metadata,
    }
}

fn user(name: &str, rules: Vec<SeedRule>) -> SeedUser {
    SeedUser {
        name: name.into(),
        password: None,
        disabled: None,
        rules: Some(rules),
    }
}

/// `main` (Index version 77, with a Transform) and `plain` (no Transform);
/// `kid` and `twin` have the same rules written in a different order,
/// `late` has none yet, and `fresh` was never updated.
fn users() -> [SeedUser; 3] {
    [
        user(
            "kid",
            vec![
                rule("/r/pub", Effect::Allow),
                rule("/r/pub/secret", Effect::Deny),
            ],
        ),
        user(
            "twin",
            vec![
                rule("/r/pub/secret", Effect::Deny),
                rule("/r/pub", Effect::Allow),
            ],
        ),
        SeedUser {
            password: Some("wholepw".into()),
            rules: Some(vec![SeedRule {
                database: "main".into(),
                path: None,
                effect: Effect::Allow,
                permission: Permission::Metadata,
            }]),
            ..user("whole", vec![])
        },
    ]
}

/// Starts (or, on the same directories, restarts) the Server.
async fn start(
    state: &std::path::Path,
    fixtures: &std::path::Path,
    search: SearchSettings,
) -> locate64_server::RunningServer {
    let write = |name: &str, transform: Option<&str>| {
        let path = fixtures.join(format!("{name}.l64"));
        let mut builder = locate64_core::IndexBuilder::new().version(77);
        if let Some(t) = transform {
            builder = builder.transform_id(t);
        }
        for e in tree() {
            builder.add(e);
        }
        std::fs::write(&path, builder.build().unwrap()).unwrap();
        path
    };
    let root = SeedRoot {
        scan_path: "/scan/main".into(),
        published_path: "/r".into(),
        exclude: vec![],
        global_exclude: true,
    };
    let seed = Seed {
        databases: vec![
            SeedDatabase {
                name: "main".into(),
                index_source: Some(write("main", Some(TRANSFORM))),
                roots: vec![root.clone()],
                transform: Some(TRANSFORM.into()),
                ..SeedDatabase::default()
            },
            SeedDatabase {
                name: "plain".into(),
                index_source: Some(write("plain", None)),
                roots: vec![root],
                ..SeedDatabase::default()
            },
            SeedDatabase {
                name: "fresh".into(),
                ..SeedDatabase::default()
            },
        ],
        users: users().to_vec(),
        ..Seed::default()
    };
    let mut options = ServerOptions::new(state.to_path_buf(), seed);
    options.search = search;
    Server::start(options).await.unwrap()
}

/// `main` (Index version 77, with a Transform) and `plain` (no Transform);
/// `kid` and `twin` have the same rules written in a different order,
/// `whole` has all of `main`, and `fresh` was never updated.
async fn harness_with(mut search: SearchSettings) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let log = crate::test_log::LogCapture::install_debug();
    let builds = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let (b, r) = (builds.clone(), requests.clone());
    let counting = |counter: Arc<AtomicUsize>, inner: Option<ExportHook>| {
        ExportHook(Arc::new(move |db: &str| {
            counter.fetch_add(1, Ordering::SeqCst);
            if let Some(inner) = &inner {
                (inner.0)(db);
            }
        }))
    };
    search.export_requested = Some(counting(r, search.export_requested.take()));
    search.before_export_build = Some(counting(b, search.before_export_build.take()));
    let server = start(state.path(), fixtures.path(), search).await;
    let support::ApiTokens {
        admin,
        users: [kid, twin, whole],
    } = support::api_tokens_without_sign_in(state.path(), &users());
    Harness {
        base: format!("http://{}", server.addr()),
        _server: server,
        state_dir: state.path().to_path_buf(),
        fixtures_dir: fixtures.path().to_path_buf(),
        _state: state,
        _fixtures: fixtures,
        http: reqwest::Client::new(),
        admin,
        kid,
        twin,
        whole,
        builds,
        requests,
        log,
    }
}

async fn harness() -> Harness {
    harness_with(SearchSettings::default()).await
}

impl Harness {
    /// Stops the Server and starts another on the same directories: the
    /// Export cache is empty, the Chunks, tokens and ETag key stay.
    async fn restart(self) -> Harness {
        let Harness {
            _server,
            _state,
            _fixtures,
            http,
            admin,
            kid,
            twin,
            whole,
            state_dir,
            fixtures_dir,
            builds,
            requests,
            log,
            ..
        } = self;
        _server.shutdown().await;
        let server = start(&state_dir, &fixtures_dir, SearchSettings::default()).await;
        Harness {
            base: format!("http://{}", server.addr()),
            _server: server,
            _state,
            _fixtures,
            http,
            admin,
            kid,
            twin,
            whole,
            state_dir,
            fixtures_dir,
            builds,
            requests,
            log,
        }
    }

    async fn get(&self, path: &str, token: &str, headers: &[(&str, &str)]) -> reqwest::Response {
        let mut r = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(token);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        r.send().await.unwrap()
    }

    async fn list(&self, db: &str, token: &str) -> ChunkList {
        let r = self
            .get(&format!("/api/v1/databases/{db}/export"), token, &[])
            .await;
        assert_eq!(r.status(), 200);
        ChunkList::from_json(&r.json::<Value>().await.unwrap()).expect("a Chunk list")
    }

    async fn chunk(&self, hash: &ChunkHash, token: &str) -> reqwest::Response {
        self.get(&format!("/api/v1/chunks/{hash}"), token, &[])
            .await
    }

    async fn databases(&self, token: &str) -> Vec<Value> {
        let r = self.get("/api/v1/databases", token, &[]).await;
        assert_eq!(r.status(), 200);
        r.json::<Value>().await.unwrap().as_array().unwrap().clone()
    }

    /// Adds an Access rule for `kid` as the Admin.
    async fn rule_for(&self, user: &str, path: &str, effect: &str) {
        let r = self
            .http
            .post(format!("{}/api/v1/users/{user}/rules", self.base))
            .bearer_auth(&self.admin)
            .json(&json!({"database": "main", "path": path, "effect": effect}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 201);
    }
}

fn hashes(list: &ChunkList) -> Vec<ChunkHash> {
    list.main()
        .iter()
        .chain(list.folded().unwrap_or_default())
        .map(|c| c.hash)
        .collect()
}

/// Downloads every Chunk of `list` into a store, as a client does.
async fn download(h: &Harness, list: &ChunkList, token: &str) -> MemoryChunkStore {
    let mut store = MemoryChunkStore::new();
    for hash in hashes(list) {
        let r = h.chunk(&hash, token).await;
        assert_eq!(r.status(), 200);
        store.put(hash, r.bytes().await.unwrap().to_vec()).unwrap();
    }
    store
}

#[tokio::test]
async fn the_chunk_list_and_chunks_of_a_restricted_user_assemble_into_exactly_their_view() {
    let h = harness().await;
    let list = h.list("main", &h.kid).await;
    assert_eq!(list.header().index_version, 77);
    assert_eq!(list.header().transform_id.as_deref(), Some(TRANSFORM));
    assert!(list.folded().is_some());
    let store = download(&h, &list, &h.kid).await;
    for c in list.main().iter().chain(list.folded().unwrap()) {
        let stored = store.get(&c.hash).unwrap().unwrap();
        assert_eq!(stored.len() as u64, c.compressed_len);
        assert!(c.open(&stored).is_some());
    }
    let synced =
        SyncedIndex::assemble(SyncedSource::new("http://s", "main"), &list, &store).unwrap();
    // /r/pub and a.bin; the denied subtree and everything else are not in it
    assert_eq!(synced.index().len(), 2);
}

#[tokio::test]
async fn export_requests_need_the_same_sign_in_as_search() {
    let h = harness().await;
    let hash = h.list("main", &h.admin).await.main()[0].hash;
    for path in [
        "/api/v1/databases/main/export".to_string(),
        format!("/api/v1/chunks/{hash}"),
    ] {
        let r = h
            .http
            .get(format!("{}{path}", h.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{path}");
        let r = h.get(&path, "not-a-token", &[]).await;
        assert_eq!(r.status(), 401, "{path}");
    }
}

#[tokio::test]
async fn a_hidden_unknown_or_never_updated_database_has_no_export() {
    let h = harness().await;
    for (db, token) in [
        ("plain", &h.kid),
        ("nope", &h.kid),
        ("fresh", &h.admin),
        ("nope", &h.admin),
    ] {
        let r = h
            .get(&format!("/api/v1/databases/{db}/export"), token, &[])
            .await;
        assert_eq!(r.status(), 404, "{db}");
    }
}

#[tokio::test]
async fn the_etag_names_index_version_and_rule_set_and_an_unchanged_list_answers_304() {
    let h = harness().await;
    let r = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    assert_eq!(r.status(), 200);
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    assert!(etag.starts_with("\"77-"), "{etag}");
    let builds = h.builds.load(Ordering::SeqCst);
    for sent in [
        etag.clone(),
        format!("W/{etag}"),
        format!("\"x\", {etag}"),
        "*".into(),
    ] {
        let r = h
            .get(
                "/api/v1/databases/main/export",
                &h.kid,
                &[("if-none-match", &sent)],
            )
            .await;
        assert_eq!(r.status(), 304, "{sent}");
        assert_eq!(r.headers()["etag"], etag.as_str());
        assert!(r.bytes().await.unwrap().is_empty());
    }
    let r = h
        .get(
            "/api/v1/databases/main/export",
            &h.kid,
            &[("if-none-match", "\"77-other\"")],
        )
        .await;
    assert_eq!(r.status(), 200);
    // the other Rule set's ETag is not this User's
    let admin = h.get("/api/v1/databases/main/export", &h.admin, &[]).await;
    assert_ne!(admin.headers()["etag"].to_str().unwrap(), etag);
    // and 304 needs no new build
    assert_eq!(h.builds.load(Ordering::SeqCst), builds + 1);
}

#[tokio::test]
async fn users_with_identical_rules_get_one_chunk_list_built_once_and_share_its_chunks() {
    let h = harness().await;
    let first = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    let second = h.get("/api/v1/databases/main/export", &h.twin, &[]).await;
    assert_eq!(first.headers()["etag"], second.headers()["etag"]);
    assert_eq!(first.text().await.unwrap(), second.text().await.unwrap());
    assert_eq!(h.builds.load(Ordering::SeqCst), 1);
    let list = h.list("main", &h.kid).await;
    // a Chunk fetched by one is served to the other, byte for byte
    let hash = list.main()[0].hash;
    let a = h.chunk(&hash, &h.kid).await.bytes().await.unwrap();
    let b = h.chunk(&hash, &h.twin).await.bytes().await.unwrap();
    assert_eq!(a, b);
}

#[tokio::test]
async fn a_chunk_of_another_rule_sets_export_is_a_404_not_a_403() {
    let h = harness().await;
    let admin = h.list("main", &h.admin).await;
    let kid = h.list("main", &h.kid).await;
    let theirs: Vec<ChunkHash> = hashes(&admin)
        .into_iter()
        .filter(|x| !hashes(&kid).contains(x))
        .collect();
    assert!(
        !theirs.is_empty(),
        "the Admin's Export has Chunks of its own"
    );
    for hash in theirs {
        assert_eq!(h.chunk(&hash, &h.admin).await.status(), 200);
        let r = h.chunk(&hash, &h.kid).await;
        assert_eq!(r.status(), 404);
        // the same answer as for a hash nobody has
        let unknown = h.chunk(&ChunkHash::of(b"nobody has this"), &h.kid).await;
        assert_eq!(
            r.headers().get("content-type"),
            unknown.headers().get("content-type")
        );
        assert_eq!(r.text().await.unwrap(), unknown.text().await.unwrap());
    }
}

#[tokio::test]
async fn a_chunk_hash_must_be_exactly_64_lowercase_hex_digits() {
    let h = harness().await;
    let good = h.list("main", &h.kid).await.main()[0].hash.to_hex();
    for bad in [
        good.to_uppercase(),
        format!("+{}", &good[1..]),
        good[..63].to_string(),
        format!("{good}0"),
        format!("{}g", &good[..63]),
        "..%2f..%2fetc%2fpasswd".to_string(),
    ] {
        let r = h.get(&format!("/api/v1/chunks/{bad}"), &h.kid, &[]).await;
        assert_eq!(r.status(), 400, "{bad}");
    }
    assert_eq!(
        h.get(&format!("/api/v1/chunks/{good}"), &h.kid, &[])
            .await
            .status(),
        200
    );
}

#[tokio::test]
async fn chunks_are_private_immutable_and_cached_by_their_hash() {
    let h = harness().await;
    let hash = h.list("main", &h.kid).await.main()[0].hash;
    let r = h.chunk(&hash, &h.kid).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "application/octet-stream");
    assert_eq!(
        r.headers()["cache-control"],
        "private, max-age=31536000, immutable"
    );
    let etag = format!("\"{hash}\"");
    assert_eq!(r.headers()["etag"], etag.as_str());
    let r = h
        .get(
            &format!("/api/v1/chunks/{hash}"),
            &h.kid,
            &[("if-none-match", &etag)],
        )
        .await;
    assert_eq!(r.status(), 304);
    // revalidating a Chunk the User may not see does not confirm it exists
    let kid_hashes = hashes(&h.list("main", &h.kid).await);
    let theirs = hashes(&h.list("main", &h.admin).await)
        .into_iter()
        .find(|x| !kid_hashes.contains(x))
        .unwrap();
    let r = h
        .get(
            &format!("/api/v1/chunks/{theirs}"),
            &h.kid,
            &[("if-none-match", &format!("\"{theirs}\""))],
        )
        .await;
    assert_eq!(r.status(), 404);
}

/// Holds export builds until opened. Opens on drop too, so a failed
/// assertion cannot leave a build thread waiting and hang the runtime's
/// shutdown.
struct Gate(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>);

impl Gate {
    fn held() -> (Gate, ExportHook) {
        let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let waiting = gate.clone();
        let hook = ExportHook(Arc::new(move |_| {
            let (open, changed) = &*waiting;
            let mut open = open.lock().unwrap();
            while !*open {
                open = changed.wait(open).unwrap();
            }
        }));
        (Gate(gate), hook)
    }

    fn open(&self) {
        let (open, changed) = &*self.0;
        *open.lock().unwrap() = true;
        changed.notify_all();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.open();
    }
}

#[tokio::test]
async fn concurrent_first_requests_for_one_pair_build_the_export_once() {
    let (release, held) = Gate::held();
    let h = harness_with(SearchSettings {
        before_export_build: Some(held),
        ..SearchSettings::default()
    })
    .await;
    let waiting = 5;
    let mut requests = tokio::task::JoinSet::new();
    for i in 0..waiting {
        // two Users with identical rules, so sharing is across Users too
        let token = if i % 2 == 0 { &h.kid } else { &h.twin };
        let (http, url, token) = (
            h.http.clone(),
            format!("{}/api/v1/databases/main/export", h.base),
            token.clone(),
        );
        requests.spawn(async move { http.get(url).bearer_auth(token).send().await.unwrap() });
    }
    // every request has reached the cache while the build is held
    support::until("all requests joined", || async {
        h.requests.load(Ordering::SeqCst) == waiting
    })
    .await;
    support::until("the build started", || async {
        h.builds.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(h.builds.load(Ordering::SeqCst), 1);
    release.open();
    let mut responses = Vec::new();
    while let Some(r) = requests.join_next().await {
        responses.push(r.unwrap());
    }
    let mut bodies = Vec::new();
    for r in responses {
        assert_eq!(r.status(), 200);
        bodies.push(r.text().await.unwrap());
    }
    assert!(bodies.windows(2).all(|w| w[0] == w[1]));
    assert_eq!(h.builds.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_access_rule_change_gives_the_next_request_a_different_chunk_list() {
    let h = harness().await;
    let before = h.list("main", &h.kid).await;
    let before_etag = h
        .get("/api/v1/databases/main/export", &h.kid, &[])
        .await
        .headers()["etag"]
        .to_str()
        .unwrap()
        .to_string();
    let dropped = hashes(&before)[0];
    assert_eq!(h.chunk(&dropped, &h.kid).await.status(), 200);
    // widen: the Chunk list changes (and a client's `If-None-Match` misses)
    h.rule_for("kid", "/r/other", "allow").await;
    let r = h
        .get(
            "/api/v1/databases/main/export",
            &h.kid,
            &[("if-none-match", &before_etag)],
        )
        .await;
    assert_eq!(r.status(), 200);
    let wider = ChunkList::from_json(&r.json::<Value>().await.unwrap()).unwrap();
    assert_ne!(wider, before);
    assert_ne!(wider.header().entry_count, before.header().entry_count);
    // the twin did not change: still the old list
    assert_eq!(h.list("main", &h.twin).await, before);
    // narrow: withdrawing everything of the User's closes the Chunks too
    h.rule_for("kid", "/r", "deny").await;
    let r = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    assert_eq!(r.status(), 404);
    assert_eq!(h.chunk(&dropped, &h.kid).await.status(), 404);
    assert_eq!(h.chunk(&dropped, &h.twin).await.status(), 200);
}

#[tokio::test]
async fn the_databases_list_never_builds_an_export_and_shows_sizes_once_a_rule_set_has_asked() {
    let h = harness().await;
    let kid = h.databases(&h.kid).await;
    assert_eq!(kid.len(), 1);
    assert_eq!(kid[0]["name"], "main");
    assert_eq!(kid[0]["export_size"], Value::Null);
    assert_eq!(kid[0]["has_folded_names"], Value::Null);
    for d in h.databases(&h.admin).await {
        assert_eq!(d["export_size"], Value::Null, "{d}");
    }
    assert_eq!(h.builds.load(Ordering::SeqCst), 0, "listing builds nothing");

    let list = h.list("main", &h.kid).await;
    let kid = h.databases(&h.kid).await;
    assert_eq!(kid[0]["export_size"], list.export_size());
    assert_eq!(kid[0]["has_folded_names"], true);
    // another Rule set has not asked: its entry stays empty
    let admin = h.databases(&h.admin).await;
    let by_name = |n: &str| admin.iter().find(|d| d["name"] == n).unwrap().clone();
    assert_eq!(by_name("main")["export_size"], Value::Null);

    let admin_list = h.list("main", &h.admin).await;
    h.list("plain", &h.admin).await;
    let admin = h.databases(&h.admin).await;
    let by_name = |n: &str| admin.iter().find(|d| d["name"] == n).unwrap().clone();
    assert_eq!(by_name("main")["export_size"], admin_list.export_size());
    assert!(admin_list.export_size() > list.export_size());
    // no Transform, no Folded-name stream; never updated, nothing to size
    assert_eq!(by_name("plain")["has_folded_names"], false);
    assert_eq!(by_name("fresh")["export_size"], Value::Null);
    assert!(h.list("plain", &h.admin).await.folded().is_none());
    assert_eq!(h.builds.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_build_finishes_and_is_kept_when_the_first_requester_goes_away() {
    let (release, held) = Gate::held();
    let h = harness_with(SearchSettings {
        before_export_build: Some(held),
        ..SearchSettings::default()
    })
    .await;
    let first = {
        let (http, url, token) = (
            h.http.clone(),
            format!("{}/api/v1/databases/main/export", h.base),
            h.kid.clone(),
        );
        tokio::spawn(async move { http.get(url).bearer_auth(token).send().await })
    };
    support::until("the build started", || async {
        h.builds.load(Ordering::SeqCst) == 1
    })
    .await;
    first.abort();
    let _ = first.await;
    release.open();
    // the build was not lost with its requester: this one is served from it
    let list = h.list("main", &h.twin).await;
    assert_eq!(list.header().index_version, 77);
    assert_eq!(h.builds.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_etag_does_not_carry_the_rule_sets_identity() {
    let h = harness().await;
    let r = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    let identity = RuleSet::new()
        .allow("/r/pub")
        .unwrap()
        .deny("/r/pub/secret")
        .unwrap()
        .identity();
    assert!(!etag.contains(&identity), "{etag}");
    assert!(!etag.contains(&identity[..16]), "{etag}");
    // stable for the same rules, and the key survives a restart
    let again = h.get("/api/v1/databases/main/export", &h.twin, &[]).await;
    assert_eq!(again.headers()["etag"].to_str().unwrap(), etag);
    let h = h.restart().await;
    let r = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    assert_eq!(r.headers()["etag"].to_str().unwrap(), etag);
}

/// The retained sets persist, so the Chunks of a list built before a restart
/// are served at once, and a resumed sync's 304 for the list changes nothing.
#[tokio::test]
async fn after_a_restart_a_304_still_lets_a_resumed_sync_fetch_its_chunks() {
    let h = harness().await;
    let r = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    let list = ChunkList::from_json(&r.json::<Value>().await.unwrap()).unwrap();
    let hash = hashes(&list)[0];
    let h = h.restart().await;
    // this process has built nothing yet; the retained set persisted
    assert_eq!(h.chunk(&hash, &h.kid).await.status(), 200);
    let r = h
        .get(
            "/api/v1/databases/main/export",
            &h.kid,
            &[("if-none-match", &etag)],
        )
        .await;
    assert_eq!(r.status(), 304);
    assert_eq!(h.chunk(&hash, &h.kid).await.status(), 200);
}

#[tokio::test]
async fn a_session_cookie_works_on_both_endpoints() {
    let h = harness().await;
    let r = h
        .http
        .post(format!("{}/api/v1/session", h.base))
        .json(&json!({"username": "whole", "password": "wholepw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let cookie = support::cookie_pair(&r);
    let r = h
        .http
        .get(format!("{}/api/v1/databases/main/export", h.base))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let list = ChunkList::from_json(&r.json::<Value>().await.unwrap()).unwrap();
    let r = h
        .http
        .get(format!("{}/api/v1/chunks/{}", h.base, hashes(&list)[0]))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn a_whole_database_user_and_the_admin_share_one_export() {
    let h = harness().await;
    let admin = h.get("/api/v1/databases/main/export", &h.admin, &[]).await;
    let whole = h.get("/api/v1/databases/main/export", &h.whole, &[]).await;
    assert_eq!(admin.headers()["etag"], whole.headers()["etag"]);
    assert_eq!(admin.text().await.unwrap(), whole.text().await.unwrap());
    assert_eq!(h.builds.load(Ordering::SeqCst), 1);
}

/// `main` and `other` are built by real Updates from files under
/// `<fixtures>/scan/pub` and `<fixtures>/scan-other/pub`. `kid` and `mid`
/// have different rules (so different Exports) over the same files; the
/// Admin has all.
fn scanned_users() -> [SeedUser; 5] {
    let [kid, twin, whole] = users();
    let on_other = SeedRule {
        database: "other".into(),
        ..rule("/r/pub", Effect::Allow)
    };
    [
        kid,
        twin,
        whole,
        user("mid", vec![rule("/r/pub", Effect::Allow)]),
        // the same Rule set on both Databases
        user("both", vec![rule("/r/pub", Effect::Allow), on_other]),
    ]
}

/// Writes an empty file unless one is there: rewriting it would change its
/// times on some platforms, and the Exports hold the files' times.
fn touch_new(path: &std::path::Path) {
    if !path.exists() {
        std::fs::write(path, b"").unwrap();
    }
}

fn scanned_seed(fixtures: &std::path::Path) -> Seed {
    let database = |name: &str, dir: &str| {
        let scan = fixtures.join(dir);
        std::fs::create_dir_all(scan.join("pub")).unwrap();
        for i in 0..300 {
            touch_new(&scan.join("pub").join(format!("file-{i:04}.dat")));
        }
        SeedDatabase {
            name: name.into(),
            roots: vec![SeedRoot {
                scan_path: scan,
                published_path: "/r".into(),
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }
    };
    Seed {
        databases: vec![database("main", "scan"), database("other", "scan-other")],
        users: scanned_users().to_vec(),
        ..Seed::default()
    }
}

/// A Server on `state` and `fixtures` (the same ones again restarts it).
async fn start_scanned(
    state: &std::path::Path,
    fixtures: &std::path::Path,
    search: SearchSettings,
    _log: crate::test_log::LogCapture,
) -> locate64_server::RunningServer {
    let mut options = ServerOptions::new(state.to_path_buf(), scanned_seed(fixtures));
    options.search = search;
    Server::start(options).await.unwrap()
}

struct Scanned {
    h: Harness,
    mid: String,
    both: String,
}

async fn scanned_harness(search: SearchSettings) -> Scanned {
    scanned_harness_in(tempfile::tempdir().unwrap(), search).await
}

/// Like [`scanned_harness`], over `fixtures` (which may already hold the
/// files of an earlier Server, see [`Scanned::into_fixtures`]).
async fn scanned_harness_in(fixtures: tempfile::TempDir, search: SearchSettings) -> Scanned {
    let state = tempfile::tempdir().unwrap();
    let log = crate::test_log::LogCapture::install_debug();
    let server = start_scanned(state.path(), fixtures.path(), search, log.clone()).await;
    let support::ApiTokens {
        admin,
        users: [kid, twin, whole, mid, both],
    } = support::api_tokens_without_sign_in(state.path(), &scanned_users());
    Scanned {
        h: Harness {
            base: format!("http://{}", server.addr()),
            _server: server,
            state_dir: state.path().to_path_buf(),
            fixtures_dir: fixtures.path().to_path_buf(),
            _state: state,
            _fixtures: fixtures,
            http: reqwest::Client::new(),
            admin,
            kid,
            twin,
            whole,
            builds: Arc::default(),
            requests: Arc::default(),
            log,
        },
        mid,
        both,
    }
}

impl std::ops::Deref for Scanned {
    type Target = Harness;
    fn deref(&self) -> &Harness {
        &self.h
    }
}

impl Scanned {
    /// Stops the Server and keeps the scanned files, with their times, for
    /// another Server: the Exports are built from the files' times too, so
    /// two Servers over fresh files do not weigh the same.
    async fn into_fixtures(self) -> tempfile::TempDir {
        let Harness {
            _server, _fixtures, ..
        } = self.h;
        _server.shutdown().await;
        _fixtures
    }

    /// Stops the Server and starts another on the same directories.
    async fn restart(self, search: SearchSettings) -> Scanned {
        let Scanned { h, mid, both } = self;
        let Harness {
            _server,
            _state,
            _fixtures,
            http,
            admin,
            kid,
            twin,
            whole,
            state_dir,
            fixtures_dir,
            builds,
            requests,
            ..
        } = h;
        _server.shutdown().await;
        let log = crate::test_log::LogCapture::install();
        let server = start_scanned(&state_dir, &fixtures_dir, search, log.clone()).await;
        Scanned {
            h: Harness {
                base: format!("http://{}", server.addr()),
                _server: server,
                _state,
                _fixtures,
                http,
                admin,
                kid,
                twin,
                whole,
                state_dir,
                fixtures_dir,
                builds,
                requests,
                log,
            },
            mid,
            both,
        }
    }
}

impl Harness {
    /// Adds a file under `database`'s scanned folder (one already there is
    /// kept, with its times), runs its Update and waits until it is in the
    /// history (`finished` entries) and the Server's Chunk collection after
    /// it is done.
    async fn update_db(&self, database: &str, file: &str, finished: usize) {
        let dir = if database == "main" {
            "scan"
        } else {
            "scan-other"
        };
        let path = self.fixtures_dir.join(dir).join("pub").join(file);
        touch_new(&path);
        let collected = format!("Export cache: Update of `{database}`");
        let lines = || {
            self.log
                .lines()
                .iter()
                .filter(|l| l.starts_with(&collected))
                .count()
        };
        let before = lines();
        let r = self
            .http
            .post(format!(
                "{}/api/v1/admin/databases/{database}/update",
                self.base
            ))
            .bearer_auth(&self.admin)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 202);
        support::until("the Update and its collection are done", || async {
            let history: Value = self
                .get(
                    &format!("/api/v1/admin/databases/{database}/updates"),
                    &self.admin,
                    &[],
                )
                .await
                .json()
                .await
                .unwrap();
            let done = history.as_array().unwrap();
            assert!(done.iter().all(|u| u["state"] == "succeeded"), "{done:?}");
            done.len() == finished && lines() == before + 1
        })
        .await;
    }

    async fn update_with_file(&self, name: &str, finished: usize) {
        self.update_db("main", name, finished).await;
    }

    async fn metrics(&self) -> Value {
        let r = self.get("/api/v1/admin/metrics", &self.admin, &[]).await;
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    fn stored(&self, hash: &ChunkHash) -> bool {
        self.state_dir.join("chunks").join(hash.to_hex()).is_file()
    }

    /// The Chunk request, naming `list_tag` as the list it works from.
    async fn chunk_from(
        &self,
        hash: &ChunkHash,
        token: &str,
        list_tag: Option<&str>,
    ) -> reqwest::Response {
        let headers: Vec<(&str, &str)> = list_tag
            .map(|tag| ("locate64-chunk-list", tag))
            .into_iter()
            .collect();
        self.get(&format!("/api/v1/chunks/{hash}"), token, &headers)
            .await
    }

    /// The `ETag` of the Chunk list of `db` for `token`'s User.
    async fn etag(&self, db: &str, token: &str) -> String {
        let r = self
            .get(&format!("/api/v1/databases/{db}/export"), token, &[])
            .await;
        r.headers()["etag"].to_str().unwrap().to_string()
    }
}

fn keeping(versions: usize) -> SearchSettings {
    SearchSettings {
        export_retained_versions: versions,
        export_gc_grace: std::time::Duration::ZERO,
        ..SearchSettings::default()
    }
}

#[tokio::test]
async fn after_n_plus_one_updates_the_chunks_used_only_by_the_oldest_version_are_gone() {
    let h = scanned_harness(keeping(2)).await;
    let mut lists = Vec::new();
    for (i, name) in ["a.dat", "b.dat", "c.dat"].into_iter().enumerate() {
        h.update_with_file(name, i + 1).await;
        // asking builds the version's Chunk list
        lists.push(h.list("main", &h.kid).await);
    }
    // the Chunk list of the newest version is built after the third
    // collection, so the second is what the collection kept
    let kept: Vec<ChunkHash> = lists[1..].iter().flat_map(hashes).collect();
    let only_oldest: Vec<ChunkHash> = hashes(&lists[0])
        .into_iter()
        .filter(|x| !kept.contains(x))
        .collect();
    assert!(
        !only_oldest.is_empty(),
        "the oldest version has Chunks of its own"
    );
    for hash in &only_oldest {
        assert!(!h.stored(hash));
        assert_eq!(h.chunk(hash, &h.kid).await.status(), 404);
    }
    // the retained versions still serve every Chunk
    for hash in &kept {
        assert!(h.stored(hash));
        assert_eq!(h.chunk(hash, &h.kid).await.status(), 200);
    }
    // the live set at the collection that mattered was exactly the second
    // list's: what the first list alone named went, nothing else
    let first: BTreeSet<ChunkHash> = hashes(&lists[0]).into_iter().collect();
    let second: BTreeSet<ChunkHash> = hashes(&lists[1]).into_iter().collect();
    let m = h.metrics().await;
    assert_eq!(
        m["chunk_store"]["chunks_collected"].as_u64().unwrap() as usize,
        first.difference(&second).count()
    );
}

#[tokio::test]
async fn a_chunk_younger_than_the_grace_period_survives_collection_and_an_older_one_goes() {
    let h = scanned_harness(SearchSettings {
        export_retained_versions: 1,
        ..SearchSettings::default()
    })
    .await;
    h.update_with_file("a.dat", 1).await;
    let first = h.list("main", &h.kid).await;
    h.update_with_file("b.dat", 2).await;
    let second = h.list("main", &h.kid).await;
    // the first version's Chunks are no longer retained but are too new to go
    let only_first: Vec<ChunkHash> = hashes(&first)
        .into_iter()
        .filter(|x| !hashes(&second).contains(x))
        .collect();
    assert!(!only_first.is_empty());
    assert!(only_first.iter().all(|x| h.stored(x)));
    // age them past the grace period: the next collection takes them, and
    // leaves the second version's, which are young
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
    for hash in &only_first {
        std::fs::File::options()
            .write(true)
            .open(h.state_dir.join("chunks").join(hash.to_hex()))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    h.update_with_file("c.dat", 3).await;
    assert!(only_first.iter().all(|x| !h.stored(x)));
    assert!(hashes(&second).iter().all(|x| h.stored(x)));
}

#[tokio::test]
async fn a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it() {
    // what the three Exports weigh, from a Server of their own
    let probe = scanned_harness(keeping(3)).await;
    probe.update_with_file("a.dat", 1).await;
    for token in [&probe.kid, &probe.mid, &probe.admin] {
        probe.list("main", token).await;
    }
    let bytes = probe.metrics().await["export_cache"]["bytes"]
        .as_u64()
        .unwrap();
    let smallest = bytes / 3;
    // room for any two of them but not three, over the very same files: the
    // Exports hold the files' times, so those of other files weigh differently
    let h = scanned_harness_in(
        probe.into_fixtures().await,
        SearchSettings {
            export_cache_bytes: bytes - smallest / 2,
            ..keeping(3)
        },
    )
    .await;
    h.update_with_file("a.dat", 1).await;
    h.list("main", &h.kid).await;
    h.list("main", &h.mid).await;
    h.list("main", &h.kid).await; // kid is the more recent of the two
    h.list("main", &h.admin).await;
    let m = h.metrics().await;
    assert_eq!(m["export_cache"]["entries"], 2, "{m}");
    assert_eq!(m["export_cache"]["evictions"], 1);
    assert_eq!(m["export_cache"]["builds"], 3);
    // kid was kept: no build; mid was the one evicted: a build
    h.list("main", &h.kid).await;
    assert_eq!(h.metrics().await["export_cache"]["builds"], 3);
    h.list("main", &h.mid).await;
    assert_eq!(h.metrics().await["export_cache"]["builds"], 4);
}

#[tokio::test]
async fn a_rule_set_used_within_the_grace_period_is_not_evicted_however_small_the_cap() {
    let h = scanned_harness(SearchSettings {
        export_cache_bytes: 1,
        ..SearchSettings::default()
    })
    .await;
    h.update_with_file("a.dat", 1).await;
    h.list("main", &h.kid).await;
    h.list("main", &h.admin).await;
    let m = h.metrics().await;
    assert_eq!(m["export_cache"]["entries"], 2);
    assert_eq!(m["export_cache"]["evictions"], 0);
}

#[tokio::test]
async fn the_chunks_of_an_evicted_rule_set_are_removed_at_once_without_an_update() {
    let h = scanned_harness(SearchSettings {
        export_cache_bytes: 1,
        ..keeping(3)
    })
    .await;
    h.update_with_file("a.dat", 1).await;
    let kid = h.list("main", &h.kid).await;
    // the Admin's Export pushes the (older) kid's out; one Export alone
    // stays even over the cap
    let admin = h.list("main", &h.admin).await;
    assert_eq!(h.metrics().await["export_cache"]["evictions"], 1);
    let only_kid: Vec<ChunkHash> = hashes(&kid)
        .into_iter()
        .filter(|x| !hashes(&admin).contains(x))
        .collect();
    assert!(!only_kid.is_empty());
    // not served any more, and off the disk with no Update in between: the
    // cap bounds the disk
    assert_eq!(h.chunk(&only_kid[0], &h.kid).await.status(), 404);
    assert!(only_kid.iter().all(|x| !h.stored(x)));
    let m = h.metrics().await;
    assert_eq!(m["chunk_store"]["chunks_collected"], only_kid.len());
    assert!(hashes(&admin).iter().all(|x| h.stored(x)));
    assert_eq!(h.chunk(&hashes(&admin)[0], &h.admin).await.status(), 200);
}

#[tokio::test]
async fn a_client_naming_a_removed_version_is_told_410_and_anyone_else_gets_the_404() {
    let h = scanned_harness(keeping(2)).await;
    h.update_with_file("a.dat", 1).await;
    let first = h.list("main", &h.kid).await;
    let old_tag = h.etag("main", &h.kid).await;
    h.update_with_file("b.dat", 2).await;
    h.update_with_file("c.dat", 3).await;
    let hash = hashes(&first)[0];
    let ask = |token: &str, tag: Option<&str>, hash: ChunkHash| {
        let mut headers = Vec::new();
        if let Some(tag) = tag {
            headers.push(("locate64-chunk-list", tag.to_string()));
        }
        let path = format!("/api/v1/chunks/{hash}");
        let token = token.to_string();
        let h = &h;
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            h.get(&path, &token, &headers).await
        }
    };
    let r = ask(&h.kid, Some(&old_tag), hash).await;
    assert_eq!(r.status(), 410);
    assert_eq!(r.json::<Value>().await.unwrap()["code"], "version_gone");
    // the same Rule set, another User
    assert_eq!(ask(&h.twin, Some(&old_tag), hash).await.status(), 410);
    // without naming a version, or naming one that is not the caller's
    // Rule set's own: the uniform 404
    assert_eq!(ask(&h.kid, None, hash).await.status(), 404);
    assert_eq!(ask(&h.mid, Some(&old_tag), hash).await.status(), 404);
    assert_eq!(ask(&h.kid, Some("\"garbage\""), hash).await.status(), 404);
    assert_eq!(ask(&h.kid, Some("\"7-00\""), hash).await.status(), 404);
    // a retained version's tag does not make an unknown Chunk a 410
    let current = h.etag("main", &h.kid).await;
    assert_ne!(current, old_tag);
    let unknown = ChunkHash::of(b"nobody has this");
    assert_eq!(ask(&h.kid, Some(&current), unknown).await.status(), 404);
}

#[tokio::test]
async fn after_a_restart_another_databases_update_keeps_the_current_chunks_served_without_a_rebuild()
 {
    let h = scanned_harness(keeping(3)).await;
    h.update_with_file("a.dat", 1).await;
    let list = h.list("main", &h.kid).await;
    let h = h.restart(keeping(3)).await;
    // an Update of another Database collects Chunks of a process that has
    // built nothing yet
    h.update_db("other", "x.dat", 1).await;
    for hash in hashes(&list) {
        assert!(h.stored(&hash));
        assert_eq!(h.chunk(&hash, &h.kid).await.status(), 200);
    }
    assert_eq!(h.metrics().await["export_cache"]["builds"], 0);
    // and the list is built again when it is asked for, the same
    assert_eq!(hashes(&h.list("main", &h.kid).await), hashes(&list));
}

#[tokio::test]
async fn deleting_a_database_forgets_its_retained_exports() {
    let h = scanned_harness(keeping(3)).await;
    h.update_with_file("a.dat", 1).await;
    let list = h.list("main", &h.kid).await;
    let sets = || {
        std::fs::read_dir(h.state_dir.join("chunk-lists"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name() != "versions.json")
            .count()
    };
    assert_eq!(sets(), 1);
    let r = h
        .http
        .delete(format!("{}/api/v1/admin/databases/main", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    assert_eq!(sets(), 0);
    assert_eq!(h.metrics().await["export_cache"]["entries"], 0);
    assert_eq!(h.chunk(&hashes(&list)[0], &h.kid).await.status(), 404);
}

#[tokio::test]
async fn metrics_count_chunks_served_and_report_the_chunk_store_size() {
    let h = scanned_harness(SearchSettings::default()).await;
    h.update_with_file("a.dat", 1).await;
    let before = h.metrics().await;
    assert_eq!(before["chunk_store"]["bytes"], 0);
    let list = h.list("main", &h.kid).await;
    download(&h, &list, &h.kid).await;
    let m = h.metrics().await;
    assert_eq!(m["chunk_store"]["chunks_served"], hashes(&list).len());
    let stored: u64 = hashes(&list)
        .iter()
        .map(|x| {
            std::fs::metadata(h.state_dir.join("chunks").join(x.to_hex()))
                .unwrap()
                .len()
        })
        .sum();
    assert_eq!(m["chunk_store"]["bytes"], stored);
    // the cap counts the stored bytes the Export references
    assert_eq!(m["export_cache"]["bytes"], stored);
    assert_eq!(m["export_cache"]["builds"], 1);
    assert_eq!(m["export_cache"]["entries"], 1);
}

#[tokio::test]
async fn a_version_retained_on_another_database_of_the_same_rule_set_is_no_410() {
    let h = scanned_harness(keeping(2)).await;
    h.update_with_file("a.dat", 1).await;
    h.update_db("other", "x.dat", 1).await;
    // one Rule set (`both`'s) on two Databases: the same tag in both ETags
    let first = h.list("main", &h.both).await;
    let old_main = h.etag("main", &h.both).await;
    h.list("other", &h.both).await;
    let on_other = h.etag("other", &h.both).await;
    h.update_with_file("b.dat", 2).await;
    h.update_with_file("c.dat", 3).await;
    // `main`'s first version is gone: 410
    let gone = h
        .chunk_from(&hashes(&first)[0], &h.both, Some(&old_main))
        .await;
    assert_eq!(gone.status(), 410);
    // `other`'s is retained (only `main` was updated since): a Chunk nobody
    // has is the plain 404, though `main` does not retain that version
    let unknown = ChunkHash::of(b"nobody has this");
    let r = h.chunk_from(&unknown, &h.both, Some(&on_other)).await;
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().await.unwrap()["code"], "not_found");
}

/// A server on `state_dir` had `main` updated and listed for `kid`; stops.
async fn restart_after_tampering(h: Scanned, tamper: impl FnOnce(&std::path::Path)) -> Scanned {
    tamper(&h.state_dir.join("chunk-lists"));
    h.restart(keeping(3)).await
}

fn set_files(h: &Harness) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(h.state_dir.join("chunk-lists"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n != "versions.json"))
        .collect()
}

#[tokio::test]
async fn without_a_versions_file_the_order_is_rebuilt_from_the_sets_and_nothing_is_deleted() {
    let h = scanned_harness(keeping(3)).await;
    h.update_with_file("a.dat", 1).await;
    let list = h.list("main", &h.kid).await;
    let sets = set_files(&h);
    assert_eq!(sets.len(), 1);
    let h = restart_after_tampering(h, |dir| {
        std::fs::remove_file(dir.join("versions.json")).unwrap();
    })
    .await;
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("rebuilt the order")),
        "{:?}",
        h.log.lines()
    );
    // an Update of another Database collects: the retained list is intact
    h.update_db("other", "x.dat", 1).await;
    assert_eq!(set_files(&h), sets);
    for hash in hashes(&list) {
        assert!(h.stored(&hash));
        assert_eq!(h.chunk(&hash, &h.kid).await.status(), 200);
    }
    assert_eq!(h.metrics().await["export_cache"]["builds"], 0);
    // a damaged one is the same
    let h = restart_after_tampering(h, |dir| {
        std::fs::write(dir.join("versions.json"), b"{ not json").unwrap();
    })
    .await;
    h.update_db("other", "y.dat", 2).await;
    assert_eq!(set_files(&h), sets);
    assert_eq!(h.chunk(&hashes(&list)[0], &h.kid).await.status(), 200);
}

#[tokio::test]
async fn at_start_only_set_files_count_and_only_a_file_that_was_read_and_is_damaged_goes() {
    let h = scanned_harness(keeping(3)).await;
    h.update_with_file("a.dat", 1).await;
    let list = h.list("main", &h.kid).await;
    let real = set_files(&h);
    assert_eq!(real.len(), 1);
    let name = |c: char| format!("{}.json", c.to_string().repeat(64));
    let dir = h.state_dir.join("chunk-lists");
    let temp = dir.join(format!(
        "{}.tmp.1.2",
        real[0].file_name().unwrap().to_str().unwrap()
    ));
    let upper = dir.join(format!("{}.json", "A".repeat(64)));
    let notes = dir.join("notes.json");
    let versions_temp = dir.join("versions.json.tmp.3.4");
    let damaged = dir.join(name('b'));
    // a name that is a set file's but cannot be read (it is a directory)
    let unreadable = dir.join(name('c'));
    let h = restart_after_tampering(h, |_| {
        for junk in [&temp, &upper, &notes, &versions_temp] {
            std::fs::write(junk, b"{}").unwrap();
        }
        std::fs::write(&damaged, b"not json").unwrap();
        std::fs::create_dir(&unreadable).unwrap();
    })
    .await;
    for gone in [&temp, &upper, &notes, &versions_temp, &damaged] {
        assert!(!gone.exists(), "{gone:?}");
    }
    assert!(unreadable.is_dir(), "a file that cannot be read stays");
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("cannot read the retained Chunk list")),
    );
    assert!(real[0].is_file());
    assert_eq!(h.chunk(&hashes(&list)[0], &h.kid).await.status(), 200);
}

#[tokio::test]
async fn an_update_still_saves_the_versions_when_the_chunk_store_cannot_be_opened() {
    let h = scanned_harness(keeping(3)).await;
    h.update_with_file("a.dat", 1).await;
    let h = restart_after_tampering(h, |_| {}).await;
    // the Chunk store's place is taken by a file
    std::fs::remove_dir_all(h.state_dir.join("chunks")).unwrap();
    std::fs::write(h.state_dir.join("chunks"), b"in the way").unwrap();
    let h = h.restart(keeping(3)).await;
    h.update_db("other", "x.dat", 1).await;
    let versions: Value = serde_json::from_slice(
        &std::fs::read(h.state_dir.join("chunk-lists").join("versions.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(versions["other"].as_array().unwrap().len(), 1, "{versions}");
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.contains("cannot open the Chunk store")),
    );
}

#[tokio::test]
async fn a_lower_cap_after_a_restart_evicts_at_start_and_frees_the_disk() {
    let h = scanned_harness(keeping(3)).await;
    h.update_with_file("a.dat", 1).await;
    let kid = h.list("main", &h.kid).await;
    let admin = h.list("main", &h.admin).await;
    assert_eq!(h.metrics().await["export_cache"]["entries"], 2);
    let h = h
        .restart(SearchSettings {
            export_cache_bytes: 1,
            ..keeping(3)
        })
        .await;
    // one Export stays (use is not remembered over a restart, so either)
    let m = h.metrics().await;
    assert_eq!(m["export_cache"]["entries"], 1, "{m}");
    assert_eq!(m["export_cache"]["evictions"], 1);
    let only = |a: &ChunkList, b: &ChunkList| -> Vec<ChunkHash> {
        hashes(a)
            .into_iter()
            .filter(|x| !hashes(b).contains(x))
            .collect()
    };
    let (only_kid, only_admin) = (only(&kid, &admin), only(&admin, &kid));
    assert!(!only_kid.is_empty() && !only_admin.is_empty());
    let kept = |hashes: &[ChunkHash]| hashes.iter().all(|x| h.stored(x));
    let gone = |hashes: &[ChunkHash]| hashes.iter().all(|x| !h.stored(x));
    assert!((kept(&only_kid) && gone(&only_admin)) || (kept(&only_admin) && gone(&only_kid)));
}

#[tokio::test]
async fn an_export_request_logs_a_build_and_then_a_cache_hit() {
    let h = harness().await;
    h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    let built = h.log.line_containing("Export cache: built").await;
    assert!(built.contains("`main`"), "{built}");
    assert!(built.contains("Index version 77"), "{built}");
    assert!(built.contains("Rule set"), "{built}");
    assert!(built.contains(" ms"), "{built}");
    assert!(
        !h.log
            .lines()
            .iter()
            .any(|l| l.contains("Export cache: hit")),
        "{:?}",
        h.log.lines()
    );

    h.get("/api/v1/databases/main/export", &h.twin, &[]).await;
    let hit = h.log.line_containing("Export cache: hit").await;
    assert!(hit.contains("`main`"), "{hit}");
    assert!(hit.contains("Index version 77"), "{hit}");
}

#[tokio::test]
async fn an_eviction_logs_which_database_and_rule_set_went() {
    let h = scanned_harness(SearchSettings {
        export_cache_bytes: 1,
        ..keeping(3)
    })
    .await;
    h.update_with_file("a.dat", 1).await;
    h.list("main", &h.kid).await;
    h.list("main", &h.mid).await;
    let line = h
        .log
        .line_containing("Export cache: evicted Export of")
        .await;
    assert!(line.contains("`main`"), "{line}");
    assert!(line.contains("Rule set"), "{line}");
}
