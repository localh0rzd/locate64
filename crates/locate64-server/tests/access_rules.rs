//! Users, Access rules and their enforcement in search, through `/api/v1`.
use crate::common;

use crate::support;

use locate64_server::{Seed, SeedDatabase, Server, ServerOptions};
use serde_json::{Value, json};
use std::path::Path;

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    log: crate::test_log::LogCapture,
}

fn write_index(dir: &Path, name: &str, entries: Vec<locate64_core::Entry>) -> std::path::PathBuf {
    let path = dir.join(format!("{name}.l64"));
    std::fs::write(&path, common::bytes_of(entries, None)).unwrap();
    path
}

/// Database `main` has the tree below; `other` has one file.
fn main_tree() -> Vec<locate64_core::Entry> {
    use common::{dir, file};
    vec![
        dir("/r", 1),
        file("/r/top.bin", 1, 2),
        dir("/r/pub", 1),
        file("/r/pub/a.bin", 10, 2),
        dir("/r/pub/secret", 1),
        file("/r/pub/secret/s.bin", 1000, 2),
        dir("/r/team", 1),
        dir("/r/team/alice", 1),
        file("/r/team/alice/x.bin", 100, 2),
        dir("/r/team/bob", 1),
        file("/r/team/bob/z.bin", 7777, 2),
    ]
}

fn other_tree() -> Vec<locate64_core::Entry> {
    use common::{dir, file};
    vec![dir("/o", 1), file("/o/o.bin", 3, 2)]
}

fn seed_with(users: impl FnOnce(&Seed) -> Vec<locate64_server::SeedUser>, fixtures: &Path) -> Seed {
    let databases = [("main", main_tree()), ("other", other_tree())]
        .into_iter()
        .map(|(n, e)| SeedDatabase {
            name: n.into(),
            index_source: Some(write_index(fixtures, n, e)),
            ..SeedDatabase::default()
        })
        .collect();
    let mut seed = Seed {
        admin_password: Some("pw".into()),
        databases,
        ..Seed::default()
    };
    seed.users = users(&seed);
    seed
}

async fn harness() -> Harness {
    harness_seeded(|_| Vec::new()).await
}

async fn harness_seeded(users: impl FnOnce(&Seed) -> Vec<locate64_server::SeedUser>) -> Harness {
    harness_searching(users, locate64_server::SearchSettings::default()).await
}

async fn harness_searching(
    users: impl FnOnce(&Seed) -> Vec<locate64_server::SeedUser>,
    search: locate64_server::SearchSettings,
) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let log = crate::test_log::LogCapture::install_debug();
    let seed = seed_with(users, fixtures.path());
    let server = Server::start(ServerOptions {
        search,
        ..ServerOptions::new(state.path().to_path_buf(), seed)
    })
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    Harness {
        _server: server,
        _state: state,
        _fixtures: fixtures,
        http,
        base,
        admin,
        log,
    }
}

impl Harness {
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut r = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let status = r.status().as_u16();
        let text = r.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn as_admin(&self, method: reqwest::Method, path: &str, body: Value) -> (u16, Value) {
        self.send(method, path, &self.admin, Some(body)).await
    }

    async fn create_user(&self, name: &str) -> String {
        let (status, _) = self
            .as_admin(
                reqwest::Method::POST,
                "/api/v1/users",
                json!({"name": name, "password": format!("{name}-pw")}),
            )
            .await;
        assert_eq!(status, 201);
        support::api_token_for(&self.http, &self.base, name, &format!("{name}-pw"), "t").await
    }
}

#[tokio::test]
async fn non_admins_get_403_on_user_and_access_rule_endpoints() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    for (method, path) in [
        (reqwest::Method::GET, "/api/v1/users"),
        (reqwest::Method::POST, "/api/v1/users"),
        (reqwest::Method::PATCH, "/api/v1/users/kid"),
        (reqwest::Method::DELETE, "/api/v1/users/kid"),
        (reqwest::Method::GET, "/api/v1/users/kid/rules"),
        (reqwest::Method::POST, "/api/v1/users/kid/rules"),
        (reqwest::Method::PUT, "/api/v1/users/kid/rules/1"),
        (reqwest::Method::DELETE, "/api/v1/users/kid/rules/1"),
        (reqwest::Method::GET, "/api/v1/users/kid/effective-rules"),
    ] {
        let (status, body) = h.send(method.clone(), path, &kid, Some(json!({}))).await;
        assert_eq!(status, 403, "{method} {path}");
        assert_eq!(body["code"], "forbidden");
    }
}

use reqwest::Method;

impl Harness {
    async fn search(&self, token: &str, query: &str) -> Value {
        let (status, body) = self
            .send(
                Method::POST,
                "/api/v1/search",
                token,
                Some(json!({"query": query})),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn rule(&self, user: &str, rule: Value) -> i64 {
        let (status, body) = self
            .as_admin(Method::POST, &format!("/api/v1/users/{user}/rules"), rule)
            .await;
        assert_eq!(status, 201, "{body}");
        body["id"].as_i64().unwrap()
    }
}

fn total(body: &Value) -> u64 {
    body["total"].as_u64().unwrap()
}

fn hit_paths(body: &Value) -> Vec<String> {
    let mut p: Vec<String> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap().to_string())
        .collect();
    p.sort();
    p
}

fn hit<'a>(body: &'a Value, path: &str) -> &'a Value {
    body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["path"] == path)
        .unwrap_or_else(|| panic!("no Hit for {path}"))
}

