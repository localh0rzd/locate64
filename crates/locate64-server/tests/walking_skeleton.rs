//! The Server seen only over HTTP: fixture Databases + seed -> in-process
//! Server -> HTTP client -> responses.
#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;

mod support;

use locate64_core::{Config, update};
use locate64_server::{RunningServer, Seed, SeedDatabase, Server, ServerOptions, StartError};
use serde_json::{Value, json};
use std::path::PathBuf;

const ADMIN_PASSWORD: &str = "correct horse battery staple";

struct Harness {
    server: RunningServer,
    http: reqwest::Client,
    _dirs: Vec<tempfile::TempDir>,
}

/// Writes the sample tree as a fixture Index file and returns its path.
fn sample_index(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("sample.l64");
    std::fs::write(&path, common::bytes_of(common::sample_tree(), None)).unwrap();
    path
}

fn database(name: &str, index_source: Option<PathBuf>) -> SeedDatabase {
    SeedDatabase {
        name: name.into(),
        index_source,
        ..SeedDatabase::default()
    }
}

async fn try_start(
    databases: Vec<SeedDatabase>,
    state: &tempfile::TempDir,
) -> Result<RunningServer, StartError> {
    Server::start(ServerOptions::new(
        state.path().join("server"),
        Seed {
            admin_password: Some(ADMIN_PASSWORD.into()),
            databases,
            ..Seed::default()
        },
    ))
    .await
}

impl Harness {
    async fn start() -> Harness {
        let fixtures = tempfile::tempdir().unwrap();
        let sample = sample_index(&fixtures);
        Harness::start_with(vec![database("main", Some(sample))], vec![fixtures]).await
    }

    async fn start_with(databases: Vec<SeedDatabase>, mut dirs: Vec<tempfile::TempDir>) -> Harness {
        let state = tempfile::tempdir().unwrap();
        let server = try_start(databases, &state).await.unwrap();
        dirs.push(state);
        Harness {
            server,
            http: reqwest::Client::new(),
            _dirs: dirs,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr())
    }

    async fn sign_in(&self, password: &str) -> reqwest::Response {
        self.http
            .post(self.url("/api/v1/session"))
            .json(&json!({"username": "admin", "password": password}))
            .send()
            .await
            .unwrap()
    }

    /// Signs in with a session cookie and creates an API token with it.
    async fn token(&self) -> String {
        support::api_token_for(&self.http, &self.url(""), "admin", ADMIN_PASSWORD, "test").await
    }

    async fn search(&self, token: Option<&str>, query: &str) -> reqwest::Response {
        let mut req = self
            .http
            .post(self.url("/api/v1/search"))
            .json(&json!({"query": query}));
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        req.send().await.unwrap()
    }
}

#[tokio::test]
async fn healthz_answers_without_auth() {
    let h = Harness::start().await;
    let r = h.http.get(h.url("/healthz")).send().await.unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn version_is_public_and_reports_the_server_version() {
    let h = Harness::start().await;
    let r = h.http.get(h.url("/api/v1/version")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"version": env!("CARGO_PKG_VERSION")})
    );
}

#[tokio::test]
async fn sign_in_succeeds_with_the_right_password_and_fails_with_a_wrong_one() {
    let h = Harness::start().await;
    assert_eq!(h.sign_in(ADMIN_PASSWORD).await.status(), 200);
    let bad = h.sign_in("wrong").await;
    assert_eq!(bad.status(), 401);
    assert_eq!(
        bad.json::<Value>().await.unwrap()["code"],
        "invalid_credentials"
    );
    let unknown = h
        .http
        .post(h.url("/api/v1/session"))
        .json(&json!({"username": "nobody", "password": ADMIN_PASSWORD}))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 401);
}

#[tokio::test]
async fn sign_in_echoes_the_stored_username() {
    let h = Harness::start().await;
    let body: Value = h.sign_in(ADMIN_PASSWORD).await.json().await.unwrap();
    assert_eq!(body["username"], "admin");
}

