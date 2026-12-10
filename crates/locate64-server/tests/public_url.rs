//! The Public URL (ADR 0017): one Server-wide address, set by the Admin or
//! the seed, read by clients from `GET /api/v1/version`.
use crate::support;

use locate64_server::{Seed, Server, ServerOptions};
use serde_json::{Value, json};

struct Harness {
    server: locate64_server::RunningServer,
    http: reqwest::Client,
    admin: String,
    _state: tempfile::TempDir,
}

async fn start(public_url: Option<&str>) -> Harness {
    let state = tempfile::tempdir().unwrap();
    let server = Server::start(ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            public_url: public_url.map(str::to_string),
            ..Seed::default()
        },
    ))
    .await
    .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let admin = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    Harness {
        server,
        http,
        admin,
        _state: state,
    }
}

impl Harness {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.server.addr())
    }

    async fn version(&self) -> Value {
        self.http
            .get(self.url("/api/v1/version"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn put(&self, value: Value) -> (u16, Value) {
        let r = self
            .http
            .put(self.url("/api/v1/admin/settings/public-url"))
            .bearer_auth(&self.admin)
            .json(&json!({ "public_url": value }))
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn the_version_says_null_until_a_public_url_is_set() {
    let h = start(None).await;
    assert_eq!(h.version().await["public_url"], Value::Null);
}

#[tokio::test]
async fn the_admin_sets_and_clears_it_and_the_version_follows() {
    let h = start(None).await;
    let (status, body) = h.put(json!("https://example.com/files/")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["public_url"], "https://example.com/files");
    assert_eq!(body["warning"], Value::Null);
    assert_eq!(body["locked"], false);
    assert_eq!(h.version().await["public_url"], "https://example.com/files");

    let got: Value = h
        .http
        .get(h.url("/api/v1/admin/settings/public-url"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got["public_url"], "https://example.com/files");

    // empty (or blank) clears it
    let (status, body) = h.put(json!("  ")).await;
    assert_eq!((status, &body["public_url"]), (200, &Value::Null));
    assert_eq!(h.version().await["public_url"], Value::Null);
}

#[tokio::test]
async fn an_unusable_address_is_refused_with_the_reason() {
    let h = start(None).await;
    for (text, reason) in [
        ("example.com", "not_a_url"),
        ("ftp://example.com/", "scheme"),
        ("https://example.com/?a=1", "query_or_fragment"),
        ("https://example.com/#top", "query_or_fragment"),
    ] {
        let (status, body) = h.put(json!(text)).await;
        assert_eq!(status, 400, "{text}");
        assert_eq!(body["code"], "invalid_public_url", "{text}");
        assert_eq!(body["args"]["reason"], reason, "{text}");
    }
    assert_eq!(h.version().await["public_url"], Value::Null);
}

#[tokio::test]
async fn http_is_accepted_with_a_warning() {
    let h = start(None).await;
    let (status, body) = h.put(json!("http://nas.lan:26464")).await;
    assert_eq!(status, 200);
    assert_eq!(body["public_url"], "http://nas.lan:26464");
    assert_eq!(body["warning"], "http");
}

#[tokio::test]
async fn a_seeded_public_url_is_served_and_locks_the_setting() {
    let h = start(Some("https://example.com/files/")).await;
    assert_eq!(h.version().await["public_url"], "https://example.com/files");
    let (status, body) = h.put(json!("https://other.test")).await;
    assert_eq!((status, &body["code"]), (409, &json!("locked")));
    assert_eq!(h.version().await["public_url"], "https://example.com/files");
}

#[tokio::test]
async fn only_the_admin_reads_or_sets_it() {
    let h = start(None).await;
    let r = h
        .http
        .put(h.url("/api/v1/admin/settings/public-url"))
        .json(&json!({"public_url": "https://x.test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_sign_in_link_is_complete_on_the_public_url_when_one_is_set() {
    let h = start(None).await;
    h.http
        .post(h.url("/api/v1/users"))
        .bearer_auth(&h.admin)
        .json(&json!({"name": "kid", "password": "kidpw"}))
        .send()
        .await
        .unwrap();
    let link = |h: &Harness| {
        let r = h
            .http
            .post(h.url("/api/v1/users/kid/sign-in-link"))
            .bearer_auth(&h.admin)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let without = link(&h).await;
    assert_eq!(without["url"], Value::Null);
    let path = without["path"].as_str().unwrap();
    assert!(path.starts_with("/api/v1/sign-in/"), "{path}");

    h.put(json!("https://example.com/files")).await;
    let with = link(&h).await;
    let url = with["url"].as_str().unwrap();
    assert!(
        url.starts_with("https://example.com/files/api/v1/sign-in/"),
        "{url}"
    );
}

fn resolve(
    file: Option<&str>,
    vars: &[(&str, &str)],
) -> Result<ServerOptions, locate64_server::StartError> {
    let vars: std::collections::HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    ServerOptions::resolve(file, &|k| vars.get(k).cloned())
}

const OIDC: &str = "oidc_issuer = \"https://idp.example.test\"\noidc_client_id = \"c\"\n";

#[test]
fn the_seed_key_and_the_variable_set_the_public_url() {
    let o = resolve(Some("public_url = \"https://a.test/x/\"\n"), &[]).unwrap();
    assert_eq!(o.seed.public_url.as_deref(), Some("https://a.test/x"));
    let o = resolve(None, &[("LOCATE64_PUBLIC_URL", "https://b.test")]).unwrap();
    assert_eq!(o.seed.public_url.as_deref(), Some("https://b.test"));
    assert_eq!(resolve(None, &[]).unwrap().seed.public_url, None);
}

#[test]
fn a_bad_seed_public_url_names_the_key() {
    let Err(e) = resolve(Some("public_url = \"ftp://a.test\"\n"), &[]) else {
        panic!("a bad Public URL was accepted");
    };
    assert!(e.to_string().contains("public_url"), "{e}");
}

#[test]
fn the_old_external_url_is_an_alias_with_the_base_path_appended() {
    let file = format!("{OIDC}oidc_external_url = \"https://files.test/\"\nbase_path = \"/l64\"\n");
    let o = resolve(Some(&file), &[]).unwrap();
    assert_eq!(o.seed.public_url.as_deref(), Some("https://files.test/l64"));
}

#[test]
fn with_both_set_the_public_url_wins_and_the_alias_is_ignored() {
    let file = format!(
        "{OIDC}oidc_external_url = \"https://old.test\"\npublic_url = \"https://new.test/p\"\nbase_path = \"/l64\"\n"
    );
    let o = resolve(Some(&file), &[]).unwrap();
    assert_eq!(o.seed.public_url.as_deref(), Some("https://new.test/p"));
}

#[test]
fn oidc_needs_no_address_when_a_public_url_is_seeded() {
    let file = format!("{OIDC}public_url = \"https://new.test/p\"\n");
    assert!(resolve(Some(&file), &[]).unwrap().oidc.is_some());
}
