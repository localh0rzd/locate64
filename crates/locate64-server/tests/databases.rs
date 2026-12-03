//! The Databases list for Users and the Admin's Database/Root API, through
//! `/api/v1`.
use crate::common;

use crate::support;

use locate64_server::{Effect, Permission, Seed, SeedDatabase, SeedRule, SeedUser, Server};
use locate64_server::{SeedRoot, ServerOptions};
use reqwest::Method;
use serde_json::{Value, json};
use std::path::Path;

struct Harness {
    _server: locate64_server::RunningServer,
    state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
}

fn write_index(
    dir: &Path,
    name: &str,
    version: u64,
    entries: Vec<locate64_core::Entry>,
) -> std::path::PathBuf {
    let path = dir.join(format!("{name}.l64"));
    std::fs::write(&path, common::bytes_of_version(entries, version)).unwrap();
    path
}

fn main_tree() -> Vec<locate64_core::Entry> {
    use common::{dir, file};
    vec![
        dir("/r", 1),
        file("/r/top.bin", 1, 2),
        dir("/r/pub", 1),
        file("/r/pub/a.bin", 10, 2),
        dir("/r/pub/secret", 1),
        file("/r/pub/secret/s.bin", 1000, 2),
    ]
}

fn rule(database: &str, path: Option<&str>, effect: Effect) -> SeedRule {
    SeedRule {
        database: database.into(),
        path: path.map(str::to_string),
        effect,
        permission: Permission::Metadata,
    }
}

/// `main` (Index version 77, Scan path `/scan/main`) and `other` (version 5)
/// have Indexes; `fresh` was never updated. `kid` may see only `/r/pub`
/// (minus `secret`) of `main`; `other` and `fresh` are hidden from them.
async fn harness() -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let main_root = SeedRoot {
        scan_path: "/scan/main".into(),
        published_path: "/r".into(),
        exclude: vec![],
        global_exclude: true,
    };
    let seed = Seed {
        admin_password: Some("pw".into()),
        databases: vec![
            SeedDatabase {
                name: "main".into(),
                index_source: Some(write_index(fixtures.path(), "main", 77, main_tree())),
                roots: vec![main_root],
                transform: Some("und-t-und-latn-d0-ascii".into()),
                ..SeedDatabase::default()
            },
            SeedDatabase {
                name: "other".into(),
                index_source: Some(write_index(
                    fixtures.path(),
                    "other",
                    5,
                    vec![common::dir("/o", 1), common::file("/o/o.bin", 3, 2)],
                )),
                ..SeedDatabase::default()
            },
            SeedDatabase {
                name: "fresh".into(),
                ..SeedDatabase::default()
            },
        ],
        users: vec![
            SeedUser {
                name: "reader".into(),
                password: Some("readerpw".into()),
                disabled: None,
                rules: Some(vec![
                    rule("main", Some("/r/pub"), Effect::Allow),
                    SeedRule {
                        permission: Permission::Content,
                        ..rule("main", Some("/r/pub"), Effect::Allow)
                    },
                    // seen, but never with content
                    rule("other", None, Effect::Allow),
                ]),
            },
            SeedUser {
                name: "kid".into(),
                password: Some("kidpw".into()),
                disabled: None,
                rules: Some(vec![
                    rule("main", Some("/r/pub"), Effect::Allow),
                    rule("main", Some("/r/pub/secret"), Effect::Deny),
                ]),
            },
        ],
        ..Seed::default()
    };
    let server = Server::start(ServerOptions::new(state.path().to_path_buf(), seed))
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let kid = support::api_token_for(&http, &base, "kid", "kidpw", "t").await;
    Harness {
        _server: server,
        state,
        _fixtures: fixtures,
        http,
        base,
        admin,
        kid,
    }
}

impl Harness {
    /// Status and raw text of a response.
    async fn raw(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (u16, String) {
        let mut r = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let (s, t) = self.raw(method, path, token, body).await;
        (s, serde_json::from_str(&t).unwrap_or(Value::Null))
    }

    async fn admin(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        self.send(method, path, &self.admin, body).await
    }

    async fn list(&self, token: &str) -> Vec<Value> {
        let (s, v) = self
            .send(Method::GET, "/api/v1/databases", token, None)
            .await;
        assert_eq!(s, 200);
        v.as_array().unwrap().clone()
    }

    async fn search_total(&self, token: &str, query: &str) -> u64 {
        let (s, v) = self
            .send(
                Method::POST,
                "/api/v1/search",
                token,
                Some(json!({"query": query})),
            )
            .await;
        assert_eq!(s, 200);
        v["total"].as_u64().unwrap()
    }
}

fn names(list: &[Value]) -> Vec<&str> {
    list.iter().map(|d| d["name"].as_str().unwrap()).collect()
}

fn find<'a>(list: &'a [Value], name: &str) -> &'a Value {
    list.iter().find(|d| d["name"] == name).unwrap()
}