fn allow(database: &str, path: Option<&str>) -> Value {
    json!({"database": database, "path": path, "effect": "allow"})
}

fn deny(database: &str, path: Option<&str>) -> Value {
    json!({"database": database, "path": path, "effect": "deny"})
}

#[tokio::test]
async fn a_user_without_access_to_a_database_gets_no_hits_from_it() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    assert_eq!(total(&h.search(&kid, "bin").await), 0);
    h.rule("kid", allow("other", None)).await;
    let body = h.search(&kid, "bin").await;
    assert_eq!(hit_paths(&body), ["/o/o.bin"]);
    assert_eq!(body["complete"], true);
    // the hidden Database is not even a known name
    let (status, err) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &kid,
            Some(json!({"query": "db:main bin"})),
        )
        .await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "invalid_query");
    // the Admin still sees both
    assert_eq!(total(&h.search(&h.admin, "bin").await), 6);
}

#[tokio::test]
async fn a_subtree_allow_shows_only_that_subtree_with_no_ancestors() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", Some("/r/team/alice"))).await;
    let body = h.search(&kid, "").await;
    assert_eq!(hit_paths(&body), ["/r/team/alice", "/r/team/alice/x.bin"]);
    assert_eq!(total(&body), 2);
    let alice = hit(&body, "/r/team/alice");
    assert_eq!(alice["folder_size"], 100);
    assert_eq!(alice["entry_count"], 1);
    // nothing about the siblings leaks, even by name
    assert_eq!(total(&h.search(&kid, "bob").await), 0);
}

#[tokio::test]
async fn deny_inside_allow_hides_the_subtree_from_hits_totals_and_folder_sizes() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    let full = h.search(&h.admin, "type:dir").await;
    assert_eq!(hit(&full, "/r")["folder_size"], 8888);
    h.rule("kid", allow("main", None)).await;
    h.rule("kid", deny("main", Some("/r/pub/secret"))).await;
    let all = h.search(&kid, "").await;
    assert_eq!(total(&all), 9);
    assert_eq!(total(&h.search(&kid, "secret").await), 0);
    assert_eq!(total(&h.search(&kid, "s.bin").await), 0);
    let dirs = h.search(&kid, "type:dir").await;
    assert_eq!(hit(&dirs, "/r")["folder_size"], 7888);
    assert_eq!(hit(&dirs, "/r")["entry_count"], 8);
    assert_eq!(hit(&dirs, "/r/pub")["folder_size"], 10);
    assert_eq!(hit(&dirs, "/r/pub")["entry_count"], 1);
}

#[tokio::test]
async fn whole_database_withhold_wins_over_a_subtree_allow() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", Some("/r/pub"))).await;
    h.rule("kid", deny("main", None)).await;
    assert_eq!(total(&h.search(&kid, "").await), 0);
}

#[tokio::test]
async fn users_with_identical_rules_get_identical_results_and_other_rules_other_totals() {
    let h = harness().await;
    let a = h.create_user("a").await;
    let b = h.create_user("b").await;
    let c = h.create_user("c").await;
    // the same rules, added in a different order, with one repeated
    h.rule("a", allow("main", Some("/r/pub"))).await;
    h.rule("a", deny("main", Some("/r/pub/secret"))).await;
    h.rule("b", deny("main", Some("/r/pub/secret"))).await;
    h.rule("b", allow("main", Some("/r/pub"))).await;
    h.rule("b", allow("main", Some("/r/pub"))).await;
    h.rule("c", allow("main", Some("/r/pub"))).await;
    let ra = h.search(&a, "type:dir").await;
    let rb = h.search(&b, "type:dir").await;
    let rc = h.search(&c, "type:dir").await;
    // each response carries its own result id
    assert_eq!(ra["hits"], rb["hits"]);
    assert_eq!(ra["total"], rb["total"]);
    assert_eq!(total(&ra), 1);
    assert_eq!(hit(&ra, "/r/pub")["folder_size"], 10);
    assert_eq!(hit(&rc, "/r/pub")["folder_size"], 1010);
    assert_eq!(total(&rc), 2);
}

