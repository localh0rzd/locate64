//! End-to-end: `locate64 remote login` and `remote search` (the built binary)
//! against a Server running in this process, over plain HTTP and over its
//! self-signed TLS certificate. Matching and sorting are covered elsewhere;
//! these check wiring, output parity with local `search`, pinning and exit
//! codes. Nothing touches the real config: every path is a temp dir.
use locate64_server::{
    RunningServer, SearchSettings, Seed, SeedDatabase, Server, ServerOptions, Tls,
};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

/// A client home (config + data dir), the tree its local Database indexes and
/// a Server hosting that same Index.
struct World {
    rt: tokio::runtime::Runtime,
    tree: TempDir,
    data: TempDir,
    cfg: TempDir,
    state: TempDir,
    /// Never updated: a Database without an Index, on both sides.
    empty: TempDir,
    server: Option<RunningServer>,
    log: Arc<Mutex<Vec<String>>>,
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

impl World {
    /// Indexes a small tree locally and starts a Server (`tls`) that hosts the
    /// resulting Index as Database `main`; `threshold` is its Streaming
    /// threshold.
    fn start(tls: Tls, threshold: Duration) -> World {
        World::start_with(tls, threshold, 0)
    }

    /// Like `start`, with `bulk` more files `bulk/f<i>.dat`.
    fn start_with(tls: Tls, threshold: Duration, bulk: usize) -> World {
        let mut w = World {
            rt: tokio::runtime::Runtime::new().unwrap(),
            tree: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
            cfg: TempDir::new().unwrap(),
            state: TempDir::new().unwrap(),
            empty: TempDir::new().unwrap(),
            server: None,
            log: Arc::default(),
        };
        let r = w.tree.path();
        std::fs::create_dir(r.join("sub")).unwrap();
        std::fs::write(r.join("movie.mkv"), vec![0u8; 3000]).unwrap();
        std::fs::write(r.join("note.txt"), b"hi").unwrap();
        std::fs::write(r.join("sub/clip.mkv"), vec![0u8; 10]).unwrap();
        std::fs::write(r.join("sub/big.mkv"), vec![0u8; 90_000]).unwrap();
        if bulk > 0 {
            std::fs::create_dir(r.join("bulk")).unwrap();
        }
        for i in 0..bulk {
            std::fs::write(r.join(format!("bulk/f{i:05}.dat")), b"x").unwrap();
        }
        std::fs::write(
            w.config_path(),
            format!(
                "[databases.main]\n[[databases.main.roots]]\nscan_path = '{}'\n\
                 [databases.empty]\n[[databases.empty.roots]]\nscan_path = '{}'\n",
                r.display(),
                w.empty.path().display()
            ),
        )
        .unwrap();
        let up = w.run(&["update", "main"], None);
        assert_eq!(up.status.code(), Some(0), "{}", stderr(&up));
        w.start_server(tls, threshold, w.state.path().to_path_buf(), "127.0.0.1:0");
        w
    }

    fn start_server(&mut self, tls: Tls, threshold: Duration, state: PathBuf, bind: &str) {
        let log = self.log.clone();
        let options = ServerOptions {
            bind: bind.parse().unwrap(),
            tls,
            log: Some(Arc::new(move |l: &str| {
                log.lock().unwrap().push(l.to_string())
            })),
            search: SearchSettings {
                stream_threshold: threshold,
                ..SearchSettings::default()
            },
            ..ServerOptions::new(
                state,
                Seed {
                    admin_password: Some("pw".into()),
                    databases: vec![
                        SeedDatabase {
                            name: "main".into(),
                            index_source: Some(locate64_core::index_path(self.data.path(), "main")),
                            ..SeedDatabase::default()
                        },
                        SeedDatabase {
                            name: "empty".into(),
                            ..SeedDatabase::default()
                        },
                    ],
                    ..Seed::default()
                },
            )
        };
        self.server = Some(self.rt.block_on(Server::start(options)).unwrap());
    }

    fn config_path(&self) -> PathBuf {
        self.cfg.path().join("config.toml")
    }

    fn addr(&self) -> std::net::SocketAddr {
        self.server.as_ref().unwrap().addr()
    }

    fn http_url(&self) -> String {
        format!("http://{}", self.addr())
    }

