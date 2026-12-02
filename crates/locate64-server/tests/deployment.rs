//! Deployment behaviour: TLS (configured and self-signed), plain HTTP, the
//! base path, HTTP/2 and graceful shutdown, through real connections.
use crate::common;

use crate::support;

use locate64_server::{
    BasePath, SearchHook, SearchSettings, Seed, SeedDatabase, SeedRoot, Server, ServerOptions, Tls,
    UpdateSettings,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Log lines of a Server.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>, Arc<tokio::sync::Notify>);

impl Log {
    fn sink(&self) -> locate64_server::LogSink {
        let (lines, logged) = (self.0.clone(), self.1.clone());
        Arc::new(move |l: &str| {
            lines.lock().unwrap().push(l.to_string());
            logged.notify_waiters();
        })
    }

    /// Waits for a line that contains `text`, and returns it.
    async fn line_containing(&self, text: &str) -> String {
        let wait = async {
            loop {
                let logged = self.1.notified();
                if let Some(l) = self.lines().into_iter().find(|l| l.contains(text)) {
                    return l;
                }
                logged.await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .unwrap_or_else(|_| panic!("no log line with `{text}`; got {:?}", self.lines()))
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// The fingerprint the Server logged.
    fn fingerprint(&self) -> String {
        const PREFIX: &str = "TLS certificate SHA-256 fingerprint: ";
        self.lines()
            .iter()
            .find_map(|l| l.strip_prefix(PREFIX).map(str::to_string))
            .expect("a fingerprint line was logged")
    }
}

fn fixture_index(dir: &Path) -> PathBuf {
    let path = dir.join("main.l64");
    std::fs::write(
        &path,
        common::bytes_of(
            vec![common::dir("/r", 1), common::file("/r/old.bin", 1, 2)],
            None,
        ),
    )
    .unwrap();
    path
}

fn seed(dir: &Path) -> Seed {
    Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(fixture_index(dir)),
            ..SeedDatabase::default()
        }],
        ..Seed::default()
    }
}

fn options(state: &Path, fixtures: &Path, log: &Log) -> ServerOptions {
    ServerOptions {
        log: Some(log.sink()),
        ..ServerOptions::new(state.to_path_buf(), seed(fixtures))
    }
}

/// A certificate for `localhost`, written as files; returns (cert PEM, paths).
fn write_cert(dir: &Path) -> (String, PathBuf, PathBuf) {
    let key = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let cert_pem = key.cert.pem();
    let cert = dir.join("cert.pem");
    let keyf = dir.join("key.pem");
    std::fs::write(&cert, &cert_pem).unwrap();
    std::fs::write(&keyf, key.signing_key.serialize_pem()).unwrap();
    (cert_pem, cert, keyf)
}