#[tokio::test]
async fn a_user_lists_only_the_databases_they_can_see_with_their_own_entry_count() {
    let h = harness().await;
    let list = h.list(&h.kid).await;
    assert_eq!(names(&list), ["main"]);
    let main = &list[0];
    assert_eq!(main["index_version"], 77);
    assert_eq!(main["transform"], "und-t-und-latn-d0-ascii");
    assert_eq!(main["update_state"], "idle");
    assert!(main["last_updated"].as_u64().unwrap() > 0);
    // the view: /r/pub and a.bin; the denied secret subtree and the rest of
    // /r are not counted (search over the same view is the oracle)
    assert_eq!(main["entries"], 2);
    assert_eq!(h.search_total(&h.kid, "*").await, 2);
}

#[tokio::test]
async fn each_listed_database_says_whether_the_caller_holds_content_on_anything_in_it() {
    let h = harness().await;
    // only metadata rules: no content anywhere, and no hint of the hidden paths
    let kid = h.list(&h.kid).await;
    assert_eq!(find(&kid, "main")["content"], false);
    // a flag only: nothing in the body names a denied or hidden path
    let (_, body) = h.raw(Method::GET, "/api/v1/databases", &h.kid, None).await;
    assert!(!body.contains("secret"), "{body}");
    assert!(!body.contains("/r/pub"), "{body}");
    // content on one Database's subtree, metadata only on the other
    let reader = support::api_token_for(&h.http, &h.base, "reader", "readerpw", "t").await;
    let list = h.list(&reader).await;
    assert_eq!(find(&list, "main")["content"], true);
    assert_eq!(find(&list, "other")["content"], false);
    // the Admin holds content everywhere
    let admin = h.list(&h.admin).await;
    assert!(admin.iter().all(|d| d["content"] == true));
}

#[tokio::test]
async fn a_hidden_databases_name_appears_in_no_response_for_that_user() {
    let h = harness().await;
    let (_, text) = h.raw(Method::GET, "/api/v1/databases", &h.kid, None).await;
    for hidden in ["other", "fresh"] {
        assert!(!text.contains(hidden), "{text}");
    }
    let (_, text) = h
        .raw(
            Method::GET,
            "/api/v1/databases/other/remap-suggestions",
            &h.kid,
            None,
        )
        .await;
    assert!(!text.contains("other\""), "{text}");
}

#[tokio::test]
async fn non_admin_responses_never_carry_scan_paths() {
    let h = harness().await;
    let (_, text) = h.raw(Method::GET, "/api/v1/databases", &h.kid, None).await;
    assert!(!text.contains("scan"), "{text}");
    let (_, text) = h
        .raw(
            Method::GET,
            "/api/v1/databases/main/remap-suggestions",
            &h.kid,
            None,
        )
        .await;
    assert!(!text.contains("scan"), "{text}");
}

#[tokio::test]
async fn the_admin_sees_every_database_and_a_never_updated_one_has_no_version() {
    let h = harness().await;
    let list = h.list(&h.admin).await;
    assert_eq!(names(&list), ["main", "other", "fresh"]);
    assert_eq!(find(&list, "main")["entries"], 6);
    let fresh = find(&list, "fresh");
    assert_eq!(fresh["update_state"], "never_updated");
    assert_eq!(fresh["index_version"], Value::Null);
    assert_eq!(fresh["last_updated"], Value::Null);
    assert_eq!(fresh["entries"], 0);
}

