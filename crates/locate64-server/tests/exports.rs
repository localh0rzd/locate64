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

#[tokio::test]
async fn concurrent_first_requests_for_one_pair_build_the_export_once() {
    let release = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let gate = release.clone();
    let held = ExportHook(Arc::new(move |_| {
        let (open, changed) = &*gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = changed.wait(open).unwrap();
        }
    }));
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
    assert_eq!(h.builds.load(Ordering::SeqCst), 1);
    {
        let (open, changed) = &*release;
        *open.lock().unwrap() = true;
        changed.notify_all();
    }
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
    let release = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let gate = release.clone();
    let held = ExportHook(Arc::new(move |_| {
        let (open, changed) = &*gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = changed.wait(open).unwrap();
        }
    }));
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
    {
        let (open, changed) = &*release;
        *open.lock().unwrap() = true;
        changed.notify_all();
    }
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

#[tokio::test]
async fn after_a_restart_a_304_still_lets_a_resumed_sync_fetch_its_chunks() {
    let h = harness().await;
    let r = h.get("/api/v1/databases/main/export", &h.kid, &[]).await;
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    let list = ChunkList::from_json(&r.json::<Value>().await.unwrap()).unwrap();
    let hash = hashes(&list)[0];
    let h = h.restart().await;
    // this process has built nothing yet
    assert_eq!(h.chunk(&hash, &h.kid).await.status(), 404);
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