fn fingerprint_of(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

async fn sign_in(http: &reqwest::Client, base: &str) -> reqwest::Response {
    http.post(format!("{base}/api/v1/session"))
        .json(&json!({"username": "admin", "password": "pw"}))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn plain_http_serves_and_its_session_cookie_is_not_secure() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let server = Server::start(options(state.path(), fixtures.path(), &Log::default()))
        .await
        .unwrap();
    let base = format!("http://{}", server.addr());
    let http = reqwest::Client::new();
    assert_eq!(
        http.get(format!("{base}/healthz"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let r = sign_in(&http, &base).await;
    assert_eq!(r.status(), 200);
    let cookie = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(!cookie.contains("Secure"), "{cookie}");
}

#[tokio::test]
async fn with_a_base_path_every_route_works_under_it_and_not_at_the_root() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let server = Server::start(ServerOptions {
        base_path: BasePath::parse("/locate64").unwrap(),
        ..options(state.path(), fixtures.path(), &Log::default())
    })
    .await
    .unwrap();
    let root = format!("http://{}", server.addr());
    let base = format!("{root}/locate64");
    let http = reqwest::Client::new();
    for path in ["/healthz", "/api/v1/version"] {
        let r = http.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(r.status(), 200, "{path}");
        let r = http.get(format!("{root}{path}")).send().await.unwrap();
        assert_eq!(r.status(), 404, "{path} at the root");
    }
    let r = sign_in(&http, &base).await;
    assert_eq!(r.status(), 200);
    let cookie = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie.contains("Path=/locate64;"), "{cookie}");
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let r = http
        .post(format!("{base}/api/v1/search"))
        .bearer_auth(&token)
        .json(&json!({"query": "old", "stream": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["total"], 1);
    assert_eq!(sign_in(&http, &root).await.status(), 404);
}

#[tokio::test]
async fn server_info_names_the_host_over_http2_where_there_is_no_host_header() {
    let (state, fixtures, certs) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (cert_pem, cert, key) = write_cert(certs.path());
    let server = Server::start(ServerOptions {
        tls: Tls::Files { cert, key },
        ..options(state.path(), fixtures.path(), &Log::default())
    })
    .await
    .unwrap();
    let client = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(cert_pem.as_bytes()).unwrap())
        .resolve("localhost", server.addr())
        .build()
        .unwrap();
    let port = server.addr().port();
    let r = client
        .get(format!("https://localhost:{port}/api/v1/server-info"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.version(), reqwest::Version::HTTP_2);
    let info: serde_json::Value = r.json().await.unwrap();
    assert_eq!(info["name"], format!("localhost:{port}"));
}

#[tokio::test]
async fn a_configured_certificate_is_used_and_a_client_trusting_it_connects_over_http2() {
    let (state, fixtures, certs) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (cert_pem, cert, key) = write_cert(certs.path());
    let server = Server::start(ServerOptions {
        tls: Tls::Files { cert, key },
        ..options(state.path(), fixtures.path(), &Log::default())
    })
    .await
    .unwrap();
    let base = format!("https://localhost:{}", server.addr().port());
    let trusting = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(cert_pem.as_bytes()).unwrap())
        .resolve("localhost", server.addr())
        .build()
        .unwrap();
    let r = trusting
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.version(), reqwest::Version::HTTP_2);

    // a client that does not trust it is refused
    let stranger = reqwest::Client::builder()
        .resolve("localhost", server.addr())
        .build()
        .unwrap();
    assert!(
        stranger
            .get(format!("{base}/healthz"))
            .send()
            .await
            .is_err()
    );

    // under TLS the session cookie is Secure
    let r = sign_in(&trusting, &base).await;
    let cookie = r.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie.contains("; Secure"), "{cookie}");
}

#[tokio::test]
async fn without_a_certificate_one_is_generated_logged_and_reused_after_a_restart() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .tls_info(true)
        .build()
        .unwrap();
    let mut seen = Vec::new();
    for _ in 0..2 {
        let log = Log::default();
        let server = Server::start(ServerOptions {
            tls: Tls::SelfSigned,
            ..options(state.path(), fixtures.path(), &log)
        })
        .await
        .unwrap();
        let r = client
            .get(format!("https://{}/healthz", server.addr()))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let der = r
            .extensions()
            .get::<reqwest::tls::TlsInfo>()
            .unwrap()
            .peer_certificate()
            .unwrap()
            .to_vec();
        assert_eq!(log.fingerprint(), fingerprint_of(&der));
        seen.push(log.fingerprint());
        server.shutdown().await;
    }
    assert_eq!(seen[0], seen[1], "the certificate is reused");
}