    /// The fingerprint the Server logged for its certificate.
    fn fingerprint(&self) -> String {
        const PREFIX: &str = "TLS certificate SHA-256 fingerprint: ";
        let lines = self.log.lock().unwrap();
        lines
            .iter()
            .rev()
            .find_map(|l| l.strip_prefix(PREFIX).map(str::to_string))
            .expect("the Server logged its fingerprint")
    }

    /// The binary with this World's `--config` and `--data-dir`; `stdin` is
    /// piped in, or closed.
    fn run(&self, args: &[&str], stdin: Option<&str>) -> Output {
        self.run_with_env(args, stdin, &[])
    }

    fn run_with_env(&self, args: &[&str], stdin: Option<&str>, env: &[(&str, &str)]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("--config")
            .arg(self.config_path())
            .arg("--data-dir")
            .arg(self.data.path())
            .args(args)
            .env("LOCATE64_RUNTIME_DIR", self.data.path().join("run"))
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // a run that fails on its arguments may exit before reading stdin
        if let Err(e) = child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.unwrap_or("").as_bytes())
        {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
        }
        child.wait_with_output().unwrap()
    }

    /// `remote login` as admin, the password on stdin.
    fn login(&self, url: &str, extra: &[&str]) -> Output {
        let mut args = vec![
            "remote",
            "login",
            url,
            "--username",
            "admin",
            "--password-stdin",
        ];
        args.extend_from_slice(extra);
        self.run(&args, Some("pw\n"))
    }

    fn config_text(&self) -> String {
        std::fs::read_to_string(self.config_path()).unwrap()
    }

    fn token_files(&self) -> Vec<PathBuf> {
        match std::fs::read_dir(self.cfg.path().join("tokens")) {
            Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }
}

fn root_stripped(w: &World, text: &str) -> String {
    text.replace(w.tree.path().to_str().unwrap(), "")
}

#[test]
fn login_stores_a_token_and_remote_search_uses_it() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();

    let out = w.login(&url, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));

    // the token and password are never printed
    let token = std::fs::read_to_string(&w.token_files()[0]).unwrap();
    assert!(token.trim().starts_with("l64_"), "token file: {token}");
    for text in [stdout(&out), stderr(&out)] {
        assert!(
            !text.contains(token.trim()) && !text.contains("pw\n"),
            "{text}"
        );
    }
    // the config has the Server entry in the shared schema, and no secret
    let config = w.config_text();
    assert!(config.contains(&format!("[servers.\"{url}\"]")), "{config}");
    assert!(config.contains("username = \"admin\""), "{config}");
    assert!(config.contains("token_id = "), "{config}");
    assert!(config.contains("token_storage = \"file\""), "{config}");
    assert!(!config.contains(token.trim()), "{config}");
    assert!(config.contains("[databases.main]"), "the Databases survive");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&w.token_files()[0])
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let search = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(search.status.code(), Some(0), "{}", stderr(&search));
    assert_eq!(
        root_stripped(&w, &stdout(&search)),
        "/movie.mkv\n/sub/big.mkv\n/sub/clip.mkv\n"
    );
}