#[tokio::test]
async fn changing_or_revoking_a_rule_applies_to_the_next_request() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    let id = h.rule("kid", allow("main", Some("/r/pub"))).await;
    assert_eq!(total(&h.search(&kid, "bin").await), 2);
    let (status, _) = h
        .as_admin(
            Method::PUT,
            &format!("/api/v1/users/kid/rules/{id}"),
            allow("main", Some("/r/team/alice")),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        hit_paths(&h.search(&kid, "bin").await),
        ["/r/team/alice/x.bin"]
    );
    let deny_id = h
        .rule("kid", deny("main", Some("/r/team/alice/x.bin")))
        .await;
    assert_eq!(total(&h.search(&kid, "bin").await), 0);
    let (status, _) = h
        .send(
            Method::DELETE,
            &format!("/api/v1/users/kid/rules/{deny_id}"),
            &h.admin,
            None,
        )
        .await;
    assert_eq!(status, 204);
    assert_eq!(total(&h.search(&kid, "bin").await), 1);
    let (status, _) = h
        .send(
            Method::DELETE,
            &format!("/api/v1/users/kid/rules/{id}"),
            &h.admin,
            None,
        )
        .await;
    assert_eq!(status, 204);
    assert_eq!(total(&h.search(&kid, "bin").await), 0);
}

