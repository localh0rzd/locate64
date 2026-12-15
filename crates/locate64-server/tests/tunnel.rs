//! The tunnel port (ADR 0018): a second plain-HTTP listener on loopback that
//! serves the same app when `LOCATE64_TUNNEL_TOKEN` is set, and trusts what a
//! Tunnel sends: `CF-Connecting-IP`, and nothing else.
use crate::common;
use crate::support;

use locate64_server::{
    AuditRecord, Effect, HeaderAuth, Permission, Seed, SeedDatabase, SeedRoot, SeedRule, SeedUser,
    Server, ServerOptions, StartError, Tls, TrustedProxies, TunnelSettings,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ADMIN_PASSWORD: &str = "adm1n-p4ssw0rd-xyzzy";
const TOKEN: &str = "tunnel-token-do-not-log-4f9a";

struct Opts {
    token: Option<&'static str>,
    trusted: &'static str,
    header: Option<&'static str>,
    base_path: &'static str,
    tls: Tls,
    /// Every search streams as NDJSON.
    stream: bool,
    /// The shutdown grace.
    grace: Duration,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            token: Some(TOKEN),
            trusted: "127.0.0.0/8",
            header: Some("Remote-User"),
            base_path: "",
            tls: Tls::Off,
            stream: false,
            grace: Duration::from_secs(10),
        }
    }
}

struct Harness {
    server: locate64_server::RunningServer,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    http: reqwest::Client,
    /// The normal port.
    base: String,
    /// The tunnel port, when there is one.
    tunnel: Option<String>,
    admin: String,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
    log: crate::test_log::LogCapture,
}

/// A cloudflared that cannot start, so a real one on PATH never does.
fn no_cloudflared() -> locate64_server::CloudflaredSettings {
    locate64_server::CloudflaredSettings {
        path: "/nonexistent/locate64-no-cloudflared".into(),
        ..Default::default()
    }
}

fn alice() -> SeedUser {
    SeedUser {
        name: "alice".into(),
        password: None,
        disabled: None,
        rules: Some(vec![SeedRule {
            database: "main".into(),
            path: None,
            effect: Effect::Allow,
            permission: Permission::Metadata,
        }]),
    }
}

fn options(
    opts: &Opts,
    state: &std::path::Path,
    index: std::path::PathBuf,
    scan: std::path::PathBuf,
) -> ServerOptions {
    ServerOptions {
        tunnel: TunnelSettings {
            token: opts.token.map(str::to_string),
            bind: "127.0.0.1:0".parse().unwrap(),
        },
        cloudflared: no_cloudflared(),
        shutdown_grace: opts.grace,
        search: locate64_server::SearchSettings {
            stream_threshold: if opts.stream {
                Duration::ZERO
            } else {
                Duration::from_secs(1)
            },
            ..locate64_server::SearchSettings::default()
        },
        tls: opts.tls.clone(),
        base_path: locate64_server::BasePath::parse(opts.base_path).unwrap(),
        trusted_proxies: TrustedProxies::parse(opts.trusted).unwrap(),
        header_auth: HeaderAuth::new(opts.header, false).unwrap(),
        ..ServerOptions::new(
            state.to_path_buf(),
            Seed {
                admin_password: Some(ADMIN_PASSWORD.into()),
                databases: vec![SeedDatabase {
                    name: "main".into(),
                    index_source: Some(index),
                    roots: vec![SeedRoot {
                        scan_path: scan,
                        published_path: "/r".into(),
                        exclude: vec![],
                        global_exclude: true,
                    }],
                    ..SeedDatabase::default()
                }],
                users: vec![alice()],
                ..Seed::default()
            },
        )
    }
}

async fn harness(opts: Opts) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    std::fs::write(scan.join("hello.txt"), b"hello world").unwrap();
    let index = fixtures.path().join("main.l64");
    std::fs::write(
        &index,
        common::bytes_of(
            vec![common::dir("/r", 1), common::file("/r/hello.txt", 11, 1)],
            None,
        ),
    )
    .unwrap();
    let audit = Arc::new(Mutex::new(Vec::new()));
    let sink = audit.clone();
    let log = crate::test_log::LogCapture::install();
    let mut o = options(&opts, state.path(), index, scan);
    o.audit = Some(Arc::new(move |r: &AuditRecord| {
        sink.lock().unwrap().push(r.clone())
    }));
    let server = Server::start(o).await.unwrap();
    let tokens = support::api_tokens_without_sign_in(state.path(), &[]);
    let scheme = if matches!(opts.tls, Tls::Off) {
        "http"
    } else {
        "https"
    };
    let base = format!("{scheme}://{}{}", server.addr(), opts.base_path);
    let tunnel = server
        .tunnel_addr()
        .map(|a| format!("http://{a}{}", opts.base_path));
    Harness {
        server,
        _dirs: (fixtures, state),
        http: reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap(),
        base,
        tunnel,
        admin: tokens.admin,
        audit,
        log,
    }
}

