//! Web links (ADR-0016) through `/api/v1`: the Admin's list, validation, seeding,
//! and the `web_link` of each Hit in paged search and Streaming mode.
use crate::common;

use crate::support;

use locate64_server::{
    AuditRecord, Effect, Permission, SearchSettings, Seed, SeedDatabase, SeedRule, SeedUser,
    SeedWebLink, Server, ServerOptions,
};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Harness {
    server: locate64_server::RunningServer,
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
}

fn write_index(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("main.l64");
    std::fs::write(
        &path,
        common::bytes_of(
            vec![
                common::dir("/m", 1),
                common::file("/m/my file #1.txt", 1, 2),
                common::file("/m/plain.txt", 1, 2),
                common::dir("/other", 1),
                common::file("/other/x.txt", 1, 2),
            ],
            None,
        ),
    )
    .unwrap();
    path
}

fn seed(fixtures: &Path, web_links: Option<Vec<SeedWebLink>>) -> Seed {
    let rule = |path: &str| SeedRule {
        database: "main".into(),
        path: Some(path.into()),
        effect: Effect::Allow,
        permission: Permission::Metadata,
    };
    Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(write_index(fixtures)),
            ..SeedDatabase::default()
        }],
        users: vec![SeedUser {
            name: "kid".into(),
            password: Some("kidpw".into()),
            disabled: None,
            rules: Some(vec![rule("/m")]),
        }],
        guest_access: Some(true),
        web_links,
        ..Seed::default()
    }
}

fn link(prefix: &str, url: &str) -> SeedWebLink {
    SeedWebLink {
        prefix: prefix.into(),
        url: url.into(),
    }
}

async fn start(state: &Path, seed: Seed, stream: bool) -> Harness {
    let (audit, sink) = {
        let a = Arc::new(Mutex::new(Vec::new()));
        let s = a.clone();
        let sink: Arc<dyn Fn(&AuditRecord) + Send + Sync> =
            Arc::new(move |r: &AuditRecord| s.lock().unwrap().push(r.clone()));
        (a, sink)
    };
    let mut options = ServerOptions::new(state.to_path_buf(), seed);
    options.audit = Some(sink);
    if stream {
        options.search = SearchSettings {
            stream_threshold: Duration::ZERO,
            ..SearchSettings::default()
        };
    }
    let server = Server::start(options).await.unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let kid = support::api_token_for(&http, &base, "kid", "kidpw", "t").await;
    Harness {
        server: server,
        http,
        base,
        admin,
        kid,
        audit,
    }
}

async fn harness(
    web_links: Option<Vec<SeedWebLink>>,
) -> (Harness, tempfile::TempDir, tempfile::TempDir) {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let s = seed(fixtures.path(), web_links);
    (start(state.path(), s, false).await, state, fixtures)
}

