//! Helpers the integration tests share.

use std::time::{Duration, Instant};

/// Polls `cond` every few ms until it holds; fails the test after 10 s.
/// Costs nothing when it passes: it only bounds a failure. For waiting on
/// something that has no event to wait on (another process, the X server).
pub fn until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Signs `user` in against the Server at `base` and mints an API token for
/// them; returns the token's value.
pub fn sign_in_token(base: &str, user: &str, password: &str) -> String {
    let http = reqwest::blocking::Client::new();
    let session = http
        .post(format!("{base}/api/v1/session"))
        .json(&serde_json::json!({"username": user, "password": password}))
        .send()
        .unwrap();
    assert_eq!(session.status(), 200);
    let cookie = session.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let made = http
        .post(format!("{base}/api/v1/tokens"))
        .header("cookie", cookie)
        .header("x-locate64-csrf", "1")
        .json(&serde_json::json!({"name": "t"}))
        .send()
        .unwrap();
    assert_eq!(made.status(), 201);
    made.json::<serde_json::Value>().unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string()
}
