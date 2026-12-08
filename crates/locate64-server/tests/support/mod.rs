//! Helpers shared by the Server's HTTP tests.
#![allow(dead_code)]
use serde_json::{Value, json};

pub mod oidc_stub;

use std::sync::{Arc, Condvar, Mutex};

/// Polls `cond` every few ms until it holds; fails the test after 10 s.
/// Costs nothing when it passes: it only bounds a failure. For waiting on
/// something that has no event to wait on (a file, another process, a state
/// the Server only shows over HTTP).
pub async fn until<F, Fut>(what: &str, mut cond: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while !cond().await {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
}

/// An audit sink that keeps what it is given, for `ServerOptions::audit`.
pub fn audit_capture() -> (
    std::sync::Arc<std::sync::Mutex<Vec<locate64_server::AuditRecord>>>,
    locate64_server::AuditSink,
) {
    let records = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = records.clone();
    (
        records,
        std::sync::Arc::new(move |r: &locate64_server::AuditRecord| {
            sink.lock().unwrap().push(r.clone())
        }),
    )
}

/// Asserts the two headers every content, preview and thumbnail response
/// carries.
pub fn assert_safe_headers(r: &reqwest::Response, what: &str) {
    assert_eq!(r.headers()["x-content-type-options"], "nosniff", "{what}");
    assert_eq!(
        r.headers()["content-security-policy"],
        "sandbox; default-src 'none'",
        "{what}"
    );
}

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

/// API tokens of a started Server's Users, minted without signing in.
pub struct ApiTokens<const N: usize> {
    /// The Admin's token.
    pub admin: String,
    /// One per User of the seed, in the seed's order.
    pub users: [String; N],
}

/// Gives the Admin and each of `users` an API token by writing its hash into
/// the store, so no password is hashed or verified (Argon2 at the shipped cost
/// is the bulk of a harness's CPU). Call it after `Server::start` on
/// `state_dir` (the seed has created the Users by then), and seed the Users
/// with `password: None`: the Admin then has no password either, which
/// the tests that use this never need. With no Admin password the Server logs
/// a one-time setup token and stays in first-run state (setup pending). The
/// token values are fixed, derived from the name.
pub fn api_tokens_without_sign_in<const N: usize>(
    state_dir: &std::path::Path,
    users: &[locate64_server::SeedUser; N],
) -> ApiTokens<N> {
    use sha2::{Digest, Sha256};
    let conn = rusqlite::Connection::open(state_dir.join("state.sqlite3")).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    // as `Store::open` does, so a misspelled User name fails at the insert
    conn.pragma_update(None, "foreign_keys", true).unwrap();
    let mint = |name: &str| {
        let token = format!("test-token-of-{name}");
        // hex SHA-256, must match `store::hash_secret`
        let hash: String = Sha256::digest(token.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        conn.execute(
            "INSERT INTO api_tokens (username, name, hash, created) VALUES (?1, 't', ?2, 0)",
            rusqlite::params![name, hash],
        )
        .unwrap();
        token
    };
    ApiTokens {
        admin: mint("admin"),
        users: std::array::from_fn(|i| mint(&users[i].name)),
    }
}

/// Lets a test hold Updates (or any hook called with a Database's name) at
/// the point where they run, and
/// release them one by one. Dropping it lets every Update through, so a test
/// that fails while holding Updates does not hang the binary.
pub struct Gate {
    shared: Arc<GateShared>,
}

#[derive(Default)]
pub struct GateShared {
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Default)]
pub struct GateState {
    /// How many Updates may pass; `None` lets every one through.
    permits: Option<usize>,
    entered: Vec<String>,
}

impl GateShared {
    fn state(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Gate {
    pub fn closed() -> Gate {
        let g = GateShared::default();
        g.state().permits = Some(0);
        Gate {
            shared: Arc::new(g),
        }
    }

    /// The hook to give the Server.
    pub fn hook(&self) -> Arc<dyn Fn(&str) + Send + Sync> {
        let gate = self.shared.clone();
        Arc::new(move |database: &str| {
            let mut s = gate.state();
            s.entered.push(database.to_string());
            gate.changed.notify_all();
            loop {
                match s.permits {
                    None => return,
                    Some(n) if n > 0 => {
                        s.permits = Some(n - 1);
                        return;
                    }
                    Some(_) => s = gate.changed.wait(s).unwrap_or_else(|e| e.into_inner()),
                }
            }
        })
    }

    pub fn allow(&self, n: usize) {
        let mut s = self.shared.state();
        s.permits = Some(s.permits.unwrap_or(0) + n);
        self.shared.changed.notify_all();
    }

    /// Lets every held and every later call through.
    pub fn open(&self) {
        self.shared.state().permits = None;
        self.shared.changed.notify_all();
    }

    /// Waits until `n` calls are held at the gate.
    pub async fn wait_entered(&self, n: usize) {
        until("calls reached the gate", || {
            std::future::ready(self.entered().len() >= n)
        })
        .await;
    }

    pub fn entered(&self) -> Vec<String> {
        self.shared.state().entered.clone()
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.shared.state().permits = None;
        self.shared.changed.notify_all();
    }
}

/// The browse endpoint's URL for a filesystem path.
pub fn browse_url(path: &std::path::Path) -> String {
    let query: String =
        url::form_urlencoded::byte_serialize(path.to_str().unwrap().as_bytes()).collect();
    format!("/api/v1/admin/browse?path={query}")
}