#[tokio::test]
async fn an_ndjson_stream_and_its_cancel_work_over_http2() {
    let (state, fixtures, certs) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (cert_pem, cert, key) = write_cert(certs.path());
    let hold = SearchHook(Arc::new(|cancel: &AtomicBool| {
        for _ in 0..2000 {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }));
    let server = Server::start(ServerOptions {
        tls: Tls::Files { cert, key },
        search: SearchSettings {
            stream_threshold: Duration::ZERO,
            max_concurrent_searches_per_user: 1,
            before_stream_scan: Some(hold),
            ..SearchSettings::default()
        },
        ..options(state.path(), fixtures.path(), &Log::default())
    })
    .await
    .unwrap();
    let base = format!("https://localhost:{}", server.addr().port());
    let http = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(cert_pem.as_bytes()).unwrap())
        .resolve("localhost", server.addr())
        .build()
        .unwrap();
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let search = |body: Value| {
        http.post(format!("{base}/api/v1/search"))
            .bearer_auth(&token)
            .json(&body)
            .send()
    };

    let mut first = search(json!({"query": "old"})).await.unwrap();
    assert_eq!(first.version(), reqwest::Version::HTTP_2);
    assert_eq!(first.headers()["content-type"], "application/x-ndjson");
    let header: Value = serde_json::from_slice(&first.chunk().await.unwrap().unwrap()).unwrap();
    assert_eq!(header["type"], "header");
    // the evaluation is held: the User's only slot is taken
    let second = search(json!({"query": "old", "stream": false}))
        .await
        .unwrap();
    assert_eq!(second.status(), 429);

    // closing the request (a stream reset) cancels it and frees the slot
    drop(first);
    support::until("the slot was freed", || async {
        let r = search(json!({"query": "old", "stream": false}))
            .await
            .unwrap();
        r.status() == 200
    })
    .await;
}

#[tokio::test]
async fn shutdown_cancels_in_flight_searches_and_stops_accepting() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (seen, mut cancelled) = tokio::sync::mpsc::unbounded_channel();
    let hold = SearchHook(Arc::new(move |cancel: &AtomicBool| {
        for _ in 0..2000 {
            if cancel.load(Ordering::Relaxed) {
                let _ = seen.send(());
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }));
    let server = Server::start(ServerOptions {
        search: SearchSettings {
            stream_threshold: Duration::ZERO,
            before_stream_scan: Some(hold),
            ..SearchSettings::default()
        },
        // long: the search must be cancelled at once, not after the grace
        shutdown_grace: Duration::from_secs(60),
        ..options(state.path(), fixtures.path(), &Log::default())
    })
    .await
    .unwrap();
    let addr = server.addr();
    let base = format!("http://{addr}");
    let http = reqwest::Client::new();
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let mut stream = http
        .post(format!("{base}/api/v1/search"))
        .bearer_auth(&token)
        .json(&json!({"query": "old"}))
        .send()
        .await
        .unwrap();
    stream.chunk().await.unwrap().unwrap();

    tokio::time::timeout(Duration::from_secs(5), server.shutdown())
        .await
        .expect("shutdown finishes long before the grace");

    // the stream ended without a trailer
    let mut rest = Vec::new();
    while let Ok(Some(chunk)) = stream.chunk().await {
        rest.extend_from_slice(&chunk);
    }
    assert!(!String::from_utf8_lossy(&rest).contains("trailer"));
    let seen = tokio::time::timeout(Duration::from_secs(10), cancelled.recv()).await;
    assert!(matches!(seen, Ok(Some(()))), "the search was cancelled");
    let fresh = reqwest::Client::new();
    assert!(fresh.get(format!("{base}/healthz")).send().await.is_err());
}

#[tokio::test]
async fn shutdown_during_an_update_keeps_the_previous_index_usable_after_restart() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    std::fs::write(scan.join("new.bin"), b"12345").unwrap();
    let log = Log::default();
    let make_options = || {
        let mut s = seed(fixtures.path());
        s.databases[0].roots = vec![SeedRoot {
            scan_path: scan.clone(),
            published_path: "/r".into(),
            exclude: vec![],
            global_exclude: true,
        }];
        ServerOptions {
            log: Some(log.sink()),
            ..ServerOptions::new(state.path().to_path_buf(), s)
        }
    };

    // the Update is held just before it scans
    let held = support::Gate::closed();
    let server = Server::start(ServerOptions {
        updates: UpdateSettings {
            before_scan: Some(held.hook()),
            ..UpdateSettings::default()
        },
        shutdown_grace: Duration::from_millis(100),
        ..make_options()
    })
    .await
    .unwrap();
    let base = format!("http://{}", server.addr());
    let http = reqwest::Client::new();
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let r = http
        .post(format!("{base}/api/v1/admin/databases/main/update"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    held.wait_entered(1).await;

    tokio::time::timeout(Duration::from_secs(10), server.shutdown())
        .await
        .expect("shutdown finishes");
    // the held Update wakes up after the shutdown and must not scan
    held.open();
    // the woken Update is recorded as failed, not as a finished scan; it has
    // ended by then, so a scan by it would have happened before the restart
    log.line_containing("update of `main` failed").await;
    assert!(
        !log.lines()
            .iter()
            .any(|l| l.contains("update of `main` finished")),
        "{:?}",
        log.lines()
    );

    let server = Server::start(make_options()).await.unwrap();
    let base = format!("http://{}", server.addr());
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let r = http
        .post(format!("{base}/api/v1/search"))
        .bearer_auth(&token)
        .json(&json!({"query": "bin", "stream": false}))
        .send()
        .await
        .unwrap();
    let body: Value = r.json().await.unwrap();
    let paths: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["/r/old.bin"]);
}

fn resolved(
    pairs: &'static [(&'static str, &'static str)],
) -> Result<ServerOptions, locate64_server::StartError> {
    ServerOptions::resolve_with_data_dir(
        None,
        &move |k| {
            pairs
                .iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| v.to_string())
        },
        Some(PathBuf::from("/tmp/unused-locate64-state")),
    )
}