#[tokio::test]
async fn the_list_needs_a_signed_in_user() {
    let h = harness().await;
    let r = h
        .http
        .get(format!("{}/api/v1/databases", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

fn root_json(scan: &str, published: &str) -> Value {
    json!({"scan_path": scan, "published_path": published, "exclude": ["*.tmp"]})
}

fn errors_of(body: &Value) -> Vec<String> {
    assert_eq!(body["code"], "invalid_database", "{body}");
    body["args"]["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["field"].as_str().unwrap().to_string())
        .collect()
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn the_admin_creates_a_database_with_roots_and_sees_it_listed() {
    let h = harness().await;
    let (s, body) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases",
            Some(json!({
                "name": "media",
                "transform": "accent-folding",
                "one_filesystem": false,
                "schedule": "every 6h",
                "roots": [root_json("/data/media", "/mnt/tank/media")],
            })),
        )
        .await;
    assert_eq!(s, 201, "{body}");
    assert_eq!(body["name"], "media");
    // the Transform is stored as its resolved ID
    assert_eq!(body["transform"], "und-t-und-latn-d0-ascii");
    assert_eq!(body["one_filesystem"], false);
    assert_eq!(body["schedule"], "every 6h");
    assert_eq!(body["roots"][0]["scan_path"], "/data/media");
    assert_eq!(body["roots"][0]["published_path"], "/mnt/tank/media");
    assert_eq!(body["roots"][0]["exclude"], json!(["*.tmp"]));

    // the v1 admin list keeps its shape and gains the new fields
    let (_, all) = h.admin(Method::GET, "/api/v1/admin/databases", None).await;
    let media = all
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "media")
        .unwrap();
    assert_eq!(media["roots"][0]["published_path"], "/mnt/tank/media");
    assert_eq!(media["schedule"], "every 6h");
    let (s, one) = h
        .admin(Method::GET, "/api/v1/admin/databases/media", None)
        .await;
    assert_eq!(s, 200);
    assert_eq!(&one, media);

    // never updated until an Update runs, and listed for Users who can see it
    let list = h.list(&h.admin).await;
    assert_eq!(find(&list, "media")["update_state"], "never_updated");
    assert!(!names(&h.list(&h.kid).await).contains(&"media"));

    let (s, _) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases",
            Some(json!({"name": "media", "roots": [root_json("/x", "/x")]})),
        )
        .await;
    assert_eq!(s, 409);
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn invalid_databases_are_rejected_with_field_level_errors() {
    let h = harness().await;
    let create = |body: Value| h.admin(Method::POST, "/api/v1/admin/databases", Some(body));
    let (s, body) = create(json!({
        "name": "../evil",
        "transform": "nope",
        "schedule": "whenever",
        "roots": [
            {"scan_path": "relative/dir"},
            {"scan_path": "/ok", "published_path": "not-absolute"},
            {"scan_path": "/ok2", "exclude": ["[bad"]},
        ],
    }))
    .await;
    assert_eq!(s, 400);
    assert_eq!(body["message_id"], "error-invalid-database");
    let fields = errors_of(&body);
    for expected in [
        "name",
        "transform",
        "schedule",
        "roots[0].scan_path",
        "roots[1].published_path",
        "roots[2].exclude",
    ] {
        assert!(
            fields.iter().any(|f| f == expected),
            "{expected} in {fields:?}"
        );
    }
    assert!(body["args"]["errors"][0]["problem"].as_str().is_some());

    let (s, body) = create(json!({"name": "empty", "roots": []})).await;
    assert_eq!(s, 400);
    assert_eq!(errors_of(&body), ["roots"]);

    // nothing was created
    let list = h.list(&h.admin).await;
    assert_eq!(names(&list), ["main", "other", "fresh"]);
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn the_admin_edits_a_database_and_its_roots() {
    let h = harness().await;
    let (s, body) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/main",
            Some(json!({
                "transform": null,
                "one_filesystem": true,
                "schedule": "every 30m",
                "roots": [root_json("/scan/main", "/r"), root_json("/scan/extra", "/extra")],
            })),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["transform"], Value::Null);
    assert_eq!(body["roots"].as_array().unwrap().len(), 2);

    // roots individually: add, edit, delete (by position)
    let (s, body) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases/main/roots",
            Some(json!({"scan_path": "/scan/third", "published_path": "/third"})),
        )
        .await;
    assert_eq!(s, 201, "{body}");
    assert_eq!(body["roots"].as_array().unwrap().len(), 3);
    let (s, body) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/main/roots/1",
            Some(json!({"scan_path": "/scan/extra2", "published_path": "/extra"})),
        )
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["roots"][1]["scan_path"], "/scan/extra2");
    let (s, body) = h
        .admin(Method::DELETE, "/api/v1/admin/databases/main/roots/0", None)
        .await;
    assert_eq!(s, 200, "{body}");
    let published: Vec<&str> = body["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["published_path"].as_str().unwrap())
        .collect();
    assert_eq!(published, ["/extra", "/third"]);

    // invalid root changes are field-level errors and change nothing
    let (s, body) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases/main/roots",
            Some(json!({"scan_path": "/scan/dup", "published_path": "/third"})),
        )
        .await;
    assert_eq!(s, 400);
    // relative to the submitted Root, not to the Database's list
    assert_eq!(errors_of(&body), ["published_path"]);
    let (s, body) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/main/roots/0",
            Some(json!({"scan_path": "relative"})),
        )
        .await;
    assert_eq!(s, 400);
    assert_eq!(errors_of(&body), ["scan_path"]);
    let (s, _) = h
        .admin(Method::DELETE, "/api/v1/admin/databases/main/roots/9", None)
        .await;
    assert_eq!(s, 404);
    let (_, now) = h
        .admin(Method::GET, "/api/v1/admin/databases/main", None)
        .await;
    assert_eq!(now["roots"].as_array().unwrap().len(), 2);

    // a Database keeps at least one Root
    h.admin(Method::DELETE, "/api/v1/admin/databases/main/roots/1", None)
        .await;
    let (s, body) = h
        .admin(Method::DELETE, "/api/v1/admin/databases/main/roots/0", None)
        .await;
    assert_eq!(s, 400);
    assert_eq!(errors_of(&body), ["roots"]);

    // the Index and what Users see are untouched by editing the definition
    assert_eq!(find(&h.list(&h.kid).await, "main")["index_version"], 77);

    let (s, _) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/ghost",
            Some(json!({"roots": [root_json("/a", "/a")]})),
        )
        .await;
    assert_eq!(s, 404);
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn deleting_a_database_removes_it_its_index_and_the_rules_naming_it() {
    let h = harness().await;
    let index = h.state.path().join("main.l64");
    assert!(index.exists());
    let (s, _) = h
        .admin(Method::DELETE, "/api/v1/admin/databases/main", None)
        .await;
    assert_eq!(s, 204);
    assert!(!index.exists());
    assert_eq!(names(&h.list(&h.admin).await), ["other", "fresh"]);
    assert!(h.list(&h.kid).await.is_empty());
    let (s, _) = h
        .admin(Method::GET, "/api/v1/admin/databases/main", None)
        .await;
    assert_eq!(s, 404);
    let (s, _) = h
        .admin(Method::DELETE, "/api/v1/admin/databases/main", None)
        .await;
    assert_eq!(s, 404);

    // a new Database of the same name does not inherit the old rules
    let (s, _) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases",
            Some(json!({"name": "main", "roots": [root_json("/scan/new", "/r")]})),
        )
        .await;
    assert_eq!(s, 201);
    assert!(h.list(&h.kid).await.is_empty());
    // and starts without the old Index
    let list = h.list(&h.admin).await;
    let main = find(&list, "main");
    assert_eq!(main["update_state"], "never_updated");
    assert_eq!(main["entries"], 0);
    assert_eq!(h.search_total(&h.admin, "db:main").await, 0);
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn a_stale_index_left_in_the_data_directory_does_not_come_back_with_a_new_database() {
    let h = harness().await;
    // what a crashed delete could leave behind
    std::fs::write(h.state.path().join("ghost.l64"), b"junk").unwrap();
    std::fs::write(h.state.path().join("ghost.l64.totals"), b"junk").unwrap();
    let (s, _) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases",
            Some(json!({"name": "ghost", "roots": [root_json("/scan/g", "/g")]})),
        )
        .await;
    assert_eq!(s, 201);
    let list = h.list(&h.admin).await;
    assert_eq!(find(&list, "ghost")["update_state"], "never_updated");
    assert!(!h.state.path().join("ghost.l64.totals").exists());
}