/// Output and exit code of the local `search` and of `remote search` with the
/// same arguments, for each way a result can come back.
#[test]
fn remote_search_matches_local_search_in_every_format_and_exit_code() {
    let cases: &[&[&str]] = &[
        &["mkv"],
        &["mkv", "-0"],
        &["mkv", "--columns"],
        &["mkv", "--json"],
        &["mkv", "--ndjson"],
        &["", "--sort", "size", "--reverse"],
        &["", "--sort", "name"],
        &["", "--sort", "modified", "--reverse", "--columns"],
        &["", "--sort", "path", "-n", "2"],
        &["mkv", "-n", "1"],
        &["mkv", "--count"],
        &["--ext", "mkv", "--type", "file"],
        &["--size", ">1k", "--db", "main"],
        // directory Hits carry Folder size and Entry count
        &["--type", "dir", "--json"],
        &["--type", "dir", "--ndjson"],
        &["--type", "dir", "--columns"],
        &["--type", "dir", "--sort", "size", "--reverse", "--columns"],
        &["", "--sort", "size", "--reverse", "--json"],
        &["--type", "dir", "--size", ">1k", "--columns"],
        &["nothing-matches-this"],
        &["nothing-matches-this", "--count"],
        &["(unclosed"],
        // the Server's own Query errors read like the local ones
        &["--db", "nope"],
        // no searched Database has an Index
        &["--db", "empty"],
        &["--db", "empty", "--count"],
    ];
    // paged (never streams) and Streaming (every search streams)
    for threshold in [Duration::from_secs(3600), Duration::ZERO] {
        let w = World::start(Tls::Off, threshold);
        let out = w.login(&w.http_url(), &[]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        for case in cases {
            let local: Vec<&str> = ["search"].iter().chain(case.iter()).copied().collect();
            let remote: Vec<&str> = ["remote", "search"]
                .iter()
                .chain(case.iter())
                .copied()
                .collect();
            let (l, r) = (w.run(&local, None), w.run(&remote, None));
            assert_eq!(r.status.code(), l.status.code(), "{case:?}: {}", stderr(&r));
            assert_eq!(stdout(&r), stdout(&l), "{case:?} (threshold {threshold:?})");
            // the messages are the same, but for warnings, which name the
            // `update` command locally
            let errors = |o: &Output| -> Vec<String> {
                stderr(o)
                    .lines()
                    .filter(|l| !l.starts_with("warning:"))
                    .map(str::to_string)
                    .collect()
            };
            assert_eq!(errors(&r), errors(&l), "{case:?}");
        }
    }
}

#[test]
fn remote_directory_hits_show_folder_size_and_entry_count() {
    for threshold in [Duration::from_secs(3600), Duration::ZERO] {
        let w = World::start(Tls::Off, threshold);
        assert_eq!(w.login(&w.http_url(), &[]).status.code(), Some(0));
        let out = w.run(
            &["remote", "search", "sub", "--type", "dir", "--json"],
            None,
        );
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let hits: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
        let sub = &hits.as_array().unwrap()[0];
        assert_eq!(sub["folder_size"], 90_010, "{sub}");
        assert_eq!(sub["entry_count"], 2, "{sub}");
        let cols = w.run(
            &["remote", "search", "sub", "--type", "dir", "--columns"],
            None,
        );
        assert!(
            stdout(&cols).trim_start().starts_with("90010"),
            "{}",
            stdout(&cols)
        );
    }
}

#[test]
fn a_streaming_response_is_sorted_by_the_client() {
    let w = World::start(Tls::Off, Duration::ZERO);
    assert_eq!(w.login(&w.http_url(), &[]).status.code(), Some(0));
    let out = w.run(
        &["remote", "search", "mkv", "--sort", "size", "--reverse"],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        root_stripped(&w, &stdout(&out)),
        "/sub/big.mkv\n/movie.mkv\n/sub/clip.mkv\n"
    );
    let out = w.run(&["remote", "search", "mkv", "--sort", "name"], None);
    assert_eq!(
        root_stripped(&w, &stdout(&out)),
        "/sub/big.mkv\n/sub/clip.mkv\n/movie.mkv\n"
    );
}

#[test]
fn later_pages_are_fetched_for_a_big_result_and_a_limit_stops_early() {
    let w = World::start_with(Tls::Off, Duration::from_secs(3600), 1100);
    assert_eq!(w.login(&w.http_url(), &[]).status.code(), Some(0));
    let all = w.run(&["remote", "search", "dat", "-0"], None);
    assert_eq!(all.status.code(), Some(0), "{}", stderr(&all));
    let text = stdout(&all);
    let paths: Vec<&str> = text.split_terminator('\0').collect();
    assert_eq!(paths.len(), 1100);
    assert!(paths[1099].ends_with("bulk/f01099.dat"), "{}", paths[1099]);
    let local = w.run(&["search", "dat", "-0"], None);
    assert_eq!(stdout(&all), stdout(&local));

    let some = w.run(&["remote", "search", "dat", "-n", "1005"], None);
    assert_eq!(stdout(&some).lines().count(), 1005);
    let count = w.run(&["remote", "search", "dat", "--count"], None);
    assert_eq!(stdout(&count), "1100\n");
}

#[test]
fn a_revoked_token_asks_for_a_new_login_with_exit_code_3() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    // nothing signed in yet
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("locate64 remote login"),
        "{}",
        stderr(&out)
    );

    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let id = w
        .config_text()
        .lines()
        .find_map(|l| {
            l.strip_prefix("token_id = ")
                .map(|n| n.trim().parse::<i64>().unwrap())
        })
        .unwrap();
    w.rt.block_on(async {
        let http = reqwest::Client::new();
        let r = http
            .post(format!("{url}/api/v1/session"))
            .json(&serde_json::json!({"username": "admin", "password": "pw"}))
            .send()
            .await
            .unwrap();
        let cookie = r.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let r = http
            .delete(format!("{url}/api/v1/tokens/{id}"))
            .header("cookie", cookie)
            .header("x-locate64-csrf", "1")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 204);
    });

    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("revoked"), "{err}");
    assert!(
        err.contains(&format!("locate64 remote login {url}")),
        "{err}"
    );
    assert_eq!(stdout(&out), "");

    // signing in again repairs it
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    assert_eq!(
        w.run(&["remote", "search", "mkv"], None).status.code(),
        Some(0)
    );
}