#[test]
fn tls_and_the_base_path_come_from_variables_and_default_to_a_self_signed_certificate() {
    let o = resolved(&[]).unwrap();
    assert_eq!((o.tls, o.base_path.as_str()), (Tls::SelfSigned, ""));
    assert!(resolved(&[("LOCATE64_TLS", "on")]).is_err());
    let o = resolved(&[("LOCATE64_TLS", "off"), ("LOCATE64_BASE_PATH", "locate64/")]).unwrap();
    assert_eq!((o.tls, o.base_path.as_str()), (Tls::Off, "/locate64"));
    let o = resolved(&[
        ("LOCATE64_TLS_CERT", "/c.pem"),
        ("LOCATE64_TLS_KEY", "/k.pem"),
    ])
    .unwrap();
    assert_eq!(
        o.tls,
        Tls::Files {
            cert: "/c.pem".into(),
            key: "/k.pem".into()
        }
    );
    assert!(resolved(&[("LOCATE64_TLS_CERT", "/c.pem")]).is_err());
    // `off` together with a certificate is a contradiction, not silently one or the other
    assert!(
        resolved(&[
            ("LOCATE64_TLS", "off"),
            ("LOCATE64_TLS_CERT", "/c.pem"),
            ("LOCATE64_TLS_KEY", "/k.pem"),
        ])
        .is_err()
    );
    assert!(resolved(&[("LOCATE64_BASE_PATH", "/a b")]).is_err());
}

#[tokio::test]
async fn an_interrupted_certificate_generation_is_redone_on_the_next_start() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // a crash after the key was written and before the certificate
    std::fs::write(state.path().join("tls-key.pem"), "half a key").unwrap();
    let server = Server::start(ServerOptions {
        tls: Tls::SelfSigned,
        ..options(state.path(), fixtures.path(), &Log::default())
    })
    .await
    .unwrap();
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let r = client
        .get(format!("https://{}/healthz", server.addr()))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