#[tokio::test]
async fn a_delete_that_cannot_move_the_index_aside_leaves_the_database_intact() {
    let h = harness().await;
    let index = h.state.path().join("other.l64");
    // a directory in the way of the tombstone name makes the rename fail
    // (renaming a file onto a non-empty directory is refused)
    let blocker = h.state.path().join("other.l64.deleted");
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("x"), b"x").unwrap();
    let (s, _) = h
        .admin(Method::DELETE, "/api/v1/admin/databases/other", None)
        .await;
    assert_eq!(s, 500);
    assert!(index.exists());
    assert!(names(&h.list(&h.admin).await).contains(&"other"));
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn schedules_with_non_ascii_text_are_field_errors_not_crashes() {
    let h = harness().await;
    for bad in ["every 5é", "every é", "every ", "every 5", "é"] {
        let (s, body) = h
            .admin(
                Method::POST,
                "/api/v1/admin/databases",
                Some(json!({"name": "s", "schedule": bad, "roots": [root_json("/a", "/a")]})),
            )
            .await;
        assert_eq!(s, 400, "{bad}");
        assert_eq!(errors_of(&body), ["schedule"], "{bad}");
    }
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn a_published_path_used_by_two_roots_is_reported_on_the_second() {
    let h = harness().await;
    let (s, body) = h
        .admin(
            Method::POST,
            "/api/v1/admin/databases",
            Some(json!({"name": "d", "roots": [
                root_json("/a", "/mnt/x"),
                root_json("/b", "/mnt/y"),
                root_json("/c", "/mnt/x/"),
            ]})),
        )
        .await;
    assert_eq!(s, 400);
    assert_eq!(errors_of(&body), ["roots[2].published_path"]);
}

#[tokio::test]
async fn database_administration_is_admin_only() {
    let h = harness().await;
    let k = &h.kid;
    let body = |path: &str| {
        Some(if path.ends_with("/exclude") {
            json!({"patterns": []})
        } else {
            json!({"name": "x", "roots": [root_json("/a", "/a")]})
        })
    };
    for (method, path) in [
        (Method::GET, "/api/v1/admin/exclude"),
        (Method::PUT, "/api/v1/admin/exclude"),
        (Method::GET, "/api/v1/admin/databases"),
        (Method::POST, "/api/v1/admin/databases"),
        (Method::GET, "/api/v1/admin/databases/main"),
        (Method::PUT, "/api/v1/admin/databases/main"),
        (Method::DELETE, "/api/v1/admin/databases/main"),
        (Method::POST, "/api/v1/admin/databases/main/roots"),
        (Method::PUT, "/api/v1/admin/databases/main/roots/0"),
        (Method::DELETE, "/api/v1/admin/databases/main/roots/0"),
        (
            Method::PUT,
            "/api/v1/admin/databases/main/remap-suggestions",
        ),
    ] {
        let (s, _) = h.send(method.clone(), path, k, body(path)).await;
        assert_eq!(s, 403, "{method} {path}");
    }
}

fn rules_of(body: &Value) -> Vec<(String, String)> {
    body["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["from"].as_str().unwrap().into(),
                r["to"].as_str().unwrap().into(),
            )
        })
        .collect()
}