#[test]
fn a_wrong_password_is_refused_and_stores_nothing() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let out = w.run(
        &[
            "remote",
            "login",
            &w.http_url(),
            "--username",
            "admin",
            "--password-stdin",
        ],
        Some("not-the-password\n"),
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("username or password"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("not-the-password"));
    assert!(w.token_files().is_empty());
    assert!(!w.config_text().contains("[servers"));
}

#[test]
fn a_self_signed_server_is_pinned_on_first_use_and_a_changed_certificate_is_refused() {
    let mut w = World::start(Tls::SelfSigned, Duration::from_secs(3600));
    let url = format!("https://127.0.0.1:{}", w.addr().port());
    let fingerprint = w.fingerprint();

    // Not asked, so nothing is pinned and the fingerprint is shown.
    let out = w.login(&url, &[]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains(&fingerprint), "{}", stderr(&out));
    // and why the system does not trust it
    assert!(stderr(&out).contains("UnknownIssuer"), "{}", stderr(&out));
    assert!(w.token_files().is_empty());
    assert!(!w.config_text().contains("tls_fingerprint"));

    // The wrong fingerprint is refused as well.
    let wrong = "00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF";
    let out = w.login(&url, &["--accept-fingerprint", wrong]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("nothing was pinned"),
        "{}",
        stderr(&out)
    );
    assert!(w.token_files().is_empty());
    // a malformed one is refused before anything is asked
    let out = w.login(&url, &["--accept-fingerprint", "00:11:22"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(w.token_files().is_empty());

    // The right one (in any spelling) pins it.
    let bare = fingerprint.replace(':', "").to_lowercase();
    let out = w.login(&url, &["--accept-fingerprint", &bare]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("pinned"), "{}", stdout(&out));
    assert!(
        w.config_text()
            .contains(&format!("tls_fingerprint = \"{fingerprint}\"")),
        "{}",
        w.config_text()
    );
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).lines().count(), 3);
    // a later login needs no question: the pin is already there
    let again = w.login(&url, &[]);
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    assert!(!stdout(&again).contains("pinned"), "{}", stdout(&again));
    assert!(
        w.config_text()
            .contains(&format!("tls_fingerprint = \"{fingerprint}\""))
    );

    // The Server comes back with another certificate.
    let port = w.addr().port();
    w.rt.block_on(w.server.take().unwrap().shutdown());
    let other_state = TempDir::new().unwrap();
    w.start_server(
        Tls::SelfSigned,
        Duration::from_secs(3600),
        other_state.path().to_path_buf(),
        &format!("127.0.0.1:{port}"),
    );
    let new_fingerprint = w.fingerprint();
    assert_ne!(new_fingerprint, fingerprint);
    for args in [
        vec!["remote", "search", "mkv"],
        vec![
            "remote",
            "login",
            &url,
            "--username",
            "admin",
            "--password-stdin",
        ],
    ] {
        let out = w.run(&args, Some("pw\n"));
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = stderr(&out);
        assert!(err.contains("changed"), "{err}");
        assert!(
            err.contains(&fingerprint) && err.contains(&new_fingerprint),
            "{err}"
        );
        assert_eq!(stdout(&out), "");
    }

    // Without its pin, the config no longer trusts the certificate at all.
    let unpinned: String = w
        .config_text()
        .lines()
        .filter(|l| !l.starts_with("tls_fingerprint"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(w.config_path(), unpinned).unwrap();
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("not trusted"), "{}", stderr(&out));
}

#[test]
fn login_with_a_fingerprint_flag_pins_only_the_matching_certificate() {
    let w = World::start(Tls::SelfSigned, Duration::from_secs(3600));
    let url = format!("https://127.0.0.1:{}", w.addr().port());
    let fingerprint = w.fingerprint();

    let wrong = "00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF";
    let out = w.login(&url, &["--fingerprint", wrong]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("nothing was pinned"),
        "{}",
        stderr(&out)
    );
    assert!(w.token_files().is_empty());
    assert!(!w.config_text().contains("tls_fingerprint"));

    let out = w.login(&url, &["--fingerprint", &fingerprint]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        w.config_text()
            .contains(&format!("tls_fingerprint = \"{fingerprint}\"")),
        "{}",
        w.config_text()
    );
}

#[test]
fn the_server_is_found_under_a_base_path() {
    let mut w = World::start(Tls::Off, Duration::from_secs(3600));
    w.rt.block_on(w.server.take().unwrap().shutdown());
    let state = TempDir::new().unwrap();
    let log = w.log.clone();
    let options = ServerOptions {
        base_path: locate64_server::BasePath::parse("/locate64").unwrap(),
        log: Some(Arc::new(move |l: &str| {
            log.lock().unwrap().push(l.to_string())
        })),
        ..ServerOptions::new(
            state.path().to_path_buf(),
            Seed {
                admin_password: Some("pw".into()),
                databases: vec![SeedDatabase {
                    name: "main".into(),
                    index_source: Some(locate64_core::index_path(w.data.path(), "main")),
                    ..SeedDatabase::default()
                }],
                ..Seed::default()
            },
        )
    };
    w.server = Some(w.rt.block_on(Server::start(options)).unwrap());
    let url = format!("{}/locate64/", w.http_url());
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).lines().count(), 3);
}

