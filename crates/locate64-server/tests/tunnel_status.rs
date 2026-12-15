//! `GET /api/v1/admin/tunnel` (ADR 0018, spec "Status"): what the Tunnel is
//! doing, for the Admin only, never with the token.
use crate::support;

use locate64_server::{
    CloudflareAccessSettings, CloudflaredSettings, ManualClock, Seed, SeedUser, Server,
    ServerOptions, TunnelSettings,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

const TOKEN: &str = "tunnel-token-do-not-leak-7c1e";
const START: u64 = 1_800_000_000;

struct Opts {
    token: Option<&'static str>,
    admin_password: bool,
    access: bool,
    guest: bool,
    public_url: Option<&'static str>,
}

struct H {
    _server: locate64_server::RunningServer,
    http: reqwest::Client,
    base: String,
    admin: String,
    alice: String,
    clock: Arc<ManualClock>,
    log: crate::test_log::LogCapture,
    _state: tempfile::TempDir,
}

async fn start(o: Opts) -> H {
    let log = crate::test_log::LogCapture::install();
    let state = tempfile::tempdir().unwrap();
    let mut options = ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            admin_password: o.admin_password.then(|| "pw".to_string()),
            guest_access: Some(o.guest),
            public_url: o.public_url.map(str::to_string),
            users: vec![SeedUser {
                name: "alice".into(),
                password: Some("alice-pw".into()),
                disabled: None,
                rules: None,
            }],
            ..Seed::default()
        },
    );
    options.tunnel = TunnelSettings {
        token: o.token.map(str::to_string),
        bind: "127.0.0.1:0".parse().unwrap(),
    };
    // a program that cannot start: the Tunnel fails, and the Server serves on
    options.cloudflared = CloudflaredSettings {
        path: "/nonexistent/locate64-no-cloudflared".into(),
        ..Default::default()
    };
    if o.access {
        options.cloudflare_access = Some(CloudflareAccessSettings {
            team: "example.cloudflareaccess.com".into(),
            audience: "aud".into(),
            auto_create: false,
            certs_url: Some("http://127.0.0.1:1/certs".into()),
        });
    }
    let clock = Arc::new(ManualClock::new(START));
    let server = Server::start_with_clock(options, clock.clone())
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let (admin, alice) = if o.admin_password {
        (
            support::api_token_for(&http, &base, "admin", "pw", "t").await,
            support::api_token_for(&http, &base, "alice", "alice-pw", "t").await,
        )
    } else {
        (String::new(), String::new())
    };
    H {
        _server: server,
        http,
        base,
        admin,
        alice,
        clock,
        log,
        _state: state,
    }
}

impl H {
    async fn get(&self, token: Option<&str>) -> (u16, Value) {
        let mut r = self.http.get(format!("{}/api/v1/admin/tunnel", self.base));
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        let r = r.send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
}

fn on() -> Opts {
    Opts {
        token: Some(TOKEN),
        admin_password: true,
        access: false,
        guest: false,
        public_url: None,
    }
}

#[tokio::test]
async fn without_a_token_the_state_is_off_and_nothing_else_is_said() {
    let h = start(Opts {
        token: None,
        ..on()
    })
    .await;
    let (status, body) = h.get(Some(&h.admin)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        serde_json::json!({"state": "off", "error": null, "retry_at": null, "cloudflare_access": false})
    );
}

#[tokio::test]
async fn a_failed_tunnel_names_the_error_and_the_next_try_and_never_the_token() {
    let h = start(Opts {
        access: true,
        ..on()
    })
    .await;
    support::until("a failure", || async {
        h.get(Some(&h.admin)).await.1["state"] == "failed"
    })
    .await;
    let (status, body) = h.get(Some(&h.admin)).await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "failed");
    assert!(
        body["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{body}"
    );
    assert_eq!(body["retry_at"], START + 1);
    assert_eq!(body["cloudflare_access"], true);
    assert!(!body.to_string().contains(TOKEN));
}

#[tokio::test]
async fn cloudflare_access_without_a_tunnel_is_not_on() {
    let h = start(Opts {
        token: None,
        access: true,
        ..on()
    })
    .await;
    assert_eq!(h.get(Some(&h.admin)).await.1["cloudflare_access"], false);
}

#[tokio::test]
async fn other_users_get_403_and_the_guest_and_strangers_401() {
    let h = start(Opts {
        guest: true,
        ..on()
    })
    .await;
    assert_eq!(h.get(Some(&h.alice)).await.0, 403);
    // with Guest access on, a request without credentials is the Guest
    assert_eq!(h.get(None).await.0, 401);
    assert_eq!(h.get(Some("not-a-token")).await.0, 401);
}

#[tokio::test]
async fn a_change_of_state_is_told_to_the_admin_as_a_config_changed_event() {
    let h = start(on()).await;
    let mut stream = h
        .http
        .get(format!("{}/api/v1/events", h.base))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    let mut seen = String::new();
    // the failure may already be in; the next change is the retry's
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    // the clock is manual: moving it past the retry starts a new try, which
    // goes connecting and fails again
    loop {
        h.clock.advance(Duration::from_secs(300));
        let chunk = tokio::time::timeout(Duration::from_millis(300), stream.chunk()).await;
        if let Ok(Ok(Some(c))) = chunk {
            seen.push_str(std::str::from_utf8(&c).unwrap());
        }
        if seen.contains("event: config_changed") && seen.contains("\"part\":\"tunnel\"") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "no event: {seen}");
    }
}

#[tokio::test]
async fn other_users_do_not_get_the_tunnel_event() {
    let h = start(on()).await;
    let mut stream = h
        .http
        .get(format!("{}/api/v1/events", h.base))
        .bearer_auth(&h.alice)
        .send()
        .await
        .unwrap();
    let mut seen = String::new();
    for _ in 0..5 {
        h.clock.advance(Duration::from_secs(300));
        if let Ok(Ok(Some(c))) =
            tokio::time::timeout(Duration::from_millis(300), stream.chunk()).await
        {
            seen.push_str(std::str::from_utf8(&c).unwrap());
        }
    }
    assert!(!seen.contains("tunnel"), "{seen}");
}

fn warned_about_the_public_url(h: &H) -> bool {
    h.log
        .lines()
        .iter()
        .any(|l| l.starts_with("warning:") && l.contains("Tunnel") && l.contains("Public URL"))
}

#[tokio::test]
async fn the_start_up_log_warns_when_the_tunnel_is_on_and_there_is_no_public_url() {
    let h = start(on()).await;
    assert!(warned_about_the_public_url(&h), "{:?}", h.log.lines());
}

#[tokio::test]
async fn the_start_up_log_does_not_warn_with_a_public_url_or_without_a_tunnel() {
    let h = start(Opts {
        public_url: Some("https://files.example.com"),
        ..on()
    })
    .await;
    assert!(!warned_about_the_public_url(&h), "{:?}", h.log.lines());
    let h = start(Opts {
        token: None,
        ..on()
    })
    .await;
    assert!(!warned_about_the_public_url(&h), "{:?}", h.log.lines());
}