#[tokio::test]
async fn suggested_remap_rules_are_set_by_the_admin_and_read_by_users_who_see_the_database() {
    let h = harness().await;
    let (s, body) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/main/remap-suggestions",
            Some(json!({"rules": [
                {"from": "/r/pub/", "to": "Z:\\pub"},
                {"from": "/r/top", "to": "/mnt/top"},
                {"from": "/r", "to": "/mnt/r"},
            ]})),
        )
        .await;
    assert_eq!(s, 200, "{body}");

    // the Admin reads all of them (paths normalised), in the order set
    let (s, body) = h
        .send(
            Method::GET,
            "/api/v1/databases/main/remap-suggestions",
            &h.admin,
            None,
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(
        rules_of(&body),
        [
            ("/r/pub".into(), "Z:\\pub".into()),
            ("/r/top".into(), "/mnt/top".into()),
            ("/r".into(), "/mnt/r".into())
        ]
    );

    // kid may see only /r/pub: they get the rules inside it and above it
    // (/r reaches their files), not the one about the sibling /r/top
    let (s, body) = h
        .send(
            Method::GET,
            "/api/v1/databases/main/remap-suggestions",
            &h.kid,
            None,
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(
        rules_of(&body),
        [
            ("/r/pub".into(), "Z:\\pub".into()),
            ("/r".into(), "/mnt/r".into())
        ]
    );

    // a Database kid cannot see is as unknown as one that does not exist
    let (s_hidden, hidden) = h
        .send(
            Method::GET,
            "/api/v1/databases/other/remap-suggestions",
            &h.kid,
            None,
        )
        .await;
    let (s_ghost, ghost) = h
        .send(
            Method::GET,
            "/api/v1/databases/ghost/remap-suggestions",
            &h.kid,
            None,
        )
        .await;
    assert_eq!((s_hidden, &hidden), (404, &ghost));
    assert_eq!(s_ghost, 404);

    // setting replaces the whole list
    h.admin(
        Method::PUT,
        "/api/v1/admin/databases/main/remap-suggestions",
        Some(json!({"rules": []})),
    )
    .await;
    let (_, body) = h
        .send(
            Method::GET,
            "/api/v1/databases/main/remap-suggestions",
            &h.admin,
            None,
        )
        .await;
    assert!(rules_of(&body).is_empty());
}

#[tokio::test]
async fn invalid_suggested_remap_rules_are_rejected_with_field_errors() {
    let h = harness().await;
    let (s, body) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/main/remap-suggestions",
            Some(json!({"rules": [
                {"from": "relative", "to": "/x"},
                {"from": "/r/a", "to": " "},
                {"from": "/r/b", "to": "/x"},
                {"from": "/r/b/", "to": "/y"},
            ]})),
        )
        .await;
    assert_eq!(s, 400);
    assert_eq!(body["code"], "invalid_remap_suggestions");
    let fields: Vec<&str> = body["args"]["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["rules[0].from", "rules[1].to", "rules[3].from"]);
    let (s, _) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/ghost/remap-suggestions",
            Some(json!({"rules": []})),
        )
        .await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn suggested_remap_rules_survive_editing_the_definition() {
    let h = harness().await;
    h.admin(
        Method::PUT,
        "/api/v1/admin/databases/main/remap-suggestions",
        Some(json!({"rules": [{"from": "/r", "to": "/mnt/r"}]})),
    )
    .await;
    h.admin(
        Method::PUT,
        "/api/v1/admin/databases/main",
        Some(json!({"roots": [root_json("/scan/main", "/r")]})),
    )
    .await;
    let (_, body) = h
        .admin(Method::GET, "/api/v1/admin/databases/main", None)
        .await;
    assert_eq!(
        body["remap_suggestions"],
        json!([{"from": "/r", "to": "/mnt/r"}])
    );
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn schedule_intervals_are_capped_at_a_year() {
    let h = harness().await;
    let create = |schedule: &str| {
        h.admin(
            Method::POST,
            "/api/v1/admin/databases",
            Some(json!({"name": "cap", "schedule": schedule, "roots": [root_json("/a", "/a")]})),
        )
    };
    for bad in [
        "every 366d",
        "every 525601m",
        "every 8761h",
        "every 99999999999999999d",
    ] {
        let (s, body) = create(bad).await;
        assert_eq!(s, 400, "{bad}");
        assert_eq!(errors_of(&body), ["schedule"], "{bad}");
    }
    let (s, body) = create("every 365d").await;
    assert_eq!(s, 201, "{body}");
}

#[tokio::test]
async fn suggested_remap_rules_must_concern_the_databases_published_paths() {
    let h = harness().await;
    // main's only Root is published at /r
    let (s, body) = h
        .admin(
            Method::PUT,
            "/api/v1/admin/databases/main/remap-suggestions",
            Some(json!({"rules": [
                {"from": "/", "to": "/a"},
                {"from": "/r/deep/er", "to": "/b"},
                {"from": "/elsewhere", "to": "/c"},
                {"from": "/rx", "to": "/d"},
            ]})),
        )
        .await;
    assert_eq!(s, 400, "{body}");
    assert_eq!(body["code"], "invalid_remap_suggestions");
    let fields: Vec<&str> = body["args"]["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["rules[2].from", "rules[3].from"]);
}

fn write_tombstones(dir: &Path, name: &str) -> [std::path::PathBuf; 2] {
    let a = dir.join(format!("{name}.l64.deleted"));
    let b = dir.join(format!("{name}.l64.totals.deleted"));
    std::fs::write(&a, b"x").unwrap();
    std::fs::write(&b, b"x").unwrap();
    [a, b]
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[tokio::test]
async fn leftover_delete_tombstones_are_swept_at_startup_and_on_create() {
    let state = tempfile::tempdir().unwrap();
    let left = write_tombstones(state.path(), "crashed");
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let mut options = ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            ..Seed::default()
        },
    );
    options.log = Some(std::sync::Arc::new(move |l: &str| {
        sink.lock().unwrap().push(l.to_string())
    }));
    let server = Server::start(options).await.unwrap();
    assert!(left.iter().all(|f| !f.exists()));
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("crashed")));

    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let left = write_tombstones(state.path(), "again");
    let r = http
        .post(format!("{base}/api/v1/admin/databases"))
        .bearer_auth(admin)
        .json(&json!({"name": "again", "roots": [root_json("/a", "/a")]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    assert!(left.iter().all(|f| !f.exists()));
}