#[test]
fn password_stdin_needs_a_username() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let out = w.run(
        &["remote", "login", &w.http_url(), "--password-stdin"],
        Some("pw\n"),
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("--username"), "{}", stderr(&out));
}

#[test]
fn logging_in_again_revokes_the_previous_token() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let first = std::fs::read_to_string(&w.token_files()[0])
        .unwrap()
        .trim()
        .to_string();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let second = std::fs::read_to_string(&w.token_files()[0])
        .unwrap()
        .trim()
        .to_string();
    assert_ne!(first, second);
    let status = |token: &str| {
        w.rt.block_on(async {
            reqwest::Client::new()
                .get(format!("{url}/api/v1/user"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        })
    };
    assert_eq!(status(&first), 401);
    assert_eq!(status(&second), 200);
}

#[test]
fn something_that_is_not_a_locate64_server_is_refused() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = format!("{}/not-here", w.http_url());
    let out = w.login(&url, &[]);
    assert_eq!(out.status.code(), Some(2));
    let err = stderr(&out);
    assert!(
        err.contains("does not look like a locate64 Server"),
        "{err}"
    );
    assert!(err.contains("404"), "{err}");
    assert!(w.token_files().is_empty());
}

/// A Server that answers every request with `body` (status 200, JSON).
fn fake_server(body: &'static str) -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut buf);
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    addr
}

#[test]
fn a_malformed_reply_is_an_error_and_not_an_empty_result() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    for body in [
        "this is not json",
        r#"{"total":1,"hits":[{"path":5}],"capped":false,"warnings":[]}"#,
        r#"{"hits":[]}"#,
    ] {
        let url = format!("http://{}", fake_server(body));
        let token = locate64_core::token_file_path(w.cfg.path(), &url);
        std::fs::create_dir_all(token.parent().unwrap()).unwrap();
        std::fs::write(&token, "l64_x").unwrap();
        std::fs::write(
            w.config_path(),
            format!(
                "[servers.\"{url}\"]\nusername = \"a\"\ntoken_id = 1\ntoken_storage = \"file\"\n"
            ),
        )
        .unwrap();
        let out = w.run(&["remote", "search", "x"], None);
        assert_eq!(out.status.code(), Some(2), "{body}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("malformed"),
            "{body}: {}",
            stderr(&out)
        );
        assert_eq!(stdout(&out), "");
    }
}