impl Harness {
    fn tunnel(&self) -> &str {
        self.tunnel.as_deref().expect("a tunnel port")
    }

    fn sign_ins(&self) -> Vec<AuditRecord> {
        self.audit
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.action == "sign_in")
            .cloned()
            .collect()
    }

    async fn bad_sign_in(&self, base: &str, name: &str, cf: &[&str]) -> u16 {
        let mut r = self
            .http
            .post(format!("{base}/api/v1/session"))
            .json(&json!({"username": name, "password": "wrong"}));
        for v in cf {
            r = r.header("cf-connecting-ip", *v);
        }
        r.send().await.unwrap().status().as_u16()
    }
}

#[tokio::test]
async fn without_a_token_there_is_no_tunnel_port() {
    let h = harness(Opts {
        token: None,
        ..Opts::default()
    })
    .await;
    assert!(h.tunnel.is_none());
}

#[tokio::test]
async fn an_empty_token_counts_as_unset() {
    let h = harness(Opts {
        token: Some(""),
        ..Opts::default()
    })
    .await;
    assert!(h.tunnel.is_none());
}

#[tokio::test]
async fn with_a_token_the_tunnel_port_serves_the_api_under_the_base_path() {
    let h = harness(Opts {
        base_path: "/files",
        ..Opts::default()
    })
    .await;
    let r = h
        .http
        .get(format!("{}/healthz", h.tunnel()))
        .send()
        .await
        .unwrap();
    assert_eq!(r.text().await.unwrap(), "ok");
    let r = h
        .http
        .get(format!("{}/api/v1/user", h.tunnel()))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    // the base path is the same on both ports
    let root = h.tunnel().trim_end_matches("/files");
    let r = h.http.get(format!("{root}/healthz")).send().await.unwrap();
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn the_normal_port_keeps_its_tls() {
    let h = harness(Opts {
        tls: Tls::SelfSigned,
        ..Opts::default()
    })
    .await;
    let r = h
        .http
        .get(format!("{}/healthz", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let plain = h.base.replacen("https", "http", 1);
    assert!(h.http.get(format!("{plain}/healthz")).send().await.is_err());
    let r = h
        .http
        .get(format!("{}/healthz", h.tunnel()))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn ndjson_and_event_streams_work_on_the_tunnel_port() {
    let h = harness(Opts {
        stream: true,
        ..Opts::default()
    })
    .await;
    let r = h
        .http
        .post(format!("{}/api/v1/search", h.tunnel()))
        .bearer_auth(&h.admin)
        .json(&json!({"query": "hello", "databases": ["main"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "application/x-ndjson");
    let body = r.text().await.unwrap();
    assert!(body.contains("/r/hello.txt"), "{body}");
    let r = h
        .http
        .get(format!("{}/api/v1/events", h.tunnel()))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "text/event-stream");
}

#[tokio::test]
async fn a_tunnel_bind_that_is_not_loopback_is_a_start_error_naming_the_setting() {
    let state = tempfile::tempdir().unwrap();
    let mut o = ServerOptions::new(state.path().to_path_buf(), Seed::default());
    o.tunnel = TunnelSettings {
        token: Some(TOKEN.into()),
        bind: "0.0.0.0:0".parse().unwrap(),
    };
    let Err(StartError::Seed { entity, .. }) = Server::start(o).await else {
        panic!("expected a start error");
    };
    assert!(entity.contains("tunnel_bind"), "{entity}");
}

#[tokio::test]
async fn a_taken_tunnel_port_is_logged_and_the_server_keeps_running() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let state = tempfile::tempdir().unwrap();
    let log = crate::test_log::LogCapture::install();
    let mut o = ServerOptions::new(state.path().to_path_buf(), Seed::default());
    o.tunnel = TunnelSettings {
        token: Some(TOKEN.into()),
        bind: taken.local_addr().unwrap(),
    };
    o.cloudflared = no_cloudflared();
    let server = Server::start(o).await.unwrap();
    assert!(server.tunnel_addr().is_none());
    let line = log
        .line_containing("cannot listen on the tunnel port")
        .await;
    assert!(
        line.contains(&taken.local_addr().unwrap().to_string()),
        "{line}"
    );
    let r = reqwest::get(format!("http://{}/healthz", server.addr()))
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn the_tunnel_port_keys_rate_limits_and_audit_on_cf_connecting_ip() {
    let h = harness(Opts::default()).await;
    // ten failures from one visitor fill that visitor's budget, not cloudflared's
    for i in 0..10 {
        let name = format!("ghost{i}");
        assert_eq!(
            h.bad_sign_in(h.tunnel(), &name, &["203.0.113.7"]).await,
            401
        );
    }
    assert_eq!(
        h.bad_sign_in(h.tunnel(), "ghost10", &["203.0.113.7"]).await,
        429
    );
    assert_eq!(
        h.bad_sign_in(h.tunnel(), "ghost11", &["203.0.113.8"]).await,
        401
    );
    let ips: Vec<_> = h
        .sign_ins()
        .iter()
        .filter_map(|r| r.client_ip.clone())
        .collect();
    assert_eq!(ips.first().map(String::as_str), Some("203.0.113.7"));
    assert_eq!(ips.last().map(String::as_str), Some("203.0.113.8"));
}

#[tokio::test]
async fn several_or_bad_cf_connecting_ip_values_fall_back_to_the_peer() {
    let h = harness(Opts::default()).await;
    for cf in [
        vec!["203.0.113.7", "203.0.113.8"],
        vec!["203.0.113.7, 203.0.113.8"],
        vec!["not-an-address"],
        vec![],
    ] {
        h.bad_sign_in(h.tunnel(), "ghost", &cf).await;
    }
    let ips: Vec<_> = h
        .sign_ins()
        .iter()
        .filter_map(|r| r.client_ip.clone())
        .collect();
    assert_eq!(ips, ["127.0.0.1"; 4]);
}

#[tokio::test]
async fn x_forwarded_for_is_ignored_on_the_tunnel_port_even_from_a_trusted_proxy() {
    let h = harness(Opts::default()).await;
    let r = h
        .http
        .post(format!("{}/api/v1/session", h.tunnel()))
        .header("x-forwarded-for", "198.51.100.4")
        .header("cf-connecting-ip", "203.0.113.9")
        .json(&json!({"username": "ghost", "password": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = h
        .http
        .post(format!("{}/api/v1/session", h.tunnel()))
        .header("x-forwarded-for", "198.51.100.4")
        .json(&json!({"username": "ghost", "password": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let ips: Vec<_> = h
        .sign_ins()
        .iter()
        .filter_map(|r| r.client_ip.clone())
        .collect();
    assert_eq!(ips, ["203.0.113.9", "127.0.0.1"]);
}

#[tokio::test]
async fn the_normal_port_ignores_cf_connecting_ip() {
    let h = harness(Opts::default()).await;
    h.bad_sign_in(&h.base, "ghost", &["203.0.113.7"]).await;
    let ips: Vec<_> = h
        .sign_ins()
        .iter()
        .filter_map(|r| r.client_ip.clone())
        .collect();
    assert_eq!(ips, ["127.0.0.1"]);
}

#[tokio::test]
async fn the_trusted_auth_header_is_ignored_on_the_tunnel_port_only() {
    let h = harness(Opts::default()).await;
    let normal = h
        .http
        .get(format!("{}/api/v1/user", h.base))
        .header("remote-user", "alice")
        .send()
        .await
        .unwrap();
    assert_eq!(normal.status(), 200, "the header works on the normal port");
    let tunnel = h
        .http
        .get(format!("{}/api/v1/user", h.tunnel()))
        .header("remote-user", "alice")
        .send()
        .await
        .unwrap();
    assert_eq!(tunnel.status(), 401);
}

#[tokio::test]
async fn cookies_set_on_the_tunnel_port_are_secure() {
    let h = harness(Opts::default()).await;
    let sign_in = |base: String| {
        let http = h.http.clone();
        async move {
            http.post(format!("{base}/api/v1/session"))
                .json(&json!({"username": "admin", "password": ADMIN_PASSWORD}))
                .send()
                .await
                .unwrap()
        }
    };
    let r = sign_in(h.tunnel().to_string()).await;
    assert_eq!(r.status(), 200);
    assert!(
        r.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .contains("; Secure"),
        "{:?}",
        r.headers()["set-cookie"]
    );
    let r = sign_in(h.base.clone()).await;
    assert!(
        !r.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .contains("Secure")
    );
}

#[tokio::test]
async fn responses_with_names_hits_or_file_bytes_are_not_stored_by_a_shared_cache() {
    let h = harness(Opts {
        stream: true,
        ..Opts::default()
    })
    .await;
    let get = |path: &str| {
        h.http
            .get(format!("{}{path}", h.tunnel()))
            .bearer_auth(&h.admin)
            .send()
    };
    let mut responses = vec![
        (
            "content",
            get("/api/v1/databases/main/content?path=/r/hello.txt")
                .await
                .unwrap(),
        ),
        (
            "preview",
            get("/api/v1/databases/main/preview?path=/r/hello.txt")
                .await
                .unwrap(),
        ),
        (
            "thumbnail",
            get("/api/v1/databases/main/thumbnail?path=/r/hello.txt")
                .await
                .unwrap(),
        ),
        ("browse", get("/api/v1/admin/browse").await.unwrap()),
        (
            "export",
            get("/api/v1/databases/main/export").await.unwrap(),
        ),
        ("events", get("/api/v1/events").await.unwrap()),
        ("databases", get("/api/v1/databases").await.unwrap()),
        (
            "saved searches",
            get("/api/v1/saved-searches").await.unwrap(),
        ),
    ];
    for (what, body) in [
        (
            "ndjson search",
            json!({"query": "hello", "databases": ["main"]}),
        ),
        (
            "json search",
            json!({"query": "hello", "databases": ["main"], "stream": false}),
        ),
    ] {
        let r = h
            .http
            .post(format!("{}/api/v1/search", h.tunnel()))
            .bearer_auth(&h.admin)
            .json(&body)
            .send()
            .await
            .unwrap();
        if what == "json search" {
            let id = r.json::<Value>().await.unwrap()["result_id"]
                .as_str()
                .expect("a result id")
                .to_string();
            responses.push((what, get(&format!("/api/v1/search/{id}")).await.unwrap()));
            responses.push((
                "search page",
                get(&format!("/api/v1/search/{id}?offset=0")).await.unwrap(),
            ));
        } else {
            responses.push((what, r));
        }
    }
    for (what, r) in responses {
        assert!(r.status().as_u16() < 500, "{what}: {}", r.status());
        let cc = r
            .headers()
            .get_all("cache-control")
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(
            cc.contains("private") || cc.contains("no-store"),
            "{what} ({}): cache-control is `{cc}`",
            r.status()
        );
    }
}

#[tokio::test]
async fn the_token_is_in_no_log_line_and_the_summary_says_set_or_unset() {
    let h = harness(Opts::default()).await;
    // exercise some traffic first
    h.http
        .get(format!("{}/healthz", h.tunnel()))
        .send()
        .await
        .unwrap();
    let lines = h.log.lines();
    assert!(lines.iter().all(|l| !l.contains(TOKEN)), "{lines:?}");
    assert!(
        lines.iter().any(|l| l.starts_with("Tunnel: token set")),
        "{lines:?}"
    );
    let h = harness(Opts {
        token: None,
        ..Opts::default()
    })
    .await;
    assert!(
        h.log
            .lines()
            .iter()
            .any(|l| l.starts_with("Tunnel: token unset")),
        "{:?}",
        h.log.lines()
    );
}

#[tokio::test]
async fn both_listeners_stop_within_the_shutdown_grace() {
    let h = harness(Opts::default()).await;
    let (normal, tunnel) = (h.server.addr(), h.tunnel().to_string());
    // a request that is still open holds each listener's connection
    let open = h
        .http
        .get(format!("{tunnel}/api/v1/events"))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), h.server.shutdown())
        .await
        .expect("shutdown returned");
    drop(open);
    assert!(tokio::net::TcpStream::connect(normal).await.is_err());
    let tunnel_addr = tunnel.trim_start_matches("http://");
    assert!(tokio::net::TcpStream::connect(tunnel_addr).await.is_err());
}

#[tokio::test]
async fn a_connection_on_the_tunnel_port_is_dropped_when_the_grace_runs_out() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = harness(Opts {
        grace: Duration::from_millis(300),
        ..Opts::default()
    })
    .await;
    let mut open = tokio::net::TcpStream::connect(h.tunnel().trim_start_matches("http://"))
        .await
        .unwrap();
    // a request whose body never ends keeps the connection busy
    let head = format!(
        "POST /api/v1/search HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: 1000\r\n\r\n{{\"",
        h.admin
    );
    open.write_all(head.as_bytes()).await.unwrap();
    // the server has the request and waits for the rest of it
    let mut buf = Vec::new();
    let early = tokio::time::timeout(Duration::from_millis(200), open.read_buf(&mut buf)).await;
    assert!(early.is_err(), "answered early: {buf:?}");
    tokio::time::timeout(Duration::from_secs(20), h.server.shutdown())
        .await
        .expect("shutdown returned");

    let read = tokio::time::timeout(Duration::from_secs(5), open.read_to_end(&mut buf)).await;
    assert!(read.is_ok(), "the connection was left open past the grace");
}

fn resolve(seed: Option<&str>, vars: &[(&str, &str)]) -> Result<ServerOptions, StartError> {
    let vars: Vec<(String, String)> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    ServerOptions::resolve(seed, &move |k| {
        vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    })
}

#[test]
fn the_tunnel_settings_come_from_variables_or_seed_keys() {
    let o = resolve(None, &[]).unwrap();
    assert!(!o.tunnel.enabled());
    assert_eq!(o.tunnel.bind.to_string(), "127.0.0.1:26465");

    let o = resolve(
        Some("tunnel_token = \"from-file\"\ntunnel_bind = \"[::1]:9000\"\n"),
        &[],
    )
    .unwrap();
    assert!(o.tunnel.enabled());
    assert_eq!(o.tunnel.bind.to_string(), "[::1]:9000");

    let o = resolve(
        Some("tunnel_token = \"from-file\"\n"),
        &[
            ("LOCATE64_TUNNEL_TOKEN", "from-env"),
            ("LOCATE64_TUNNEL_BIND", "127.0.0.1:9001"),
        ],
    )
    .unwrap();
    assert_eq!(o.tunnel.token.as_deref(), Some("from-env"));
    assert_eq!(o.tunnel.bind.to_string(), "127.0.0.1:9001");

    // an empty variable is unset, so is an empty file value
    let o = resolve(
        Some("tunnel_token = \"\"\n"),
        &[("LOCATE64_TUNNEL_TOKEN", "")],
    )
    .unwrap();
    assert!(!o.tunnel.enabled());
}

#[test]
fn a_non_loopback_tunnel_bind_is_refused_naming_the_setting() {
    for (seed, vars, name) in [
        (
            None,
            vec![("LOCATE64_TUNNEL_BIND", "0.0.0.0:26465")],
            "LOCATE64_TUNNEL_BIND",
        ),
        (
            Some("tunnel_bind = \"192.168.1.5:26465\"\n"),
            vec![],
            "tunnel_bind",
        ),
    ] {
        let Err(e) = resolve(seed, &vars) else {
            panic!("expected an error");
        };
        assert!(e.to_string().contains(name), "{e}");
    }
}

#[test]
fn the_token_does_not_show_in_the_debug_output_of_the_settings() {
    let o = resolve(None, &[("LOCATE64_TUNNEL_TOKEN", TOKEN)]).unwrap();
    assert!(!format!("{:?}", o.tunnel).contains(TOKEN));
}

#[tokio::test]
async fn a_cf_connecting_ip_naming_a_trusted_proxy_gains_no_proxy_trust() {
    // 203.0.113.0/24 is a trusted proxy here, and the visitor claims to be in it
    let h = harness(Opts {
        trusted: "127.0.0.0/8,203.0.113.0/24",
        ..Opts::default()
    })
    .await;
    let r = h
        .http
        .get(format!("{}/api/v1/user", h.tunnel()))
        .header("cf-connecting-ip", "203.0.113.5")
        .header("remote-user", "alice")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // nor does the claim let X-Forwarded-For name the client
    let r = h
        .http
        .post(format!("{}/api/v1/session", h.tunnel()))
        .header("cf-connecting-ip", "203.0.113.5")
        .header("x-forwarded-for", "198.51.100.4")
        .json(&json!({"username": "ghost", "password": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let last = h.sign_ins().pop().unwrap();
    assert_eq!(last.client_ip.as_deref(), Some("203.0.113.5"));
}

#[tokio::test]
async fn the_summary_names_where_the_tunnel_settings_came_from() {
    let state = tempfile::tempdir().unwrap();
    let log = crate::test_log::LogCapture::install();
    let env = |k: &str| match k {
        "LOCATE64_DATA_DIR" => Some(state.path().display().to_string()),
        "LOCATE64_BIND" => Some("127.0.0.1:0".to_string()),
        "LOCATE64_TLS" => Some("off".to_string()),
        "LOCATE64_TUNNEL_TOKEN" => Some(TOKEN.to_string()),
        "LOCATE64_TUNNEL_BIND" => Some("127.0.0.1:0".to_string()),
        _ => None,
    };
    let server = Server::start(ServerOptions::resolve(None, &env).unwrap())
        .await
        .unwrap();
    let line = log.line_containing("Tunnel: token set").await;
    assert_eq!(
        line,
        "Tunnel: token set (from LOCATE64_TUNNEL_TOKEN), tunnel port 127.0.0.1:0 (from LOCATE64_TUNNEL_BIND)"
    );
    server.shutdown().await;
}