impl Harness {
    async fn put_admin(&self, token: &str, links: Value) -> (u16, Value) {
        let r = self
            .http
            .put(format!("{}/api/v1/admin/web-links", self.base))
            .bearer_auth(token)
            .json(&json!({"links": links}))
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, token: Option<&str>) -> (u16, Value) {
        let mut r = self.http.get(format!("{}/api/v1/web-links", self.base));
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    /// Lets the Guest see `path` of Database `main` with `metadata`.
    async fn allow_guest(&self, path: &str) {
        let r = self
            .http
            .post(format!("{}/api/v1/guest/rules", self.base))
            .bearer_auth(&self.admin)
            .json(&json!({"database": "main", "path": path, "effect": "allow", "permission": "metadata"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 201);
    }

    /// The Hits of a search for `query`, paged or streamed, as `(path, web_link)`.
    async fn search(&self, token: Option<&str>, query: &str, stream: bool) -> Vec<(String, Value)> {
        let mut r = self
            .http
            .post(format!("{}/api/v1/search", self.base))
            .json(&json!({"query": query, "stream": stream}));
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        let r = r.send().await.unwrap();
        assert_eq!(r.status(), 200);
        let hits: Vec<Value> = if stream {
            let text = r.text().await.unwrap();
            text.lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .filter(|v| v["type"] == "hits")
                .flat_map(|v| v["hits"].as_array().unwrap().clone())
                .collect()
        } else {
            r.json::<Value>().await.unwrap()["hits"]
                .as_array()
                .unwrap()
                .clone()
        };
        let mut out: Vec<(String, Value)> = hits
            .into_iter()
            .map(|h| {
                (
                    h["path"].as_str().unwrap().to_string(),
                    h.get("web_link").cloned().unwrap_or(Value::Null),
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

#[tokio::test]
async fn the_admin_replaces_the_list_and_everyone_reads_it() {
    let (h, _s, _f) = harness(None).await;
    assert_eq!(
        h.get(Some(&h.kid)).await,
        (200, json!({"admin": [], "own": []}))
    );
    let (status, _) = h
        .put_admin(
            &h.admin,
            json!([{"prefix": "/m/", "url": "https://files.example.net/m"}]),
        )
        .await;
    assert_eq!(status, 200);
    let (_, body) = h.get(Some(&h.kid)).await;
    assert_eq!(
        body,
        json!({"admin": [{"prefix": "/m", "url": "https://files.example.net/m"}], "own": []})
    );
    let (_, none) = h.put_admin(&h.admin, json!([])).await;
    assert_eq!(none["admin"], json!([]));
    let records = h.audit.lock().unwrap();
    let changes: Vec<_> = records
        .iter()
        .filter(|r| r.action == "web_links.change")
        .collect();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].actor, "admin");
}

#[tokio::test]
async fn a_non_admin_cannot_replace_the_list() {
    let (h, _s, _f) = harness(None).await;
    let (status, _) = h
        .put_admin(
            &h.kid,
            json!([{"prefix": "/m", "url": "https://a.example/m"}]),
        )
        .await;
    assert_eq!(status, 403);
    assert_eq!(h.get(Some(&h.kid)).await.1["admin"], json!([]));
}

#[tokio::test]
async fn field_errors_name_the_row_and_the_code() {
    let (h, _s, _f) = harness(None).await;
    let (status, body) = h
        .put_admin(
            &h.admin,
            json!([
                {"prefix": "/ok", "url": "https://a.example/ok"},
                {"prefix": "relative", "url": "https://a.example/x"},
                {"prefix": "/q", "url": "ftp://a.example/q"},
                {"prefix": "/ok/", "url": "https://a.example/again"},
                {"prefix": "/r", "url": "https://a.example/r?x=1"},
                {"prefix": "/s", "url": "https://a.example/s#y"},
            ]),
        )
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_web_links");
    let pairs: Vec<(&str, &str)> = body["args"]["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["field"].as_str().unwrap(), e["problem"].as_str().unwrap()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("links[1].prefix", "invalid_prefix"),
            ("links[2].url", "invalid_url"),
            ("links[3].prefix", "duplicate_prefix"),
            ("links[4].url", "invalid_url"),
            ("links[5].url", "invalid_url"),
        ]
    );
    // nothing was stored
    assert_eq!(h.get(Some(&h.kid)).await.1["admin"], json!([]));
}

#[tokio::test]
async fn hits_carry_the_encoded_address_in_paged_and_streaming_search() {
    let links = vec![link("/m", "https://files.example.net/media/")];
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for stream in [false, true] {
        let h = start(
            state.path(),
            seed(fixtures.path(), Some(links.clone())),
            stream,
        )
        .await;
        let hits = h.search(Some(&h.admin), "txt", stream).await;
        assert_eq!(
            hits,
            vec![
                (
                    "/m/my file #1.txt".to_string(),
                    json!("https://files.example.net/media/my%20file%20%231.txt")
                ),
                (
                    "/m/plain.txt".to_string(),
                    json!("https://files.example.net/media/plain.txt")
                ),
                ("/other/x.txt".to_string(), Value::Null),
            ],
            "stream = {stream}"
        );
        // a User with `metadata` only, and the Guest, get the link too
        let kid = h.search(Some(&h.kid), "txt", stream).await;
        assert_eq!(kid[1].1, json!("https://files.example.net/media/plain.txt"));
        if !stream {
            h.allow_guest("/m").await;
        }
        let guest = h.search(None, "plain", stream).await;
        assert_eq!(
            guest,
            vec![(
                "/m/plain.txt".to_string(),
                json!("https://files.example.net/media/plain.txt")
            )],
            "guest, stream = {stream}"
        );
        h.server.shutdown().await;
    }
}

#[tokio::test]
async fn the_guest_lists_no_links_yet_but_its_hits_carry_them() {
    let (h, _s, _f) = harness(Some(vec![link("/m", "https://files.example.net/media")])).await;
    h.allow_guest("/m").await;
    // listing for the Guest waits for a per-prefix visibility check
    assert_eq!(h.get(None).await, (200, json!({"admin": []})));
    let hits = h.search(None, "plain", false).await;
    assert_eq!(
        hits,
        vec![(
            "/m/plain.txt".to_string(),
            json!("https://files.example.net/media/plain.txt")
        )]
    );
}

#[tokio::test]
async fn hits_on_a_later_page_carry_their_link() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let entries: Vec<_> = std::iter::once(common::dir("/m", 1))
        .chain((0..1005).map(|i| common::file(&format!("/m/f{i:04}.txt"), 1, 2)))
        .collect();
    let index = fixtures.path().join("many.l64");
    std::fs::write(&index, common::bytes_of(entries, None)).unwrap();
    let mut s = seed(
        fixtures.path(),
        Some(vec![link("/m", "https://files.example.net/media")]),
    );
    s.databases[0].index_source = Some(index);
    let h = start(state.path(), s, false).await;
    let r = h
        .http
        .post(format!("{}/api/v1/search", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"query": "f*.txt", "sort": "name"}))
        .send()
        .await
        .unwrap();
    let first: Value = r.json().await.unwrap();
    let id = first["result_id"].as_str().unwrap();
    let r = h
        .http
        .get(format!("{}/api/v1/search/{id}?offset=1000", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    let page: Value = r.json().await.unwrap();
    let hits = page["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 5, "first total {} page {page}", first["total"]);
    for hit in hits {
        let name = hit["name"].as_str().unwrap();
        assert_eq!(
            hit["web_link"],
            json!(format!("https://files.example.net/media/{name}"))
        );
    }
}

#[tokio::test]
async fn seeding_twice_leaves_one_copy_and_an_admin_edit_survives_a_restart() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let links = vec![link("/m", "https://files.example.net/media")];
    for _ in 0..2 {
        let h = start(
            state.path(),
            seed(fixtures.path(), Some(links.clone())),
            false,
        )
        .await;
        let (_, body) = h.get(Some(&h.admin)).await;
        assert_eq!(body["admin"].as_array().unwrap().len(), 1);
        h.server.shutdown().await;
    }
    let h = start(
        state.path(),
        seed(fixtures.path(), Some(links.clone())),
        false,
    )
    .await;
    h.put_admin(
        &h.admin,
        json!([{"prefix": "/other", "url": "https://o.example/o"}]),
    )
    .await;
    h.server.shutdown().await;
    let h = start(state.path(), seed(fixtures.path(), Some(links)), false).await;
    let (_, body) = h.get(Some(&h.admin)).await;
    assert_eq!(
        body["admin"],
        json!([{"prefix": "/other", "url": "https://o.example/o"}])
    );
    h.server.shutdown().await;
}

#[tokio::test]
async fn a_seed_with_an_invalid_link_stops_the_start() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let s = seed(fixtures.path(), Some(vec![link("/m", "not a url")]));
    let r = Server::start(ServerOptions::new(state.path().to_path_buf(), s)).await;
    assert!(r.is_err());
}

#[test]
fn the_seed_file_states_web_links() {
    let toml = r#"
        web_links = [
            { prefix = "/media/", url = "https://files.example.net/media" },
        ]
    "#;
    let options = ServerOptions::resolve(Some(toml), &|_| None).unwrap();
    assert_eq!(
        options.seed.web_links,
        Some(vec![link("/media/", "https://files.example.net/media")])
    );
    let bad = r#"web_links = [{ prefix = "/m", url = "ftp://x" }]"#;
    assert!(ServerOptions::resolve(Some(bad), &|_| None).is_err());
}