#[tokio::test]
async fn unauthenticated_search_gets_401_in_the_shared_error_shape() {
    let h = Harness::start().await;
    let r = h.search(None, "report").await;
    assert_eq!(r.status(), 401);
    let body: Value = r.json().await.unwrap();
    assert_eq!(
        body,
        json!({"code": "unauthenticated", "message_id": "error-unauthenticated", "args": {}, "status": 401})
    );
    let r = h.search(Some("not-a-token"), "report").await;
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn search_returns_the_first_page_of_hits_in_ranked_order() {
    let h = Harness::start().await;
    let token = h.token().await;
    let r = h.search(Some(&token), "report").await;
    assert_eq!(r.status(), 200);
    let body: Value = r.json().await.unwrap();
    let hits = body["hits"].as_array().unwrap();
    let paths: Vec<&str> = hits.iter().map(|h| h["path"].as_str().unwrap()).collect();
    // all prefix matches, so ties are broken by path
    assert_eq!(
        paths,
        [
            "/data/Docs/Report-Q3.pdf",
            "/data/Media/REPORT.mkv",
            "/data/report-link"
        ]
    );
    assert_eq!(
        hits[0],
        json!({
            "database": "main",
            "path": "/data/Docs/Report-Q3.pdf",
            "name": "Report-Q3.pdf",
            "type": "file",
            "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
            "size": 2048,
            "folder_size": null,
            "entry_count": null,
            "mtime": 10,
            "btime": null,
            "name_match_ranges": [[0, 6]],
            "path_match_ranges": [[11, 17]],
            "matched_via_folded_name": false,
            "folded_name": null,
            "rank_class": "prefix",
        })
    );
}

#[tokio::test]
async fn an_exact_name_match_ranks_before_prefix_matches() {
    let h = Harness::start().await;
    let token = h.token().await;
    let body: Value = h
        .search(Some(&token), "report-link")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(body["hits"][0]["rank_class"], "exact");
}

#[tokio::test]
async fn a_directory_hit_carries_its_folder_size_and_entry_count() {
    let h = Harness::start().await;
    let token = h.token().await;
    let body: Value = h
        .search(Some(&token), "type:dir media")
        .await
        .json()
        .await
        .unwrap();
    let hit = &body["hits"][0];
    assert_eq!(hit["path"], "/data/Media");
    assert_eq!(hit["folder_size"], 5_000_007);
    assert_eq!(hit["entry_count"], 3);
}

#[tokio::test]
async fn authentication_is_checked_before_the_request_body() {
    let h = Harness::start().await;
    let expected = json!({"code": "unauthenticated", "message_id": "error-unauthenticated", "args": {}, "status": 401});
    for req in [
        h.http.post(h.url("/api/v1/search")),
        h.http.post(h.url("/api/v1/search")).body("not json"),
        h.http
            .post(h.url("/api/v1/search"))
            .bearer_auth("nope")
            .json(&json!({"wrong": 1})),
    ] {
        let r = req.send().await.unwrap();
        assert_eq!(r.status(), 401);
        assert_eq!(r.json::<Value>().await.unwrap(), expected);
    }
}

#[tokio::test]
async fn a_malformed_body_is_a_400_in_the_shared_error_shape() {
    let h = Harness::start().await;
    let token = h.token().await;
    let r = h
        .http
        .post(h.url("/api/v1/search"))
        .bearer_auth(&token)
        .body("not json")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"code": "invalid_request", "message_id": "error-invalid-request", "args": {}, "status": 400})
    );
    let r = h
        .http
        .post(h.url("/api/v1/session"))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap()["code"], "invalid_request");
}

#[tokio::test]
async fn a_malformed_query_is_a_400_with_its_position() {
    let h = Harness::start().await;
    let token = h.token().await;
    let r = h.search(Some(&token), "size:>").await;
    assert_eq!(r.status(), 400);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["code"], "invalid_query");
    assert_eq!(body["message_id"], "error-invalid-query");
    assert_eq!(body["status"], 400);
    assert!(body["position"].is_u64(), "{body}");
    assert!(body["args"]["problem"].is_string(), "{body}");
    assert!(body["args"].get("position").is_none());
}