#[test]
fn a_server_without_databases_for_the_user_is_an_error_not_no_hits() {
    let mut w = World::start(Tls::Off, Duration::from_secs(3600));
    w.rt.block_on(w.server.take().unwrap().shutdown());
    let state = TempDir::new().unwrap();
    let options = ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            ..Seed::default()
        },
    );
    w.server = Some(w.rt.block_on(Server::start(options)).unwrap());
    assert_eq!(w.login(&w.http_url(), &[]).status.code(), Some(0));
    for args in [
        vec!["remote", "search", "x"],
        vec!["remote", "search", "x", "--count"],
    ] {
        let out = w.run(&args, None);
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("the Server has no databases you can search"),
            "{}",
            stderr(&out)
        );
    }
}

#[test]
fn a_keychain_entry_is_replaced_by_a_file_token_with_a_note() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    std::fs::write(
        w.config_path(),
        format!("[servers.\"{url}\"]\nusername = \"admin\"\ntoken_id = 99\ntoken_storage = \"keychain\"\n"),
    )
    .unwrap();
    // the search says what to do
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3));
    let out = w.login(&url, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stderr(&out).contains("keychain"), "{}", stderr(&out));
    assert!(w.config_text().contains("token_storage = \"file\""));
    assert_eq!(
        w.run(&["remote", "search", "mkv"], None).status.code(),
        Some(0)
    );
    // no note when nothing was in a keychain
    let out = w.login(&url, &[]);
    assert!(!stderr(&out).contains("keychain"), "{}", stderr(&out));
}

#[cfg(unix)]
#[test]
fn the_old_token_stays_valid_when_the_new_login_could_not_be_stored() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let first = std::fs::read_to_string(&w.token_files()[0])
        .unwrap()
        .trim()
        .to_string();
    // the config cannot be rewritten
    std::fs::set_permissions(w.cfg.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let writable = std::fs::File::create(w.cfg.path().join("probe")).is_ok();
    let out = w.login(&url, &[]);
    std::fs::set_permissions(w.cfg.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    if writable {
        return; // running as root: permissions do not apply
    }
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let status = w.rt.block_on(async {
        reqwest::Client::new()
            .get(format!("{url}/api/v1/user"))
            .bearer_auth(&first)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    });
    assert_eq!(status, 200);
}

/// A Server that answers the first request with an empty page and hands the
/// JSON body of that request to the returned channel.
fn recording_server() -> (
    std::net::SocketAddr,
    std::sync::mpsc::Receiver<serde_json::Value>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            let body = loop {
                let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
                request.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&request).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let wanted = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= wanted {
                        break body.to_string();
                    }
                }
                if n == 0 {
                    break String::new();
                }
            };
            let _ = tx.send(serde_json::from_str(&body).unwrap_or_default());
            let page = r#"{"result_id":"r","offset":0,"hits":[],"total":0,"capped":false,"complete":true,"warnings":[],"index_versions":{}}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                page.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (addr, rx)
}

#[test]
fn a_remote_search_names_the_systems_time_zone() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let (addr, requests) = recording_server();
    let url = format!("http://{addr}");
    let token = locate64_core::token_file_path(w.cfg.path(), &url);
    std::fs::create_dir_all(token.parent().unwrap()).unwrap();
    std::fs::write(&token, "l64_x").unwrap();
    std::fs::write(
        w.config_path(),
        format!("[servers.\"{url}\"]\nusername = \"a\"\ntoken_id = 1\ntoken_storage = \"file\"\n"),
    )
    .unwrap();
    w.run_with_env(
        &["remote", "search", "modified:2023-11-15"],
        None,
        &[("TZ", "Asia/Tokyo")],
    );
    let body = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(body["time_zone"], "Asia/Tokyo", "{body}");
    assert_eq!(body["query"], "modified:2023-11-15");
}
