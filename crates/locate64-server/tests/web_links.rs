//! Web links (ADR-0016) through `/api/v1`: the Admin's list, validation, seeding,
//! and the `web_link` of each Hit in paged search and Streaming mode.
use crate::common;

use crate::support;

use locate64_server::{
    AuditRecord, Effect, Permission, SearchSettings, Seed, SeedDatabase, SeedRoot, SeedRule,
    SeedUser, SeedWebLink, Server, ServerOptions,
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
    pal: String,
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
            roots: ["/m", "/other"]
                .iter()
                .map(|p| SeedRoot {
                    scan_path: fixtures.to_path_buf(),
                    published_path: (*p).into(),
                    exclude: vec![],
                    global_exclude: true,
                })
                .collect(),
            ..SeedDatabase::default()
        }],
        users: vec![
            SeedUser {
                name: "kid".into(),
                password: Some("kidpw".into()),
                disabled: None,
                rules: Some(vec![rule("/m")]),
            },
            SeedUser {
                name: "pal".into(),
                password: Some("palpw".into()),
                disabled: None,
                rules: Some(vec![rule("/m")]),
            },
        ],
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
    let pal = support::api_token_for(&http, &base, "pal", "palpw", "t").await;
    Harness {
        server,
        http,
        base,
        admin,
        kid,
        pal,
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

    async fn put_own(&self, token: Option<&str>, links: Value) -> (u16, Value) {
        let mut r = self
            .http
            .put(format!("{}/api/v1/web-links/own", self.base))
            .json(&json!({"links": links}));
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        let r = r.send().await.unwrap();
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
        self.search_field(token, query, stream, "web_link").await
    }

    /// Like [`Self::search`], reading the Hit field `field`.
    async fn search_field(
        &self,
        token: Option<&str>,
        query: &str,
        stream: bool,
        field: &str,
    ) -> Vec<(String, Value)> {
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
                    h.get(field).cloned().unwrap_or(Value::Null),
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
async fn a_user_replaces_their_own_list_and_it_wins_for_them_only() {
    let admin_links = vec![link("/m", "https://files.example.net/media")];
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for stream in [false, true] {
        let h = start(
            state.path(),
            seed(fixtures.path(), Some(admin_links.clone())),
            stream,
        )
        .await;
        let (status, body) = h
            .put_own(
                Some(&h.kid),
                json!([{"prefix": "/m/", "url": "https://mine.example/m"}]),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(
            body["own"],
            json!([{"prefix": "/m", "url": "https://mine.example/m"}])
        );
        let (_, listed) = h.get(Some(&h.kid)).await;
        assert_eq!(
            listed,
            json!({
                "admin": [{"prefix": "/m", "url": "https://files.example.net/media"}],
                "own": [{"prefix": "/m", "url": "https://mine.example/m"}],
            })
        );
        // another User sees the Admin's links and none of kid's
        assert_eq!(h.get(Some(&h.pal)).await.1["own"], json!([]));
        let kid = h.search(Some(&h.kid), "plain", stream).await;
        assert_eq!(
            kid,
            vec![(
                "/m/plain.txt".to_string(),
                json!("https://mine.example/m/plain.txt")
            )]
        );
        let pal = h.search(Some(&h.pal), "plain", stream).await;
        assert_eq!(
            pal,
            vec![(
                "/m/plain.txt".to_string(),
                json!("https://files.example.net/media/plain.txt")
            )]
        );
        // replacing with nothing drops them
        h.put_own(Some(&h.kid), json!([])).await;
        assert_eq!(h.get(Some(&h.kid)).await.1["own"], json!([]));
        h.server.shutdown().await;
    }
}

#[tokio::test]
async fn own_links_on_a_metadata_only_hit_still_resolve() {
    let (h, _s, _f) = harness(None).await;
    h.put_own(
        Some(&h.kid),
        json!([{"prefix": "/", "url": "https://mine.example/root"}]),
    )
    .await;
    let hits = h.search(Some(&h.kid), "plain", false).await;
    assert_eq!(
        hits,
        vec![(
            "/m/plain.txt".to_string(),
            json!("https://mine.example/root/m/plain.txt")
        )]
    );
}

#[tokio::test]
async fn own_list_errors_name_the_row_and_the_guest_is_refused() {
    let (h, _s, _f) = harness(None).await;
    let (status, body) = h
        .put_own(
            Some(&h.kid),
            json!([
                {"prefix": "/ok", "url": "https://a.example/ok"},
                {"prefix": "nope", "url": "https://a.example/x"},
                {"prefix": "/ok/", "url": "https://a.example/y"},
                {"prefix": "/q", "url": "ftp://a.example/y"},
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
    assert!(
        pairs.contains(&("links[1].prefix", "invalid_prefix")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("links[3].url", "invalid_url")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("links[2].prefix", "duplicate_prefix")),
        "{pairs:?}"
    );
    assert_eq!(h.get(Some(&h.kid)).await.1["own"], json!([]));
    h.allow_guest("/m").await;
    let (status, _) = h
        .put_own(
            None,
            json!([{"prefix": "/m", "url": "https://a.example/m"}]),
        )
        .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_users_links_follow_a_rename_and_go_with_a_delete() {
    let (h, _s, _f) = harness(None).await;
    let mine = json!([{"prefix": "/m", "url": "https://mine.example/m"}]);
    h.put_own(Some(&h.kid), mine.clone()).await;
    let r = h
        .http
        .patch(format!("{}/api/v1/users/kid", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"name": "kid2"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let kid2 = support::api_token_for(&h.http, &h.base, "kid2", "kidpw", "t").await;
    assert_eq!(h.get(Some(&kid2)).await.1["own"], mine);
    let r = h
        .http
        .delete(format!("{}/api/v1/users/kid2", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    // a new User of that name starts without links
    let r = h
        .http
        .post(format!("{}/api/v1/users", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"name": "kid2", "password": "again"}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let again = support::api_token_for(&h.http, &h.base, "kid2", "again", "t").await;
    assert_eq!(h.get(Some(&again)).await.1["own"], json!([]));
}

/// Three Databases, each with a Root: `a` at `/a`, `b` at `/b`, `m` at `/m`.
async fn guest_world(links: &[(&str, &str)]) -> (Harness, tempfile::TempDir, tempfile::TempDir) {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let databases = ["a", "b", "m"]
        .iter()
        .map(|name| {
            let root = format!("/{name}");
            let index = fixtures.path().join(format!("{name}.l64"));
            std::fs::write(
                &index,
                common::bytes_of(
                    vec![
                        common::dir(&root, 1),
                        common::file(&format!("{root}/f.txt"), 1, 2),
                    ],
                    None,
                ),
            )
            .unwrap();
            SeedDatabase {
                name: (*name).into(),
                index_source: Some(index),
                roots: vec![SeedRoot {
                    scan_path: fixtures.path().to_path_buf(),
                    published_path: root,
                    exclude: vec![],
                    global_exclude: true,
                }],
                ..SeedDatabase::default()
            }
        })
        .collect();
    let s = Seed {
        admin_password: Some("pw".into()),
        databases,
        users: ["kid", "pal"]
            .iter()
            .map(|n| SeedUser {
                name: (*n).into(),
                password: Some(format!("{n}pw")),
                disabled: None,
                rules: None,
            })
            .collect(),
        guest_access: Some(true),
        web_links: Some(links.iter().map(|(p, u)| link(p, u)).collect()),
        ..Seed::default()
    };
    (start(state.path(), s, false).await, state, fixtures)
}

impl Harness {
    async fn guest_rule(&self, database: &str, path: Option<&str>, effect: &str) {
        let r = self
            .http
            .post(format!("{}/api/v1/guest/rules", self.base))
            .bearer_auth(&self.admin)
            .json(&json!({"database": database, "path": path, "effect": effect, "permission": "metadata"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 201, "{database} {path:?} {effect}");
    }

    /// The prefixes `GET /web-links` shows the Guest.
    async fn guest_sees(&self) -> Vec<String> {
        let (status, body) = self.get(None).await;
        assert_eq!(status, 200);
        body["admin"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["prefix"].as_str().unwrap().to_string())
            .collect()
    }
}

const U: &str = "https://w.example/x";

#[tokio::test]
async fn a_whole_database_grant_shows_only_prefixes_under_its_own_roots() {
    let (h, _s, _f) =
        guest_world(&[("/a", U), ("/a/sub", U), ("/b", U), ("/b/x", U), ("/m", U)]).await;
    assert_eq!(h.guest_sees().await, Vec::<String>::new());
    h.guest_rule("a", None, "allow").await;
    assert_eq!(h.guest_sees().await, vec!["/a", "/a/sub"]);
}

#[tokio::test]
async fn a_deny_under_an_allow_hides_the_denied_prefixes() {
    let (h, _s, _f) = guest_world(&[
        ("/m", U),
        ("/m/secret", U),
        ("/m/secret/deep", U),
        ("/m/pub", U),
    ])
    .await;
    h.guest_rule("m", Some("/m"), "allow").await;
    h.guest_rule("m", Some("/m/secret"), "deny").await;
    assert_eq!(h.guest_sees().await, vec!["/m", "/m/pub"]);
}

#[tokio::test]
async fn restricted_allows_show_their_subtrees_and_the_ancestors_above() {
    let (h, _s, _f) = guest_world(&[
        ("/m", U),
        ("/m/pub", U),
        ("/m/pub/deep", U),
        ("/m/other", U),
        ("/a", U),
    ])
    .await;
    h.guest_rule("m", Some("/m/pub"), "allow").await;
    assert_eq!(h.guest_sees().await, vec!["/m", "/m/pub", "/m/pub/deep"]);
}

#[tokio::test]
async fn the_guest_lists_only_links_under_what_it_sees_and_its_hits_carry_them() {
    let (h, _s, _f) = harness(Some(vec![
        link("/m", "https://files.example.net/media"),
        link("/other", "https://files.example.net/other"),
    ]))
    .await;
    assert_eq!(h.get(None).await, (200, json!({"admin": []})));
    h.allow_guest("/m").await;
    assert_eq!(
        h.get(None).await,
        (
            200,
            json!({"admin": [{"prefix": "/m", "url": "https://files.example.net/media"}]})
        )
    );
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
        assert_eq!(
            hit["web_folder_link"],
            json!("https://files.example.net/media/")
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

#[tokio::test]
async fn a_whole_database_grant_with_a_deny_hides_the_denied_and_other_databases() {
    let (h, _s, _f) = guest_world(&[("/a", U), ("/a/secret", U), ("/b", U), ("/m", U)]).await;
    h.guest_rule("a", None, "allow").await;
    h.guest_rule("a", Some("/a/secret"), "deny").await;
    // `/b` and `/m` lie outside database a's only Root, `/a`
    assert_eq!(h.guest_sees().await, vec!["/a"]);
}

#[tokio::test]
async fn a_users_own_change_is_audited_apart_from_the_admins() {
    let (h, _s, _f) = harness(None).await;
    h.put_own(Some(&h.kid), json!([])).await;
    let records = h.audit.lock().unwrap();
    let own: Vec<_> = records
        .iter()
        .filter(|r| r.action == "web_links.own.change")
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].target, "kid");
    assert!(records.iter().all(|r| r.action != "web_links.change"));
}

/// The copyparty example of docs/deployment.md ("Web links"), word for word:
/// the seed line, a Root published at `/media`.
#[tokio::test]
async fn the_documented_copyparty_example_links_a_hit() {
    let documented =
        r#"web_links = [{ prefix = "/media", url = "https://files.example.net/media" }]"#;
    let docs = include_str!("../../../docs/deployment.md");
    assert!(
        docs.lines().any(|l| l == documented),
        "docs/deployment.md no longer shows the tested seed line"
    );
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let index = fixtures.path().join("media.l64");
    std::fs::write(
        &index,
        common::bytes_of(
            vec![
                common::dir("/media", 1),
                common::dir("/media/Holiday pics", 1),
                common::file("/media/Holiday pics/beach #1.jpg", 1, 2),
            ],
            None,
        ),
    )
    .unwrap();
    let mut seed = seed(fixtures.path(), None);
    seed.web_links = ServerOptions::resolve(Some(documented), &|_| None)
        .unwrap()
        .seed
        .web_links;
    // the helper's Users have rules on its own Database `main`, which is gone
    for u in &mut seed.users {
        u.rules = None;
    }
    seed.databases = vec![SeedDatabase {
        name: "media".into(),
        index_source: Some(index),
        roots: vec![SeedRoot {
            scan_path: fixtures.path().to_path_buf(),
            published_path: "/media".into(),
            exclude: vec![],
            global_exclude: true,
        }],
        ..SeedDatabase::default()
    }];
    let h = start(state.path(), seed, false).await;
    let hits = h.search(Some(&h.admin), "beach", false).await;
    assert_eq!(
        hits,
        vec![(
            "/media/Holiday pics/beach #1.jpg".to_string(),
            json!("https://files.example.net/media/Holiday%20pics/beach%20%231.jpg")
        )]
    );
    // the Web folder link the docs show for the same Hit
    let folder = "https://files.example.net/media/Holiday%20pics/";
    for url in [
        folder,
        "https://files.example.net/media/Holiday%20pics/beach%20%231.jpg",
    ] {
        assert!(
            docs.contains(&format!("`{url}`")),
            "docs/deployment.md no longer shows {url}"
        );
    }
    let folders = h
        .search_field(Some(&h.admin), "beach", false, "web_folder_link")
        .await;
    assert_eq!(
        folders,
        vec![(
            "/media/Holiday pics/beach #1.jpg".to_string(),
            json!(folder)
        )]
    );
}

#[tokio::test]
async fn hits_carry_their_web_folder_link_in_paged_and_streaming_search() {
    let links = vec![link("/m", "https://files.example.net/media")];
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for stream in [false, true] {
        let h = start(
            state.path(),
            seed(fixtures.path(), Some(links.clone())),
            stream,
        )
        .await;
        let hits = h
            .search_field(Some(&h.admin), "txt", stream, "web_folder_link")
            .await;
        assert_eq!(
            hits,
            vec![
                (
                    "/m/my file #1.txt".to_string(),
                    json!("https://files.example.net/media/")
                ),
                (
                    "/m/plain.txt".to_string(),
                    json!("https://files.example.net/media/")
                ),
                ("/other/x.txt".to_string(), Value::Null),
            ],
            "stream = {stream}"
        );
        // a directory at the prefix is its own folder
        let dirs = h
            .search_field(Some(&h.admin), "m", stream, "web_folder_link")
            .await;
        let at_prefix = dirs.iter().find(|(p, _)| p == "/m").expect("/m is a Hit");
        assert_eq!(
            at_prefix.1,
            json!("https://files.example.net/media/"),
            "stream = {stream}"
        );
        // a User with `metadata` only has it too, and an own rule wins
        let kid = h
            .search_field(Some(&h.kid), "plain", stream, "web_folder_link")
            .await;
        assert_eq!(kid[0].1, json!("https://files.example.net/media/"));
        h.put_own(
            Some(&h.kid),
            json!([{"prefix": "/m", "url": "https://mine.example/m"}]),
        )
        .await;
        let kid = h
            .search_field(Some(&h.kid), "plain", stream, "web_folder_link")
            .await;
        assert_eq!(kid[0].1, json!("https://mine.example/m/"));
        h.put_own(Some(&h.kid), json!([])).await;
        h.server.shutdown().await;
    }
}
