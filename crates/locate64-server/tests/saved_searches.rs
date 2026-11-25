//! Account Saved searches through `/api/v1/saved-searches`: private to each
//! User, name required, Query text and view settings stored as given.
use crate::support;

use locate64_server::{Seed, SeedUser, Server, ServerOptions};
use reqwest::StatusCode;
use serde_json::{Value, json};
use support::{CSRF, cookie_pair};

struct Harness {
    _server: locate64_server::RunningServer,
    _dir: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    admin: String,
    kid: String,
}

async fn harness() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions::new(
        dir.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            users: vec![SeedUser {
                name: "kid".into(),
                password: Some("kidpw".into()),
                disabled: None,
                rules: None,
            }],
            ..Seed::default()
        },
    ))
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let kid = support::api_token_for(&http, &base, "kid", "kidpw", "t").await;
    Harness {
        _server: server,
        _dir: dir,
        http,
        base,
        admin,
        kid,
    }
}

impl Harness {
    fn req(&self, method: reqwest::Method, token: &str, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}/api/v1/saved-searches{path}", self.base))
            .bearer_auth(token)
    }

    async fn create(&self, token: &str, body: Value) -> (StatusCode, Value) {
        let r = self
            .req(reqwest::Method::POST, token, "")
            .json(&body)
            .send()
            .await
            .unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }

    async fn list(&self, token: &str) -> Vec<Value> {
        let r = self
            .req(reqwest::Method::GET, token, "")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }
}

fn sample() -> Value {
    json!({
        "name": "Big logs",
        "query": "ext:log size:>1mb",
        "view_settings": {
            "sort": {"column": "size", "descending": true},
            "columns": ["name", "path", "size"],
            "chips": [{"kind": "ext", "values": ["log"]}],
            "ratio": 0.5,
            "empty": null,
            "flag": false
        }
    })
}