#[tokio::test]
async fn debris_of_an_update_killed_while_writing_blocks_neither_searches_nor_the_next_update() {
    // An Update killed while writing leaves its temporary file next to the
    // Index (core writes it and renames it into place, so the Index itself
    // is never partial). Killing a thread inside core's write cannot be
    // timed without a hook in core, so the leftover is put in place by hand.
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    std::fs::write(scan.join("new.bin"), b"12345").unwrap();
    let mut s = seed(fixtures.path());
    s.databases[0].roots = vec![SeedRoot {
        scan_path: scan,
        published_path: "/r".into(),
        exclude: vec![],
        global_exclude: true,
    }];
    let server = Server::start(ServerOptions::new(state.path().to_path_buf(), s))
        .await
        .unwrap();
    let index = locate64_core::index_path(state.path(), "main");
    let debris = PathBuf::from(format!("{}.tmp.4242.0", index.display()));
    std::fs::write(&debris, b"partial index bytes").unwrap();

    let base = format!("http://{}", server.addr());
    let http = reqwest::Client::new();
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let search = || async {
        let r = http
            .post(format!("{base}/api/v1/search"))
            .bearer_auth(&token)
            .json(&json!({"query": "bin", "stream": false}))
            .send()
            .await
            .unwrap();
        r.json::<Value>().await.unwrap()["total"].as_u64().unwrap()
    };
    assert_eq!(search().await, 1, "the old Index is intact");
    let r = http
        .post(format!("{base}/api/v1/admin/databases/main/update"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    support::until("the Update ran and removed the debris", || async {
        if debris.exists() || search().await != 1 {
            return false;
        }
        let paths = http
            .post(format!("{base}/api/v1/search"))
            .bearer_auth(&token)
            .json(&json!({"query": "new", "stream": false}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        paths["total"] == 1
    })
    .await;
}

#[tokio::test]
async fn plain_http_is_http1_only_without_h2c() {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let server = Server::start(options(state.path(), fixtures.path(), &Log::default()))
        .await
        .unwrap();
    let url = format!("http://{}/healthz", server.addr());
    let h2c = reqwest::Client::builder()
        .http2_prior_knowledge()
        .build()
        .unwrap();
    assert!(h2c.get(&url).send().await.is_err());
    let r = reqwest::Client::new().get(&url).send().await.unwrap();
    assert_eq!(r.version(), reqwest::Version::HTTP_11);
}

#[tokio::test]
async fn shutdown_after_the_index_is_written_but_before_the_update_is_recorded_leaves_a_consistent_index()
 {
    let (state, fixtures) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let scan = fixtures.path().join("scan");
    std::fs::create_dir_all(&scan).unwrap();
    std::fs::write(scan.join("new.bin"), b"12345").unwrap();
    let make_options = || {
        let mut s = seed(fixtures.path());
        s.databases[0].roots = vec![SeedRoot {
            scan_path: scan.clone(),
            published_path: "/r".into(),
            exclude: vec![],
            global_exclude: true,
        }];
        ServerOptions::new(state.path().to_path_buf(), s)
    };
    let held = support::Gate::closed();
    let server = Server::start(ServerOptions {
        updates: UpdateSettings {
            after_write: Some(held.hook()),
            ..UpdateSettings::default()
        },
        shutdown_grace: Duration::from_millis(100),
        ..make_options()
    })
    .await
    .unwrap();
    let base = format!("http://{}", server.addr());
    let http = reqwest::Client::new();
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let r = http
        .post(format!("{base}/api/v1/admin/databases/main/update"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    held.wait_entered(1).await;

    tokio::time::timeout(Duration::from_secs(10), server.shutdown())
        .await
        .expect("shutdown finishes");

    let server = Server::start(make_options()).await.unwrap();
    let base = format!("http://{}", server.addr());
    let token = support::api_token_for(&http, &base, "admin", "pw", "t").await;
    let body: Value = http
        .post(format!("{base}/api/v1/search"))
        .bearer_auth(&token)
        .json(&json!({"query": "bin", "stream": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let paths: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert!(
        paths == ["/r/old.bin"] || paths == ["/r/new.bin"],
        "a whole Index, old or new: {paths:?}"
    );
    let strays: Vec<String> = std::fs::read_dir(state.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp"))
        .collect();
    assert!(strays.is_empty(), "{strays:?}");
    held.open();
}
