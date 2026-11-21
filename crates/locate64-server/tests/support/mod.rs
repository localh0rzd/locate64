//! Helpers shared by the Server's HTTP tests.
#![allow(dead_code)]
use serde_json::{Value, json};

pub mod oidc_stub;

/// The header a cookie-authenticated unsafe request must carry.
pub const CSRF: &str = "x-locate64-csrf";

/// The `name=value` pair of a response's `Set-Cookie`, to send back.
pub fn cookie_pair(r: &reqwest::Response) -> String {
    r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Signs in as `username` and creates an API token through the cookie
/// session (with the CSRF header); returns the token's value.
pub async fn api_token_for(
    http: &reqwest::Client,
    base: &str,
    username: &str,
    password: &str,
    token_name: &str,
) -> String {
    let r = http
        .post(format!("{base}/api/v1/session"))
        .json(&json!({"username": username, "password": password}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = http
        .post(format!("{base}/api/v1/tokens"))
        .header("cookie", cookie_pair(&r))
        .header(CSRF, "1")
        .json(&json!({"name": token_name}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    r.json::<Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string()
}