#[tokio::test]
async fn a_saved_search_is_created_read_listed_updated_and_deleted() {
    let h = harness().await;
    let (status, created) = h.create(&h.kid, sample()).await;
    assert_eq!(status, 201);
    let id = created["id"].as_i64().unwrap();
    assert_eq!(created["name"], "Big logs");
    assert_eq!(created["query"], "ext:log size:>1mb");

    let r = h
        .req(reqwest::Method::GET, &h.kid, &format!("/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["id"], id);

    let (_, second) = h
        .create(
            &h.kid,
            json!({"name": "Second", "query": "", "view_settings": {}}),
        )
        .await;
    let listed = h.list(&h.kid).await;
    let ids: Vec<i64> = listed.iter().map(|s| s["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![id, second["id"].as_i64().unwrap()]);

    let r = h
        .req(reqwest::Method::PUT, &h.kid, &format!("/{id}"))
        .json(&json!({"name": " Renamed ", "query": "ext:txt", "view_settings": {"a": 1}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let updated: Value = r.json().await.unwrap();
    assert_eq!(updated["name"], "Renamed");
    assert_eq!(updated["query"], "ext:txt");
    assert_eq!(updated["view_settings"], json!({"a": 1}));
    assert_eq!(h.list(&h.kid).await[0]["name"], "Renamed");

    let r = h
        .req(reqwest::Method::DELETE, &h.kid, &format!("/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    assert_eq!(h.list(&h.kid).await.len(), 1);
    let r = h
        .req(reqwest::Method::GET, &h.kid, &format!("/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn view_settings_round_trip_unchanged() {
    let h = harness().await;
    let body = sample();
    let (_, created) = h.create(&h.kid, body.clone()).await;
    assert_eq!(created["view_settings"], body["view_settings"]);
    let listed = h.list(&h.kid).await;
    assert_eq!(listed[0]["view_settings"], body["view_settings"]);
}

#[tokio::test]
async fn invalid_query_text_is_accepted_and_stored_as_is() {
    let h = harness().await;
    let weird = "  ((ext:  \"unterminated  ";
    let (status, created) = h
        .create(
            &h.kid,
            json!({"name": "x", "query": weird, "view_settings": {}}),
        )
        .await;
    assert_eq!(status, 201);
    assert_eq!(created["query"], weird);
    assert_eq!(h.list(&h.kid).await[0]["query"], weird);
}

#[tokio::test]
async fn the_name_is_required() {
    let h = harness().await;
    for body in [
        json!({"query": "a", "view_settings": {}}),
        json!({"name": "", "query": "a", "view_settings": {}}),
        json!({"name": "   ", "query": "a", "view_settings": {}}),
    ] {
        let (status, error) = h.create(&h.kid, body).await;
        assert_eq!(status, 400);
        assert_eq!(error["code"], "invalid_request");
    }
    let (_, ok) = h
        .create(
            &h.kid,
            json!({"name": "ok", "query": "a", "view_settings": {}}),
        )
        .await;
    let r = h
        .req(
            reqwest::Method::PUT,
            &h.kid,
            &format!("/{}", ok["id"].as_i64().unwrap()),
        )
        .json(&json!({"name": " ", "query": "a", "view_settings": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(h.list(&h.kid).await[0]["name"], "ok");
}

#[tokio::test]
async fn view_settings_must_be_a_json_object() {
    let h = harness().await;
    for bad in [json!([1]), json!("s"), json!(3), json!(null)] {
        let (status, _) = h
            .create(
                &h.kid,
                json!({"name": "n", "query": "q", "view_settings": bad}),
            )
            .await;
        assert_eq!(status, 400, "{bad}");
    }
    // omitted view settings are an empty object
    let (status, created) = h.create(&h.kid, json!({"name": "n", "query": "q"})).await;
    assert_eq!(status, 201);
    assert_eq!(created["view_settings"], json!({}));
}

#[tokio::test]
async fn another_user_including_the_admin_sees_and_changes_nothing_of_them() {
    let h = harness().await;
    let (_, created) = h.create(&h.kid, sample()).await;
    let path = format!("/{}", created["id"].as_i64().unwrap());

    assert!(h.list(&h.admin).await.is_empty());
    for method in [
        reqwest::Method::GET,
        reqwest::Method::PUT,
        reqwest::Method::DELETE,
    ] {
        let r = h
            .req(method, &h.admin, &path)
            .json(&sample())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);
        assert_eq!(r.json::<Value>().await.unwrap()["code"], "not_found");
    }
    // untouched, and the Admin's own are invisible to the kid
    let (_, mine) = h.create(&h.admin, sample()).await;
    assert_eq!(h.list(&h.kid).await.len(), 1);
    assert_eq!(h.list(&h.kid).await[0]["id"], created["id"]);
    assert_eq!(h.list(&h.admin).await[0]["id"], mine["id"]);
    assert_eq!(h.list(&h.kid).await[0]["name"], "Big logs");
}

#[tokio::test]
async fn requests_need_signing_in_and_a_session_cookie_needs_the_csrf_header() {
    let h = harness().await;
    let r = h
        .http
        .get(format!("{}/api/v1/saved-searches", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    let r = h
        .http
        .post(format!("{}/api/v1/session", h.base))
        .json(&json!({"username": "kid", "password": "kidpw"}))
        .send()
        .await
        .unwrap();
    let cookie = cookie_pair(&r);
    let url = format!("{}/api/v1/saved-searches", h.base);
    let r = h
        .http
        .post(&url)
        .header("cookie", &cookie)
        .json(&sample())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let r = h
        .http
        .post(&url)
        .header("cookie", &cookie)
        .header(CSRF, "1")
        .json(&sample())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let r = h
        .http
        .get(&url)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn deleting_a_user_deletes_their_saved_searches() {
    let h = harness().await;
    h.create(&h.kid, sample()).await;
    let r = h
        .http
        .delete(format!("{}/api/v1/users/kid", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    // a new User of the same name starts empty
    let r = h
        .http
        .post(format!("{}/api/v1/users", h.base))
        .bearer_auth(&h.admin)
        .json(&json!({"name": "kid", "password": "kidpw2"}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let token = support::api_token_for(&h.http, &h.base, "kid", "kidpw2", "t").await;
    assert!(h.list(&token).await.is_empty());
}

#[tokio::test]
async fn view_settings_keep_their_exact_text() {
    let h = harness().await;
    let settings = r#"{"z":1,"a":{"y":[1,2],"b":2},"z":3,"big":18446744073709551617,"f":1.50}"#;
    let body = format!(r#"{{"name":"n","query":"q","view_settings":{settings}}}"#);
    let r = h
        .req(reqwest::Method::POST, &h.kid, "")
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let text = r.text().await.unwrap();
    assert!(
        text.contains(&format!(r#""view_settings":{settings}"#)),
        "{text}"
    );
    let r = h
        .req(reqwest::Method::GET, &h.kid, "")
        .send()
        .await
        .unwrap();
    let text = r.text().await.unwrap();
    assert!(
        text.contains(&format!(r#""view_settings":{settings}"#)),
        "{text}"
    );
}

#[tokio::test]
async fn the_query_defaults_to_empty() {
    let h = harness().await;
    let (status, created) = h.create(&h.kid, json!({"name": "n"})).await;
    assert_eq!(status, 201);
    assert_eq!(created["query"], "");
}