#[tokio::test]
async fn a_disabled_user_cannot_sign_in_or_use_a_token_or_session() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    let session = h
        .http
        .post(format!("{}/api/v1/session", h.base))
        .json(&json!({"username": "kid", "password": "kid-pw"}))
        .send()
        .await
        .unwrap();
    let cookie = support::cookie_pair(&session);
    let (status, body) = h
        .as_admin(
            Method::PATCH,
            "/api/v1/users/kid",
            json!({"disabled": true}),
        )
        .await;
    assert_eq!((status, &body["disabled"]), (200, &json!(true)));
    let (status, _) = h.send(Method::GET, "/api/v1/user", &kid, None).await;
    assert_eq!(status, 401);
    let with_cookie = h
        .http
        .get(format!("{}/api/v1/user", h.base))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(with_cookie.status(), 401);
    let sign_in = h
        .http
        .post(format!("{}/api/v1/session", h.base))
        .json(&json!({"username": "kid", "password": "kid-pw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(sign_in.status(), 401);
    // enabling does not revive the old token or session: they were deleted
    h.as_admin(
        Method::PATCH,
        "/api/v1/users/kid",
        json!({"disabled": false}),
    )
    .await;
    let (status, _) = h.send(Method::GET, "/api/v1/user", &kid, None).await;
    assert_eq!(status, 401);
    let with_cookie = h
        .http
        .get(format!("{}/api/v1/user", h.base))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(with_cookie.status(), 401);
    // but signing in again works
    let again = support::api_token_for(&h.http, &h.base, "kid", "kid-pw", "t2").await;
    let (status, _) = h.send(Method::GET, "/api/v1/user", &again, None).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn a_password_change_ends_the_users_sessions_but_not_the_changers_own() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    let session = |name: &'static str, password: &'static str| {
        let (http, base) = (h.http.clone(), h.base.clone());
        async move {
            let r = http
                .post(format!("{base}/api/v1/session"))
                .json(&json!({"username": name, "password": password}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            support::cookie_pair(&r)
        }
    };
    let whoami = |cookie: String| {
        let (http, base) = (h.http.clone(), h.base.clone());
        async move {
            http.get(format!("{base}/api/v1/user"))
                .header("cookie", cookie)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    let kid_cookie = session("kid", "kid-pw").await;
    let (status, _) = h
        .as_admin(
            Method::PATCH,
            "/api/v1/users/kid",
            json!({"password": "new-pw"}),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(whoami(kid_cookie).await, 401);
    // API tokens are revoked on their own, not by a password change
    let (status, _) = h.send(Method::GET, "/api/v1/user", &kid, None).await;
    assert_eq!(status, 200);
    assert_eq!(whoami(session("kid", "new-pw").await).await, 200);

    // an Admin changing their own password stays signed in where they did it
    let mine = session("admin", "pw").await;
    let other = session("admin", "pw").await;
    let r = h
        .http
        .patch(format!("{}/api/v1/users/admin", h.base))
        .header("cookie", &mine)
        .header(support::CSRF, "1")
        .json(&json!({"password": "pw2"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(whoami(mine).await, 200);
    assert_eq!(whoami(other).await, 401);
}

#[tokio::test]
async fn users_can_be_created_renamed_and_deleted_and_the_admin_is_protected() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("other", None)).await;
    let (status, body) = h
        .as_admin(
            Method::POST,
            "/api/v1/users",
            json!({"name": "kid", "password": "x"}),
        )
        .await;
    assert_eq!((status, &body["code"]), (409, &json!("user_exists")));
    for bad in [json!({"name": "", "password": "x"}), json!({"name": "n"})] {
        let (status, _) = h.as_admin(Method::POST, "/api/v1/users", bad).await;
        assert_eq!(status, 400);
    }
    let (status, _) = h
        .as_admin(Method::PATCH, "/api/v1/users/kid", json!({"name": "child"}))
        .await;
    assert_eq!(status, 200);
    // the token and the rules carry over to the new name
    assert_eq!(hit_paths(&h.search(&kid, "bin").await), ["/o/o.bin"]);
    let (_, users) = h.send(Method::GET, "/api/v1/users", &h.admin, None).await;
    let names: Vec<&str> = users
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["admin", "child"]);
    for (method, body) in [
        (Method::PATCH, json!({"disabled": true})),
        (Method::PATCH, json!({"name": "root"})),
        (Method::DELETE, json!({})),
    ] {
        let (status, body) = h.as_admin(method, "/api/v1/users/admin", body).await;
        assert_eq!((status, &body["code"]), (409, &json!("admin_protected")));
    }
    let (status, _) = h
        .send(Method::DELETE, "/api/v1/users/child", &h.admin, None)
        .await;
    assert_eq!(status, 204);
    let (status, _) = h.send(Method::GET, "/api/v1/user", &kid, None).await;
    assert_eq!(status, 401);
    let (status, _) = h
        .send(Method::DELETE, "/api/v1/users/child", &h.admin, None)
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn invalid_rules_are_refused() {
    let h = harness().await;
    h.create_user("kid").await;
    for body in [
        json!({"database": "main", "path": "relative", "effect": "allow"}),
        json!({"database": "main", "effect": "maybe"}),
        json!({"database": "main", "effect": "allow", "permission": "root"}),
        json!({"database": "nope", "effect": "allow"}),
    ] {
        let (status, _) = h
            .as_admin(Method::POST, "/api/v1/users/kid/rules", body.clone())
            .await;
        assert_eq!(status, 400, "{body}");
    }
    let (status, _) = h
        .as_admin(
            Method::POST,
            "/api/v1/users/ghost/rules",
            allow("main", None),
        )
        .await;
    assert_eq!(status, 404);
    let (status, _) = h
        .as_admin(
            Method::POST,
            "/api/v1/users/admin/rules",
            allow("main", None),
        )
        .await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn the_effective_rule_set_preview_matches_what_the_user_sees() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", Some("/r/pub"))).await;
    h.rule(
        "kid",
        json!({"database": "main", "path": "/r/pub", "effect": "allow", "permission": "content"}),
    )
    .await;
    h.rule("kid", allow("main", Some("/r/team/alice"))).await;
    h.rule("kid", deny("main", Some("/r/pub/secret"))).await;
    let (status, preview) = h
        .send(
            Method::GET,
            "/api/v1/users/kid/effective-rules",
            &h.admin,
            None,
        )
        .await;
    assert_eq!(status, 200);
    let main = preview
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["database"] == "main")
        .unwrap();
    assert_eq!(main["access"], "restricted");
    assert_eq!(
        main["allow"],
        json!([
            {"path": "/r/pub", "permission": "content"},
            {"path": "/r/team/alice", "permission": "metadata"},
        ])
    );
    assert_eq!(main["deny"], json!(["/r/pub/secret"]));
    assert_eq!(main["entries"], h.search(&kid, "db:main").await["total"]);
    let other = preview
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["database"] == "other")
        .unwrap();
    assert_eq!(
        (&other["access"], &other["entries"]),
        (&json!("none"), &json!(0))
    );
    assert_eq!(total(&h.search(&kid, "db:main").await), 4);
    // one Database, and the Admin's own preview
    let (_, one) = h
        .send(
            Method::GET,
            "/api/v1/users/admin/effective-rules?database=other",
            &h.admin,
            None,
        )
        .await;
    assert_eq!(one[0]["access"], "full");
    assert_eq!(one[0]["entries"], 2);
    assert_eq!(one.as_array().unwrap().len(), 1);
}

fn seeded_kid() -> Vec<locate64_server::SeedUser> {
    use locate64_server::{Effect, Permission, SeedRule, SeedUser};
    vec![SeedUser {
        name: "kid".into(),
        password: Some("kid-pw".into()),
        disabled: None,
        rules: Some(vec![
            SeedRule {
                database: "main".into(),
                path: Some("/r/pub".into()),
                effect: Effect::Allow,
                permission: Permission::Metadata,
            },
            SeedRule {
                database: "main".into(),
                path: Some("/r/pub/secret".into()),
                effect: Effect::Deny,
                permission: Permission::Metadata,
            },
        ]),
    }]
}

#[tokio::test]
async fn seeded_users_and_rules_apply_and_the_admin_bypasses_restrictions() {
    let h = harness_seeded(|_| seeded_kid()).await;
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kid-pw", "t").await;
    assert_eq!(hit_paths(&h.search(&kid, "bin").await), ["/r/pub/a.bin"]);
    // restricting rules exist, and the Admin still sees every Database whole
    assert_eq!(total(&h.search(&h.admin, "bin").await), 6);
    assert_eq!(total(&h.search(&h.admin, "db:main").await), 11);
    let (_, rules) = h
        .send(Method::GET, "/api/v1/users/kid/rules", &h.admin, None)
        .await;
    assert_eq!(rules.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn reseeding_makes_a_seeded_users_rules_match_the_seed_without_duplicates() {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let run = |users: Vec<locate64_server::SeedUser>| {
        let mut seed = seed_with(|_| Vec::new(), fixtures.path());
        seed.users = users;
        ServerOptions::new(state.path().to_path_buf(), seed)
    };
    let rules_after = |server: locate64_server::RunningServer| async move {
        let http = reqwest::Client::new();
        let base = format!("http://{}", server.addr());
        let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
        let body: Value = http
            .get(format!("{base}/api/v1/users/kid/rules"))
            .bearer_auth(admin)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        body.as_array().unwrap().len()
    };
    let first = Server::start(run(seeded_kid())).await.unwrap();
    assert_eq!(rules_after(first).await, 2);
    let second = Server::start(run(seeded_kid())).await.unwrap();
    assert_eq!(rules_after(second).await, 2);
    let mut fewer = seeded_kid();
    fewer[0].rules.as_mut().unwrap().truncate(1);
    let third = Server::start(run(fewer)).await.unwrap();
    assert_eq!(rules_after(third).await, 1);
}

#[tokio::test]
async fn a_seed_file_defines_users_and_rules() {
    let toml = r#"
        data_dir = "/tmp/unused"
        [users.kid]
        password = "kid-pw"
        [[users.kid.rules]]
        database = "main"
        path = "/r/pub"
        [[users.kid.rules]]
        database = "main"
        path = "/r/pub/secret"
        effect = "deny"
        [users.off]
        disabled = true
    "#;
    let options = ServerOptions::resolve(Some(toml), &|_| None).unwrap();
    assert_eq!(options.seed.users.len(), 2);
    let kid = options.seed.users.iter().find(|u| u.name == "kid").unwrap();
    let rules = kid.rules.as_ref().unwrap();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[1].effect, locate64_server::Effect::Deny);
    assert_eq!(rules[0].permission, locate64_server::Permission::Metadata);
    assert!(
        options
            .seed
            .users
            .iter()
            .any(|u| u.name == "off" && u.disabled == Some(true))
    );
    let bad = r#"
        [users.kid]
        [[users.kid.rules]]
        database = "main"
        path = "relative"
    "#;
    let options = ServerOptions::resolve(Some(bad), &|_| None).unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut options = options;
    options.data_dir = state.path().to_path_buf();
    options.bind = "127.0.0.1:0".parse().unwrap();
    let err = Server::start(options).await.err().expect("refused");
    assert!(err.to_string().contains("user `kid`"), "{err}");
}

#[tokio::test]
async fn rule_paths_are_normalised_so_a_double_slash_deny_hides_the_database() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", Some("/r/pub/"))).await;
    // `/r/pub/` is `/r/pub`
    assert_eq!(total(&h.search(&kid, "bin").await), 2);
    let (_, rules) = h
        .send(Method::GET, "/api/v1/users/kid/rules", &h.admin, None)
        .await;
    assert_eq!(rules[0]["path"], "/r/pub");
    h.rule("kid", deny("main", Some("//"))).await;
    let (status, err) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &kid,
            Some(json!({"query": "db:main"})),
        )
        .await;
    assert_eq!((status, &err["code"]), (400, &json!("invalid_query")));
    let body = h.search(&kid, "").await;
    assert_eq!(total(&body), 0);
    assert_eq!(body["warnings"], json!([]));
}

#[tokio::test]
async fn a_seeded_disabled_user_cannot_sign_in() {
    let h = harness_seeded(|_| {
        let mut users = seeded_kid();
        users[0].disabled = Some(true);
        users
    })
    .await;
    let r = h
        .http
        .post(format!("{}/api/v1/session", h.base))
        .json(&json!({"username": "kid", "password": "kid-pw"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

/// Starts a Server on one persistent state directory with `users` seeded.
async fn restart(
    state: &Path,
    fixtures: &Path,
    users: Vec<locate64_server::SeedUser>,
) -> (
    locate64_server::RunningServer,
    reqwest::Client,
    String,
    String,
) {
    let mut seed = seed_with(|_| Vec::new(), fixtures);
    seed.users = users;
    let server = Server::start(ServerOptions::new(state.to_path_buf(), seed))
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    (server, http, base, admin)
}

#[tokio::test]
async fn a_restart_does_not_undo_admin_changes_the_seed_does_not_state() {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_s, http, base, admin) = restart(state.path(), fixtures.path(), seeded_kid()).await;
    let rules: Value = http
        .get(format!("{base}/api/v1/users/kid/rules"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let first = rules[0]["id"].as_i64().unwrap();
    let del = http
        .delete(format!("{base}/api/v1/users/kid/rules/{first}"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 204);
    let off = http
        .patch(format!("{base}/api/v1/users/kid"))
        .bearer_auth(&admin)
        .json(&json!({"disabled": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(off.status(), 200);
    drop(_s);
    let mut unstated = seeded_kid();
    unstated[0].rules = None;
    let (_s, http, base, admin) = restart(state.path(), fixtures.path(), unstated).await;
    let rules: Value = http
        .get(format!("{base}/api/v1/users/kid/rules"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        rules.as_array().unwrap().len(),
        1,
        "the revoked rule stays revoked"
    );
    let users: Value = http
        .get(format!("{base}/api/v1/users"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        users[1]["disabled"], true,
        "the disabled User stays disabled"
    );
    // a stated value does win
    let mut stated = seeded_kid();
    stated[0].disabled = Some(false);
    drop(_s);
    let (_s, http, base, admin) = restart(state.path(), fixtures.path(), stated).await;
    let users: Value = http
        .get(format!("{base}/api/v1/users"))
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(users[1]["disabled"], false);
}

#[tokio::test]
async fn rule_paths_with_empty_or_dot_segments_are_refused_by_the_api_and_the_seed() {
    let h = harness().await;
    h.create_user("kid").await;
    for bad in ["/r/pub//private", "/r/./x", "/r/y/../x"] {
        let (status, _) = h
            .as_admin(
                Method::POST,
                "/api/v1/users/kid/rules",
                deny("main", Some(bad)),
            )
            .await;
        assert_eq!(status, 400, "{bad}");
    }
    let bad = r#"
        [users.kid]
        [[users.kid.rules]]
        database = "main"
        path = "/r/pub//private"
        effect = "deny"
    "#;
    let mut options = ServerOptions::resolve(Some(bad), &|_| None).unwrap();
    let state = tempfile::tempdir().unwrap();
    options.data_dir = state.path().to_path_buf();
    options.bind = "127.0.0.1:0".parse().unwrap();
    let err = Server::start(options).await.err().expect("refused");
    assert!(err.to_string().contains("user `kid`"), "{err}");
}

#[tokio::test]
async fn a_deny_covering_every_allow_hides_the_database_name() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", Some("/r/x"))).await;
    h.rule("kid", deny("main", Some("/r"))).await;
    let (status, err) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &kid,
            Some(json!({"query": "db:main"})),
        )
        .await;
    assert_eq!((status, &err["code"]), (400, &json!("invalid_query")));
    assert_eq!(h.search(&kid, "").await["warnings"], json!([]));
}

// ---- Folder size in Server search (folder-size/09)

/// The Hits of `query` over the `main` tree as a Local search of the Export for
/// `rules` shows them: path -> (folder size, entry count) for directories.
fn local_totals(rules: &locate64_core::RuleSet, query: &str) -> Vec<(String, u64, u64)> {
    let index = common::index_of(main_tree());
    let export = locate64_core::Index::load(index.filtered_index_bytes(rules).unwrap()).unwrap();
    let mut out: Vec<_> = export
        .search(&locate64_core::Query::parse(query).unwrap())
        .iter()
        .filter_map(|h| {
            Some((
                h.published_path().to_string(),
                h.folder_size()?,
                h.entry_count()?,
            ))
        })
        .collect();
    out.sort();
    out
}

fn server_totals(body: &Value) -> Vec<(String, u64, u64)> {
    let mut out: Vec<_> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["type"] == "dir")
        .map(|h| {
            (
                h["path"].as_str().unwrap().to_string(),
                h["folder_size"].as_u64().unwrap(),
                h["entry_count"].as_u64().unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn a_restricted_users_totals_equal_local_search_of_their_export_and_hide_hidden_content() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", None)).await;
    h.rule("kid", deny("main", Some("/r/pub/secret"))).await;
    h.rule("kid", deny("main", Some("/r/team/bob"))).await;
    let rules = locate64_core::RuleSet::new()
        .allow("/")
        .unwrap()
        .deny("/r/pub/secret")
        .unwrap()
        .deny("/r/team/bob")
        .unwrap();

    let mine = server_totals(&h.search(&kid, "type:dir").await);
    assert_eq!(mine, local_totals(&rules, "type:dir"));
    // 1 + 10 + 100 = 111 visible bytes under /r, the hidden 1000 and 7777 are not in it
    assert!(mine.contains(&("/r".to_string(), 111, 6)), "{mine:?}");

    // the unrestricted Admin sees the whole Index
    let admin = server_totals(&h.search(&h.admin, "type:dir").await);
    assert!(admin.contains(&("/r".to_string(), 8888, 10)), "{admin:?}");
    assert_ne!(admin, mine);
}

const THRESHOLDS: [std::time::Duration; 2] = [
    std::time::Duration::from_secs(3600),
    std::time::Duration::ZERO,
];

fn searching(threshold: std::time::Duration) -> locate64_server::SearchSettings {
    locate64_server::SearchSettings {
        stream_threshold: threshold,
        ..locate64_server::SearchSettings::default()
    }
}

impl Harness {
    /// Like `search`, but whichever mode answers: an NDJSON stream's Hits
    /// are returned in the paged shape.
    async fn search_either(&self, token: &str, query: &str) -> Value {
        let r = self
            .http
            .post(format!("{}/api/v1/search", self.base))
            .bearer_auth(token)
            .json(&json!({"query": query}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        if r.headers()["content-type"] != "application/x-ndjson" {
            return r.json().await.unwrap();
        }
        let text = r.text().await.unwrap();
        let hits: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["type"] == "hits")
            .flat_map(|l| l["hits"].as_array().unwrap().clone())
            .collect();
        json!({"hits": hits})
    }
}

#[tokio::test]
async fn type_dir_size_queries_use_the_users_rule_set_totals() {
    for threshold in THRESHOLDS {
        type_dir_size_queries_in(threshold).await;
    }
}

async fn type_dir_size_queries_in(threshold: std::time::Duration) {
    let h = harness_searching(|_| Vec::new(), searching(threshold)).await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", None)).await;
    h.rule("kid", deny("main", Some("/r/pub/secret"))).await;
    // /r/pub is 1010 bytes for the Admin and 10 for the kid
    let big = "type:dir size:>500 /r/pub";
    let admin = h.search_either(&h.admin, big).await;
    assert!(hit_paths(&admin).contains(&"/r/pub".to_string()));
    let mine = h.search_either(&kid, big).await;
    assert!(!hit_paths(&mine).contains(&"/r/pub".to_string()), "{mine}");
    // and the other way round
    let small = h.search_either(&kid, "type:dir size:<=10 /r/pub").await;
    assert!(hit_paths(&small).contains(&"/r/pub".to_string()));
    let small = h.search_either(&h.admin, "type:dir size:<=10 /r/pub").await;
    assert!(!hit_paths(&small).contains(&"/r/pub".to_string()));
    // `size:` alone still matches files only
    let files = h.search_either(&kid, "size:>5").await;
    assert!(
        server_totals(&files).is_empty(),
        "no directory without type:dir: {files}"
    );
}

#[tokio::test]
async fn streamed_directory_hits_carry_the_same_totals_as_paged_ones() {
    let h = harness_searching(|_| Vec::new(), searching(std::time::Duration::ZERO)).await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", None)).await;
    h.rule("kid", deny("main", Some("/r/pub/secret"))).await;

    for (token, root_size, root_count) in [(&h.admin, 8888, 10), (&kid, 7888, 8)] {
        let r = h
            .http
            .post(format!("{}/api/v1/search", h.base))
            .bearer_auth(token)
            .json(&json!({"query": "type:dir"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.headers()["content-type"], "application/x-ndjson");
        let streamed = h.search_either(token, "type:dir").await;
        drop(r);
        let streamed = server_totals(&streamed);
        assert!(
            streamed.contains(&("/r".to_string(), root_size, root_count)),
            "{streamed:?}"
        );

        let (_, paged) = h
            .send(
                Method::POST,
                "/api/v1/search",
                token,
                Some(json!({"query": "type:dir", "stream": false})),
            )
            .await;
        assert_eq!(streamed, server_totals(&paged));
    }
    // a file Hit has no totals
    let (_, files) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &h.admin,
            Some(json!({"query": "top.bin", "stream": false})),
        )
        .await;
    assert!(hit(&files, "/r/top.bin")["folder_size"].is_null());
}

#[tokio::test]
async fn own_effective_rules_leave_out_hidden_databases_and_denies_outside_the_allows() {
    let h = harness().await;
    let kid = h.create_user("kid").await;
    h.rule("kid", allow("main", Some("/r/team/alice"))).await;
    h.rule("kid", deny("main", Some("/r/pub/secret"))).await;
    h.rule("kid", deny("main", Some("/r/team/alice/private")))
        .await;
    let (status, own) = h
        .send(Method::GET, "/api/v1/user/effective-rules", &kid, None)
        .await;
    assert_eq!(status, 200);
    // the Database "other" is hidden: absent, not listed as "none"
    assert_eq!(own.as_array().unwrap().len(), 1);
    assert_eq!(own[0]["database"], "main");
    // a deny outside every allow subtree would leak a path
    assert_eq!(own[0]["deny"], json!(["/r/team/alice/private"]));
    // the Admin's view of the same User keeps everything
    let (_, admin) = h
        .send(
            Method::GET,
            "/api/v1/users/kid/effective-rules",
            &h.admin,
            None,
        )
        .await;
    assert_eq!(admin.as_array().unwrap().len(), 2);
    assert_eq!(
        admin[0]["deny"],
        json!(["/r/pub/secret", "/r/team/alice/private"])
    );
    // a hidden Database answers as an unknown one does
    let (hidden_status, hidden) = h
        .send(
            Method::GET,
            "/api/v1/user/effective-rules?database=other",
            &kid,
            None,
        )
        .await;
    let (unknown_status, unknown) = h
        .send(
            Method::GET,
            "/api/v1/user/effective-rules?database=nope",
            &kid,
            None,
        )
        .await;
    assert_eq!((hidden_status, unknown_status), (400, 400));
    assert_eq!(hidden["code"], "unknown_database");
    assert_eq!(hidden["code"], unknown["code"]);
}

#[tokio::test]
async fn with_debug_a_users_first_request_logs_the_access_rules_and_rule_set_once() {
    let h = harness_seeded(|_| seeded_kid()).await;
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kid-pw", "t").await;
    h.search(&kid, "bin").await;
    let line = h.log.line_containing("Access: `kid`").await;
    assert!(line.contains("`main`"), "{line}");
    assert!(line.contains("allow /r/pub (metadata)"), "{line}");
    assert!(line.contains("deny /r/pub/secret"), "{line}");
    assert!(line.contains("Rule set "), "{line}");
    // `other` has no rule for kid, so it is hidden and not mentioned
    assert!(!line.contains("other"), "{line}");

    h.search(&kid, "bin").await;
    let count = || {
        h.log
            .lines()
            .iter()
            .filter(|l| l.contains("Access: `kid`"))
            .count()
    };
    assert_eq!(count(), 1, "{:#?}", h.log.lines());

    // the Admin sees every Database whole
    h.search(&h.admin, "bin").await;
    let admin = h
        .log
        .line_containing("Access: `admin`, Database `main`")
        .await;
    assert!(admin.contains("whole"), "{admin}");
}

#[tokio::test]
async fn the_access_report_covers_every_visible_database_whichever_endpoint_comes_first() {
    use locate64_server::{Effect, Permission, SeedRule, SeedUser};
    let rule = |database: &str| SeedRule {
        database: database.into(),
        path: None,
        effect: Effect::Allow,
        permission: Permission::Metadata,
    };
    let h = harness_seeded(|_| {
        vec![SeedUser {
            name: "wide".into(),
            password: Some("wide-pw".into()),
            disabled: None,
            rules: Some(vec![rule("main"), rule("other")]),
        }]
    })
    .await;
    let wide = support::api_token_for(&h.http, &h.base, "wide", "wide-pw", "t").await;
    // a search that asks about one Database only
    let (status, _) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &wide,
            Some(json!({"query": "db:main bin"})),
        )
        .await;
    assert_eq!(status, 200);
    let main = h
        .log
        .line_containing("Access: `wide`, Database `main`")
        .await;
    let other = h
        .log
        .line_containing("Access: `wide`, Database `other`")
        .await;
    // a whole-Database grant says which rule applies
    assert!(main.contains("allow / (metadata)"), "{main}");
    assert!(other.contains("allow / (metadata)"), "{other}");
    assert!(main.contains("no Rule set"), "{main}");
    // the Admin has no Access rules
    h.search(&h.admin, "bin").await;
    let admin = h
        .log
        .line_containing("Access: `admin`, Database `other`")
        .await;
    assert!(admin.contains("Admin, no Access rules"), "{admin}");
}

#[tokio::test]
async fn a_user_who_sees_no_database_still_gets_an_access_line() {
    let h = harness().await;
    let nobody = h.create_user("nobody").await;
    h.search(&nobody, "bin").await;
    let line = h.log.line_containing("Access: `nobody`").await;
    assert!(line.contains("no Database visible"), "{line}");
}

#[tokio::test]
async fn a_hit_link_to_a_hidden_database_is_answered_as_one_to_a_database_that_does_not_exist() {
    let h = harness_seeded(|_| seeded_kid()).await;
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kid-pw", "t").await;
    // what the web UI asks for when it follows a Hit link: a search in the
    // link's Database, and the Hit's content
    let search = |database: &'static str| {
        h.send(
            Method::POST,
            "/api/v1/search",
            &kid,
            Some(json!({"query": "^/r/pub/a$", "databases": [database]})),
        )
    };
    let (hidden_status, hidden) = search("other").await;
    let (unknown_status, unknown) = search("nope").await;
    assert_eq!(hidden_status, unknown_status);
    assert_eq!(hidden["code"], "unknown_database");
    assert_eq!(hidden["code"], unknown["code"]);
    let content =
        |database: &str| format!("/api/v1/databases/{database}/content?path=%2Fr%2Fpub%2Fa");
    let (hidden_status, _) = h.send(Method::GET, &content("other"), &kid, None).await;
    let (unknown_status, _) = h.send(Method::GET, &content("nope"), &kid, None).await;
    assert_eq!(hidden_status, unknown_status);
}

#[tokio::test]
async fn a_hit_link_to_a_denied_path_is_answered_as_one_to_a_path_that_is_not_there() {
    let h = harness_seeded(|_| seeded_kid()).await;
    let kid = support::api_token_for(&h.http, &h.base, "kid", "kid-pw", "t").await;
    // /r/pub/secret/s.bin is in the Index but denied to kid; /r/pub/nothere.bin is not
    let search =
        |path: &str| json!({"query": format!("case: regex:\"^{path}$\""), "databases": ["main"]});
    let (denied_status, denied) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &kid,
            Some(search("/r/pub/secret/s\\.bin")),
        )
        .await;
    let (missing_status, missing) = h
        .send(
            Method::POST,
            "/api/v1/search",
            &kid,
            Some(search("/r/pub/nothere\\.bin")),
        )
        .await;
    assert_eq!(denied_status, missing_status);
    assert_eq!(denied["total"], 0);
    assert_eq!(denied["hits"], missing["hits"]);
    let content = |path: &str| format!("/api/v1/databases/main/content?path={path}");
    let (denied_status, denied) = h
        .send(
            Method::GET,
            &content("%2Fr%2Fpub%2Fsecret%2Fs.bin"),
            &kid,
            None,
        )
        .await;
    let (missing_status, missing) = h
        .send(
            Method::GET,
            &content("%2Fr%2Fpub%2Fnothere.bin"),
            &kid,
            None,
        )
        .await;
    assert_eq!(denied_status, missing_status);
    assert_eq!(denied["code"], missing["code"]);
}