#[tokio::test]
async fn responses_show_published_paths_never_scan_paths() {
    let fixtures = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("internal-scan-root");
    std::fs::create_dir_all(scan.join("Docs")).unwrap();
    std::fs::write(scan.join("Docs/budget.txt"), "x").unwrap();
    let index_data = fixtures.path().join("index-data");
    let config = Config::parse(&format!(
        "[databases.shares]\n[[databases.shares.roots]]\nscan_path = '{}'\npublished_path = '/srv/share'\n",
        scan.display()
    ))
    .unwrap();
    let report = update(config.database("shares").unwrap(), &index_data).unwrap();
    let source = report.index_path().to_path_buf();
    let h = Harness::start_with(vec![database("shares", Some(source))], vec![fixtures]).await;
    let token = h.token().await;
    let text = h.search(Some(&token), "budget").await.text().await.unwrap();
    assert!(text.contains("/srv/share/Docs/budget.txt"), "{text}");
    assert!(!text.contains("internal-scan-root"), "{text}");
}

#[tokio::test]
async fn a_database_without_an_index_is_reported_not_silently_empty() {
    let fixtures = tempfile::tempdir().unwrap();
    let sample = sample_index(&fixtures);
    let h = Harness::start_with(
        vec![database("main", Some(sample)), database("pending", None)],
        vec![fixtures],
    )
    .await;
    let token = h.token().await;
    let body: Value = h.search(Some(&token), "report").await.json().await.unwrap();
    assert_eq!(body["complete"], false);
    assert_eq!(
        body["warnings"],
        json!([{"kind": "never_updated", "database": "pending"}])
    );
    assert_eq!(body["hits"].as_array().unwrap().len(), 3);

    let healthy = Harness::start().await;
    let token = healthy.token().await;
    let body: Value = healthy
        .search(Some(&token), "report")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(body["complete"], true);
    assert_eq!(body["warnings"], json!([]));
}

#[tokio::test]
async fn database_names_that_could_escape_the_data_dir_are_a_startup_error() {
    for name in ["", "..", "../evil", "a/b", "a\\b", ".hidden", "C:"] {
        let state = tempfile::tempdir().unwrap();
        let r = try_start(vec![database(name, None)], &state).await;
        assert!(matches!(r, Err(StartError::Seed { .. })), "{name:?}");
    }
}

#[tokio::test]
async fn the_bearer_scheme_is_case_insensitive() {
    let h = Harness::start().await;
    let token = h.token().await;
    let r = h
        .http
        .post(h.url("/api/v1/search"))
        .header("Authorization", format!("bearer {token}"))
        .json(&json!({"query": "report"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn unknown_routes_and_wrong_methods_use_the_shared_error_shape() {
    let h = Harness::start().await;
    let r = h.http.get(h.url("/api/v1/nope")).send().await.unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"code": "not_found", "message_id": "error-not-found", "args": {}, "status": 404})
    );
    let r = h.http.get(h.url("/api/v1/search")).send().await.unwrap();
    assert_eq!(r.status(), 405);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"code": "method_not_allowed", "message_id": "error-method-not-allowed", "args": {}, "status": 405})
    );
}

#[tokio::test]
async fn a_restart_with_the_same_seed_keeps_the_installed_index() {
    let fixtures = tempfile::tempdir().unwrap();
    let first = sample_index(&fixtures);
    let other = fixtures.path().join("other.l64");
    std::fs::write(
        &other,
        common::bytes_of(
            [common::dir("/x", 1), common::file("/x/other.txt", 1, 1)],
            None,
        ),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    let search = |server: RunningServer| async move {
        let http = reqwest::Client::new();
        let url = |p: &str| format!("http://{}{p}", server.addr());
        let token = support::api_token_for(&http, &url(""), "admin", ADMIN_PASSWORD, "test").await;
        let body: Value = http
            .post(url("/api/v1/search"))
            .bearer_auth(token)
            .json(&json!({"query": "*"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        body["total"].as_u64().unwrap()
    };
    let s1 = try_start(vec![database("main", Some(first))], &state)
        .await
        .unwrap();
    let before = search(s1).await;
    let s2 = try_start(vec![database("main", Some(other))], &state)
        .await
        .unwrap();
    assert_eq!(search(s2).await, before);
}
