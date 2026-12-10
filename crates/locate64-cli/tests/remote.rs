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
    /// The client's cache directory (`XDG_CACHE_HOME`, and `locate64/sync` in it
    /// as `LOCATE64_SYNC_DIR`): Chunk stores and Synced-index state.
    cache: TempDir,
    /// Never updated: a Database without an Index, on both sides.
    empty: TempDir,
    server: Option<RunningServer>,
    /// Whether the Server also hosts `copy`, the same Index as `main`.
    copy_db: bool,
    /// The Server's guest access (`Seed::guest_access`).
    guest_access: Option<bool>,
    /// `https` when the Server has a certificate.
    scheme: &'static str,
    /// The Server's limit on the Guest's searches per minute.
    guest_searches_per_minute: u64,
    log: crate::test_log::LogCapture,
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
        World::start_full(tls, threshold, bulk, None, 60)
    }

    /// A plain-HTTP Server with guest access `guest_access` (`None`: the
    /// stored default, off, which an Admin may switch) and a limit of
    /// `per_minute` searches for the Guest.
    fn start_guest(guest_access: Option<bool>, per_minute: u64) -> World {
        World::start_full(
            Tls::Off,
            Duration::from_secs(3600),
            0,
            guest_access,
            per_minute,
        )
    }

    fn start_full(
        tls: Tls,
        threshold: Duration,
        bulk: usize,
        guest_access: Option<bool>,
        guest_searches_per_minute: u64,
    ) -> World {
        let mut w = World {
            rt: tokio::runtime::Runtime::new().unwrap(),
            tree: TempDir::new().unwrap(),
            data: TempDir::new().unwrap(),
            cfg: TempDir::new().unwrap(),
            state: TempDir::new().unwrap(),
            cache: TempDir::new().unwrap(),
            empty: TempDir::new().unwrap(),
            server: None,
            copy_db: false,
            guest_access,
            scheme: if matches!(tls, Tls::Off) {
                "http"
            } else {
                "https"
            },
            guest_searches_per_minute,
            log: crate::test_log::LogCapture::install(),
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
        let options = ServerOptions {
            bind: bind.parse().unwrap(),
            tls,
            search: SearchSettings {
                stream_threshold: threshold,
                guest_searches_per_minute: self.guest_searches_per_minute,
                ..SearchSettings::default()
            },
            ..ServerOptions::new(
                state,
                Seed {
                    admin_password: Some("pw".into()),
                    databases: {
                        let main = locate64_core::index_path(self.data.path(), "main");
                        let mut dbs = vec![
                            SeedDatabase {
                                name: "main".into(),
                                index_source: Some(main.clone()),
                                ..SeedDatabase::default()
                            },
                            SeedDatabase {
                                name: "empty".into(),
                                ..SeedDatabase::default()
                            },
                        ];
                        if self.copy_db {
                            dbs.push(SeedDatabase {
                                name: "copy".into(),
                                index_source: Some(main),
                                ..SeedDatabase::default()
                            });
                        }
                        dbs
                    },
                    guest_access: self.guest_access,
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
        self.log
            .lines()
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
            .env("XDG_CACHE_HOME", self.cache.path())
            // the platform cache dir ignores XDG_CACHE_HOME on Windows
            .env("LOCATE64_SYNC_DIR", self.cache.path().join("locate64/sync"))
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
    let root = locate64_core::canonical_published_path(w.tree.path().to_str().unwrap());
    text.replace(&root, "")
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
            // `update` command locally (a line starts with its UTC stamp,
            // unless JOURNAL_STREAM is set, as under a systemd user session)
            let errors = |o: &Output| -> Vec<String> {
                stderr(o)
                    .lines()
                    .filter(|l| !l.contains("warning:"))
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
    let all = w.run(&["remote", "search", ".dat", "-0"], None);
    assert_eq!(all.status.code(), Some(0), "{}", stderr(&all));
    let text = stdout(&all);
    let paths: Vec<&str> = text.split_terminator('\0').collect();
    assert_eq!(paths.len(), 1100);
    assert!(paths[1099].ends_with("bulk/f01099.dat"), "{}", paths[1099]);
    let local = w.run(&["search", ".dat", "-0"], None);
    assert_eq!(stdout(&all), stdout(&local));

    let some = w.run(&["remote", "search", ".dat", "-n", "1005"], None);
    assert_eq!(stdout(&some).lines().count(), 1005);
    let count = w.run(&["remote", "search", ".dat", "--count"], None);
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
    let options = ServerOptions {
        base_path: locate64_server::BasePath::parse("/locate64").unwrap(),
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

// ---- `remote sync` and Synced indexes as Sources (export-sync/08) ----

/// Counts in a `remote sync` line: `(fetched chunks, reused chunks)`.
fn counts(line: &str) -> (usize, usize) {
    let after = |key: &str| -> usize {
        let rest = line
            .split(key)
            .nth(1)
            .unwrap_or_else(|| panic!("`{key}` in {line}"));
        rest.split_whitespace().next().unwrap().parse().unwrap()
    };
    (after("fetched "), after("reused "))
}

impl World {
    /// Marks Database `db` of the Server at `url` for syncing in the config.
    fn mark(&self, url: &str, db: &str, options: &str) {
        let mut text = self.config_text();
        text.push_str(&format!("\n[servers.\"{url}\".synced.{db}]\n{options}\n"));
        std::fs::write(self.config_path(), text).unwrap();
    }

    fn count(&self, query: &str) -> String {
        let out = self.run(&["search", "--count", "--", query], None);
        stdout(&out).trim().to_string()
    }

    /// The files with extension `ext` under the cache directory.
    fn cache_files(&self, ext: &str) -> Vec<PathBuf> {
        fn walk(dir: &std::path::Path, ext: &str, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, ext, out);
                } else if p.extension().is_some_and(|x| x == ext) {
                    out.push(p);
                }
            }
        }
        let mut out = Vec::new();
        walk(self.cache.path(), ext, &mut out);
        out
    }

    /// The Synced-index state files.
    fn state_files(&self) -> Vec<PathBuf> {
        self.cache_files("json")
    }

    /// The assembled Index files of the Synced indexes.
    fn index_files(&self) -> Vec<PathBuf> {
        self.cache_files("index")
    }

    fn chunk_files(&self) -> usize {
        fn walk(dir: &std::path::Path) -> usize {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .map(|e| {
                    let p = e.unwrap().path();
                    if p.is_dir() {
                        walk(&p)
                    } else if p.extension().is_none() {
                        1
                    } else {
                        0
                    }
                })
                .sum()
        }
        walk(self.cache.path())
    }
}

#[test]
fn remote_sync_fetches_then_reuses_everything_and_search_uses_the_synced_index_with_the_server_stopped()
 {
    let mut w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    w.mark(&url, "main", "");

    let first = w.run(&["remote", "sync"], None);
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let line = stdout(&first);
    assert!(line.contains("main"), "{line}");
    let (fetched, reused) = counts(&line);
    assert!(fetched > 0 && reused == 0, "{line}");
    assert!(line.contains("bytes"), "{line}");

    // the second run fetches nothing and reuses all of it
    let second = w.run(&["remote", "sync"], None);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(
        counts(&stdout(&second)),
        (0, fetched),
        "{}",
        stdout(&second)
    );

    // local `main` (3 mkv files) plus the Synced index of the Server's `main`
    assert_eq!(w.count("mkv"), "6");
    assert_eq!(w.count("mkv source:local"), "3");
    let id = format!("source:\"main@{url}\"");
    assert_eq!(w.count(&format!("mkv {id}")), "3");

    // the Server stopped: the Synced index is still searched, a sync fails
    w.rt.block_on(w.server.take().unwrap().shutdown());
    assert_eq!(w.count(&format!("mkv {id}")), "3");
    let out = w.run(&["remote", "sync"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("main"), "{}", stderr(&out));
    assert_eq!(w.count(&format!("mkv {id}")), "3", "a failed sync keeps it");

    // with no local Databases the Synced index alone is searched
    let config = w.config_text();
    let servers_only = config.split("[servers.").nth(1).unwrap();
    std::fs::write(w.config_path(), format!("[servers.{servers_only}")).unwrap();
    let out = w.run(&["search", "--", "mkv"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        root_stripped(&w, &stdout(&out)),
        "/movie.mkv\n/sub/big.mkv\n/sub/clip.mkv\n"
    );
}

#[test]
fn a_named_database_is_synced_without_a_mark_and_a_wrong_name_fails() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));

    // nothing marked and nothing named
    let out = w.run(&["remote", "sync"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("synced"), "{}", stderr(&out));

    let out = w.run(&["remote", "sync", "main", "nope"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    // the good one was synced, the bad one reported
    assert!(stdout(&out).contains("main"), "{}", stdout(&out));
    assert!(stderr(&out).contains("nope"), "{}", stderr(&out));
    assert_eq!(w.count("mkv"), "6");
}

#[test]
fn the_folded_names_option_is_read_from_the_config_and_the_sync_works() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    w.mark(&url, "main", "folded_names = false");
    let out = w.run(&["remote", "sync"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // `main` has no Transform, so there is nothing to leave out, but the
    // option is read and the sync works
    assert!(counts(&stdout(&out)).0 > 0);
}

#[test]
fn two_servers_and_two_users_never_share_state_and_forget_removes_the_index_and_its_chunks() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    w.mark(&url, "main", "");
    assert_eq!(w.run(&["remote", "sync"], None).status.code(), Some(0));
    assert_eq!(w.state_files().len(), 1);
    let chunks = w.chunk_files();
    assert!(chunks > 0);

    // the same Server under another name (another identity) starts empty
    let other = url.replace("127.0.0.1", "localhost");
    assert_eq!(w.login(&other, &[]).status.code(), Some(0));
    w.mark(&other, "main", "");
    let out = w.run(&["remote", "sync", "--server", &other], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let (fetched, reused) = counts(&stdout(&out));
    assert!(fetched > 0 && reused == 0, "{}", stdout(&out));
    assert_eq!(w.state_files().len(), 2);
    assert_eq!(w.chunk_files(), 2 * chunks);

    // forgetting one Server's index leaves the other's
    let out = w.run(
        &["remote", "sync", "--server", &other, "--forget", "main"],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).contains("main"), "{}", stdout(&out));
    assert_eq!(w.state_files().len(), 1);
    assert_eq!(w.chunk_files(), chunks);
    let id = format!("source:\"main@{other}\"");
    assert_eq!(w.count(&format!("mkv {id}")), "0");
    assert_eq!(w.count(&format!("mkv source:\"main@{url}\"")), "3");

    // the mark of the forgotten one is gone from the config, the other stays
    let config = w.config_text();
    assert!(!config.contains(&format!("[servers.\"{other}\".synced.main]")));
    assert!(config.contains(&format!("[servers.\"{url}\".synced.main]")));
    // so a plain `remote sync` no longer fetches it again
    let out = w.run(&["remote", "sync", "--server", &other], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert_eq!(w.state_files().len(), 1);

    // forgetting again is not an error
    let again = w.run(
        &["remote", "sync", "--server", &other, "--forget", "main"],
        None,
    );
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    let out = w.run(
        &["remote", "sync", "--server", &url, "--forget", "main"],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(w.state_files().is_empty());
    assert_eq!(w.chunk_files(), 0);
}

#[test]
fn two_databases_of_one_server_share_chunks_and_forgetting_one_keeps_the_shared_ones() {
    let mut w = World::start(Tls::Off, Duration::from_secs(3600));
    // restart the Server with `copy`, the same Index as `main`
    w.rt.block_on(w.server.take().unwrap().shutdown());
    w.copy_db = true;
    w.start_server(
        Tls::Off,
        Duration::from_secs(3600),
        w.state.path().to_path_buf(),
        "127.0.0.1:0",
    );
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let out = w.run(&["remote", "sync", "main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let chunks = w.chunk_files();
    assert!(chunks > 0);

    // the second Database finds every Chunk in the shared store
    let out = w.run(&["remote", "sync", "copy"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(counts(&stdout(&out)), (0, chunks), "{}", stdout(&out));
    assert_eq!(w.chunk_files(), chunks);
    assert_eq!(w.state_files().len(), 2);

    // the shared Chunks stay until the last one using them is forgotten
    let out = w.run(&["remote", "sync", "--forget", "copy"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(w.chunk_files(), chunks);
    assert_eq!(w.count(&format!("mkv source:\"main@{url}\"")), "3");
    let out = w.run(&["remote", "sync", "--forget", "main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(w.chunk_files(), 0);

    // a Database without an Index on the Server cannot be synced
    let out = w.run(&["remote", "sync", "empty"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("empty"), "{}", stderr(&out));
}

#[test]
fn withdrawn_access_deletes_the_synced_index_and_its_chunks() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    w.mark(&url, "main", "");
    assert_eq!(w.run(&["remote", "sync"], None).status.code(), Some(0));
    assert_eq!(w.state_files().len(), 1);

    // the Database is deleted on the Server: the Synced index goes
    let token = std::fs::read_to_string(&w.token_files()[0]).unwrap();
    w.rt.block_on(async {
        let r = reqwest::Client::new()
            .delete(format!("{url}/api/v1/admin/databases/main"))
            .bearer_auth(token.trim())
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success(), "{}", r.status());
    });
    let out = w.run(&["remote", "sync"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("withdrawn"), "{}", stderr(&out));
    assert!(w.state_files().is_empty());
    assert_eq!(w.chunk_files(), 0);
    assert!(w.index_files().is_empty());
    assert_eq!(w.count(&format!("mkv source:\"main@{url}\"")), "0");
}

#[test]
fn an_unknown_token_asks_for_a_login_with_exit_code_3() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    std::fs::write(&w.token_files()[0], "l64_notatoken").unwrap();
    let out = w.run(&["remote", "sync", "main"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(stderr(&out).contains("remote login"), "{}", stderr(&out));
}

/// Forwards every connection to `target` and records each request's head.
fn recording_proxy(target: std::net::SocketAddr) -> (String, Arc<Mutex<Vec<String>>>) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let Ok(client) = client else { return };
            let Ok(upstream) = std::net::TcpStream::connect(target) else {
                continue;
            };
            let (mut from_client, mut to_client) =
                (client.try_clone().unwrap(), client.try_clone().unwrap());
            let (mut to_upstream, mut from_upstream) = (upstream.try_clone().unwrap(), upstream);
            let log = log.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                let mut first = true;
                while let Ok(n) = from_client.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if first {
                        first = false;
                        let head = String::from_utf8_lossy(&buf[..n]);
                        log.lock()
                            .unwrap()
                            .push(head.split("\r\n\r\n").next().unwrap().to_ascii_lowercase());
                    }
                    if to_upstream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from_upstream, &mut to_client);
                let _ = to_client.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    (url, seen)
}

#[test]
fn a_second_run_revalidates_the_list_with_the_stored_etag_and_fetches_no_chunk() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let (url, seen) = recording_proxy(w.addr());
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    w.mark(&url, "main", "");
    let requests = |kind: &str| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with(&format!("get /api/v1/{kind}")))
            .cloned()
            .collect::<Vec<_>>()
    };

    assert_eq!(w.run(&["remote", "sync"], None).status.code(), Some(0));
    let lists = requests("databases/main/export");
    assert_eq!(lists.len(), 1, "{lists:?}");
    assert!(!lists[0].contains("if-none-match"), "{}", lists[0]);
    let chunks = requests("chunks/").len();
    assert!(chunks > 0);
    // the Chunk requests name the list they belong to
    assert!(
        requests("chunks/")
            .iter()
            .all(|r| r.contains("locate64-chunk-list: ")),
    );

    // a new process revalidates by the ETag it stored and finds nothing new
    assert_eq!(w.run(&["remote", "sync"], None).status.code(), Some(0));
    let lists = requests("databases/main/export");
    assert_eq!(lists.len(), 2, "{lists:?}");
    assert!(lists[1].contains("if-none-match: "), "{}", lists[1]);
    assert_eq!(requests("chunks/").len(), chunks);
}

/// The Chunk stores under the cache directory.
fn chunk_stores(w: &World) -> Vec<PathBuf> {
    std::fs::read_dir(w.cache.path().join("locate64/sync"))
        .unwrap()
        .map(|e| e.unwrap().path().join("chunks"))
        .collect()
}

#[test]
fn search_reads_the_assembled_index_file_and_needs_the_chunks_only_to_make_it_again() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    assert_eq!(
        w.run(&["remote", "sync", "main"], None).status.code(),
        Some(0)
    );
    assert_eq!(w.index_files().len(), 1);

    // with the Chunks gone, search works from the file alone, without a warning
    let chunks = chunk_stores(&w);
    for dir in &chunks {
        std::fs::remove_dir_all(dir).unwrap();
    }
    let out = w.run(&["search", "--count", "--", "mkv"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "6");
    assert!(!stderr(&out).contains("ynced"), "{}", stderr(&out));
    assert!(chunks.iter().all(|c| !c.exists()), "search read no Chunk");

    // a sync fetches the Chunks again (the list is current, the store is not)
    // and keeps the Index file
    let out = w.run(&["remote", "sync", "main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(w.chunk_files() > 0);

    // a missing file is made again once from the Chunks, with a note
    std::fs::remove_file(&w.index_files()[0]).unwrap();
    let out = w.run(&["search", "--count", "--", "mkv"], None);
    assert_eq!(stdout(&out).trim(), "6");
    assert!(stderr(&out).contains("assembled again"), "{}", stderr(&out));
    let out = w.run(&["search", "--count", "--", "mkv"], None);
    assert_eq!(stdout(&out).trim(), "6");
    assert!(!stderr(&out).contains("assembled"), "{}", stderr(&out));

    // neither file nor Chunks: a warning, the other Sources still answer
    std::fs::remove_file(&w.index_files()[0]).unwrap();
    for dir in chunk_stores(&w) {
        std::fs::remove_dir_all(dir).unwrap();
    }
    let out = w.run(&["search", "--count", "--", "mkv"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "3");
    let err = stderr(&out);
    assert!(err.contains("Synced index of `main`"), "{err}");
    assert!(err.contains("remote sync main"), "{err}");
    // and a sync repairs it from the stored state
    let out = w.run(&["remote", "sync", "main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(w.count("mkv"), "6");

    // forgetting deletes the file too
    let out = w.run(&["remote", "sync", "--forget", "main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(w.index_files().is_empty());
}

#[test]
fn a_synced_index_of_a_newer_build_is_left_alone_with_the_way_out_named() {
    let w = World::start(Tls::Off, Duration::from_secs(3600));
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    assert_eq!(
        w.run(&["remote", "sync", "main"], None).status.code(),
        Some(0)
    );
    let state = w.state_files().remove(0);
    let index = w.index_files().remove(0);
    let index_before = std::fs::read(&index).unwrap();
    let newer = br#"{"format": 2, "from": "the future"}"#;
    std::fs::write(&state, newer).unwrap();

    let out = w.run(&["remote", "sync", "main"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains("main") && err.contains("newer locate64"),
        "{err}"
    );
    assert!(err.contains("--forget main"), "{err}");
    assert_eq!(std::fs::read(&state).unwrap(), newer);
    assert_eq!(std::fs::read(&index).unwrap(), index_before);

    // search skips it and does not send the user to `remote sync`
    let out = w.run(&["search", "--count", "--", "mkv"], None);
    assert_eq!(stdout(&out).trim(), "3");
    let err = stderr(&out);
    assert!(err.contains("newer locate64"), "{err}");
    assert!(!err.contains("`locate64 remote sync main`"), "{err}");

    // forgetting is the way out
    let out = w.run(&["remote", "sync", "--forget", "main"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(w.state_files().is_empty());
}

// ---- guest access ----

impl World {
    /// An admin request with a session cookie: `method path body`; the status.
    fn admin(&self, method: reqwest::Method, path: &str, body: serde_json::Value) -> u16 {
        let url = format!("{}://{}", self.scheme, self.addr());
        self.rt.block_on(async {
            let http = reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .build()
                .unwrap();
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
            http.request(method, format!("{url}{path}"))
                .header("cookie", cookie)
                .header("x-locate64-csrf", "1")
                .json(&body)
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        })
    }

    /// The Guest may read the whole Database `main` (names and metadata).
    fn allow_guest_main(&self) {
        let status = self.admin(
            reqwest::Method::POST,
            "/api/v1/guest/rules",
            serde_json::json!({"database": "main", "path": null, "effect": "allow", "permission": "metadata"}),
        );
        assert_eq!(status, 201);
    }

    fn set_guest_access(&self, enabled: bool) {
        let status = self.admin(
            reqwest::Method::PUT,
            "/api/v1/admin/settings/guest-access",
            serde_json::json!({"enabled": enabled}),
        );
        assert_eq!(status, 200);
    }
}

#[test]
fn login_as_guest_is_refused_when_guest_access_is_off_and_stores_nothing() {
    let w = World::start_guest(None, 60);
    let out = w.run(&["remote", "login", &w.http_url(), "--guest"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("guest access is off"),
        "{}",
        stderr(&out)
    );
    assert!(!w.config_text().contains("[servers"), "{}", w.config_text());
}

#[test]
fn login_as_guest_stores_a_token_less_server_and_remote_search_returns_the_guests_hits() {
    let w = World::start_guest(Some(true), 60);
    w.allow_guest_main();
    let url = w.http_url();
    // no password is read, and nothing asks for one
    let out = w.run(&["remote", "login", &url, "--guest"], None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let config = w.config_text();
    assert!(config.contains(&format!("[servers.\"{url}\"]")), "{config}");
    assert!(config.contains("guest = true"), "{config}");
    assert!(!config.contains("token_id"), "{config}");
    assert!(w.token_files().is_empty());

    let search = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(search.status.code(), Some(0), "{}", stderr(&search));
    assert_eq!(
        root_stripped(&w, &stdout(&search)),
        "/movie.mkv\n/sub/big.mkv\n/sub/clip.mkv\n"
    );
}

#[test]
fn guest_conflicts_with_the_credential_options() {
    let w = World::start_guest(Some(true), 60);
    for extra in [
        &["--username", "x"][..],
        &["--username", "x", "--password-stdin"][..],
    ] {
        let mut args = vec!["remote", "login", "http://127.0.0.1:1", "--guest"];
        args.extend_from_slice(extra);
        let out = w.run(&args, None);
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("cannot be used with"),
            "{}",
            stderr(&out)
        );
    }
}

#[test]
fn remote_search_with_a_url_and_no_stored_server_searches_as_the_guest() {
    let w = World::start_guest(None, 60);
    w.set_guest_access(true);
    w.allow_guest_main();
    let url = w.http_url();
    for flag in ["--url", "--server"] {
        let out = w.run(&["remote", "search", flag, &url, "mkv"], None);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert_eq!(
            root_stripped(&w, &stdout(&out)),
            "/movie.mkv\n/sub/big.mkv\n/sub/clip.mkv\n"
        );
    }
    // the search stored nothing
    assert!(!w.config_text().contains("[servers"));
    // a Server that does not take guests: sign in
    w.set_guest_access(false);
    let out = w.run(&["remote", "search", "--url", &url, "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(
        stderr(&out).contains(&format!("locate64 remote login {url}")),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_guest_server_that_turns_guest_access_off_exits_3() {
    let w = World::start_guest(None, 60);
    w.set_guest_access(true);
    w.allow_guest_main();
    let url = w.http_url();
    assert_eq!(
        w.run(&["remote", "login", &url, "--guest"], None)
            .status
            .code(),
        Some(0)
    );
    w.set_guest_access(false);
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("guest access"), "{err}");
    assert!(
        err.contains(&format!("locate64 remote login {url}")),
        "{err}"
    );
    assert_eq!(stdout(&out), "");
}

#[test]
fn a_guest_search_over_the_limit_says_how_long_to_wait() {
    let w = World::start_guest(Some(true), 1);
    w.allow_guest_main();
    let url = w.http_url();
    assert_eq!(
        w.run(&["remote", "search", "--url", &url, "mkv"], None)
            .status
            .code(),
        Some(0)
    );
    let out = w.run(&["remote", "search", "--url", &url, "mkv"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("too many searches"), "{err}");
    assert!(err.contains("try again in "), "{err}");
}

#[test]
fn a_stored_signed_in_server_is_not_overwritten_by_login_guest_and_a_later_login_replaces_the_guest()
 {
    let w = World::start_guest(Some(true), 60);
    w.allow_guest_main();
    let url = w.http_url();
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let before = w.config_text();
    let out = w.run(&["remote", "login", &url, "--guest"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("signed in"), "{}", stderr(&out));
    assert_eq!(w.config_text(), before);
    assert_eq!(w.token_files().len(), 1);

    // the other way: a guest entry becomes a signed-in one
    let w = World::start_guest(Some(true), 60);
    let url = w.http_url();
    assert_eq!(
        w.run(&["remote", "login", &url, "--guest"], None)
            .status
            .code(),
        Some(0)
    );
    assert_eq!(w.login(&url, &[]).status.code(), Some(0));
    let config = w.config_text();
    assert!(!config.contains("guest"), "{config}");
    assert!(config.contains("token_id = "), "{config}");
    assert_eq!(w.token_files().len(), 1);
}

/// Stores `entries` (each a `[servers."URL"]` body) in the World's config.
fn write_servers(w: &World, entries: &[(&str, &str)]) {
    let text: String = entries
        .iter()
        .map(|(url, body)| format!("[servers.\"{url}\"]\n{body}\n\n"))
        .collect();
    std::fs::write(w.config_path(), text).unwrap();
}

const GUEST_BODY: &str = "username = \"\"\nguest = true";
const USER_BODY: &str = "username = \"admin\"\ntoken_id = 7";

#[test]
fn remote_sync_of_a_guest_server_says_sync_needs_a_user_without_asking_the_server() {
    let w = World::start_guest(Some(true), 60);
    // nothing listens here: any request would be a different error
    let url = "http://127.0.0.1:1";
    write_servers(&w, &[(url, GUEST_BODY)]);
    for args in [
        &["remote", "sync", "main"][..],
        &["remote", "sync", "main", "--server", url][..],
    ] {
        let out = w.run(args, None);
        assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
        let err = stderr(&out);
        assert!(err.contains("needs a User"), "{err}");
        assert!(
            err.contains(&format!("locate64 remote login {url}")),
            "{err}"
        );
        assert!(!err.contains("guest access is off"), "{err}");
    }
}

#[test]
fn the_default_server_of_remote_sync_is_the_only_signed_in_one() {
    let w = World::start_guest(Some(true), 60);
    let (guest, user) = ("http://127.0.0.1:1", "http://127.0.0.1:2");
    write_servers(&w, &[(guest, GUEST_BODY), (user, USER_BODY)]);
    let out = w.run(&["remote", "sync", "main"], None);
    // the signed-in one is picked; its token file is missing
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains(user), "{err}");
    assert!(!err.contains(guest), "{err}");
}

#[test]
fn the_default_server_of_remote_search_is_the_only_stored_one_else_the_only_signed_in_one() {
    let w = World::start_guest(Some(true), 60);
    let (a, b) = ("http://127.0.0.1:1", "http://127.0.0.1:2");
    // two guests: ambiguous, and both are named
    write_servers(&w, &[(a, GUEST_BODY), (b, GUEST_BODY)]);
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains("several Servers") && err.contains(a) && err.contains(b),
        "{err}"
    );
    assert!(err.contains("--server"), "{err}");
    // a guest and a signed-in Server: the signed-in one
    write_servers(&w, &[(a, GUEST_BODY), (b, USER_BODY)]);
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains(b) && !err.contains(a), "{err}");
    // several signed-out Servers, none a Guest: sign in
    let c = "http://127.0.0.1:3";
    write_servers(&w, &[(b, "username = \"x\""), (c, "username = \"y\"")]);
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("not signed in to any Server"),
        "{}",
        stderr(&out)
    );
    // none stored
    std::fs::write(w.config_path(), "").unwrap();
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("not signed in to any Server"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn the_certificate_hint_for_a_guest_server_names_login_guest() {
    let w = World::start_full(
        Tls::SelfSigned,
        Duration::from_secs(3600),
        0,
        Some(true),
        60,
    );
    let url = format!("https://127.0.0.1:{}", w.addr().port());
    write_servers(&w, &[(&url, GUEST_BODY)]);
    let out = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains(&format!("locate64 remote login {url} --guest")),
        "{err}"
    );
}

/// A Server that is healthy but answers everything else with `reply`.
fn server_info_answers(reply: &'static str) -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0u8; 4096];
            let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]);
            let out = if head.starts_with("GET /healthz") {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
            } else {
                reply.to_string()
            };
            let _ = stream.write_all(out.as_bytes());
        }
    });
    addr
}

#[test]
fn only_a_404_means_the_server_has_no_server_info() {
    let w = World::start_guest(Some(true), 60);
    let cases = [
        (
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "no server-info",
        ),
        (
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "try again in 7 s",
        ),
        (
            "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "500",
        ),
    ];
    for (reply, expected) in cases {
        let addr = server_info_answers(reply);
        let url = format!("http://{addr}");
        let out = w.run(&["remote", "login", &url, "--guest"], None);
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
        let err = stderr(&out);
        assert!(err.contains(expected), "{expected}: {err}");
        if expected != "no server-info" {
            assert!(!err.contains("no server-info"), "{err}");
        }
    }
}

#[test]
fn login_as_guest_pins_a_self_signed_certificate_only_after_the_fingerprint_is_confirmed() {
    let w = World::start_full(
        Tls::SelfSigned,
        Duration::from_secs(3600),
        0,
        Some(true),
        60,
    );
    w.allow_guest_main();
    let url = format!("https://127.0.0.1:{}", w.addr().port());
    // a script has nobody to ask: nothing is pinned or stored
    let out = w.run(&["remote", "login", &url, "--guest"], None);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("--fingerprint"), "{}", stderr(&out));
    assert!(!w.config_text().contains("[servers"));

    let fingerprint = w.fingerprint();
    let out = w.run(
        &[
            "remote",
            "login",
            &url,
            "--guest",
            "--fingerprint",
            &fingerprint,
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let config = w.config_text();
    assert!(config.contains("guest = true"), "{config}");
    assert!(
        config.contains(&format!("tls_fingerprint = \"{fingerprint}\"")),
        "{config}"
    );
    let search = w.run(&["remote", "search", "mkv"], None);
    assert_eq!(search.status.code(), Some(0), "{}", stderr(&search));
}

/// A client home for `remote list`: only a config directory; nothing
/// listens at the stored URLs, so any request would show up as a failure.
struct ListHome {
    dir: TempDir,
}

/// Nothing listens on port 1.
const REFUSING: &str = "http://127.0.0.1:1";

impl ListHome {
    fn with_servers(entries: &[(&str, &str)]) -> ListHome {
        let home = ListHome {
            dir: TempDir::new().unwrap(),
        };
        let text: String = entries
            .iter()
            .map(|(url, body)| format!("[servers.\"{url}\"]\n{body}\n\n"))
            .collect();
        std::fs::write(home.config_path(), text).unwrap();
        home
    }

    fn config_path(&self) -> PathBuf {
        self.dir.path().join("config.toml")
    }

    fn list(&self) -> Output {
        let d = self.dir.path();
        Command::new(env!("CARGO_BIN_EXE_locate64"))
            .arg("--config")
            .arg(self.config_path())
            .arg("--data-dir")
            .arg(d.join("data"))
            .args(["remote", "list"])
            .env("LOCATE64_DATA_DIR", d.join("data"))
            .env("LOCATE64_RUNTIME_DIR", d.join("run"))
            .env("LOCATE64_SYNC_DIR", d.join("sync"))
            .env("XDG_DATA_HOME", d.join("xdg-data"))
            .env("XDG_CONFIG_HOME", d.join("xdg-config"))
            .env("XDG_CACHE_HOME", d.join("xdg-cache"))
            .env("XDG_RUNTIME_DIR", d.join("xdg-run"))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

/// The cells of a `remote list` line, split on runs of two or more spaces,
/// with the offset each starts at; a default marker is not a cell.
fn cells(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    let mut end = 0;
    let mut spaces = 0;
    for (i, ch) in line.char_indices() {
        // the marker column counts as blank
        let blank = ch == ' ' || (i == 0 && ch == '*');
        if blank {
            spaces += 1;
            if let (2, Some(s)) = (spaces, start) {
                start = None;
                out.push((s, &line[s..end]));
            }
        } else {
            spaces = 0;
            start.get_or_insert(i);
            end = i + ch.len_utf8();
        }
    }
    if let Some(s) = start {
        out.push((s, &line[s..end]));
    }
    out
}

fn values(line: &str) -> Vec<&str> {
    cells(line).into_iter().map(|(_, c)| c).collect()
}

/// Every row's cells start where the header's do.
fn assert_aligned(lines: &[&str]) {
    let header: Vec<usize> = cells(lines[0]).iter().map(|(o, _)| *o).collect();
    for line in &lines[1..] {
        let row: Vec<usize> = cells(line).iter().map(|(o, _)| *o).collect();
        assert_eq!(row, header, "{line:?} is not aligned with {:?}", lines[0]);
    }
}

#[test]
fn remote_list_prints_one_row_per_stored_server_in_url_order_and_marks_the_search_default() {
    let (a, b, c) = (
        "http://127.0.0.1:1",
        "http://127.0.0.1:2",
        "http://127.0.0.1:3",
    );
    let pin = "AB:".repeat(31) + "AB";
    let pinned = format!("username = \"carol\"\ntoken_id = 42\ntls_fingerprint = \"{pin}\"");
    // written out of order on purpose
    let home = ListHome::with_servers(&[(c, GUEST_BODY), (b, "username = \"bob\""), (a, &pinned)]);
    let out = home.list();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert_eq!(
        values(lines[0]),
        ["SERVER", "USER", "STATE", "CERT", "SYNCED"]
    );
    assert_eq!(values(lines[1]), [a, "carol", "signed in", "pinned", "-"]);
    assert_eq!(values(lines[2]), [b, "bob", "signed out", "system", "-"]);
    assert_eq!(values(lines[3]), [c, "-", "guest", "system", "-"]);
    assert_aligned(&lines);
    // several Servers, only `a` signed in: the one `remote search` picks
    assert!(lines[1].starts_with('*'), "{text}");
    assert!(!lines[2].starts_with('*') && !lines[3].starts_with('*'));
    // no secret
    assert!(!text.contains("AB:AB") && !text.contains("42"), "{text}");
}

#[test]
fn remote_list_marks_nothing_when_search_would_refuse_to_pick_and_shows_synced_databases() {
    let (a, b) = ("http://127.0.0.1:1", "http://127.0.0.1:2");
    let synced =
        format!("{USER_BODY}\n\n[servers.\"{a}\".synced.main]\n\n[servers.\"{a}\".synced.docs]");
    let home = ListHome::with_servers(&[(a, &synced), (b, USER_BODY)]);
    let out = home.list();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.lines().all(|l| !l.starts_with('*')), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(values(lines[1]).last(), Some(&"docs,main"), "{text}");
    assert_aligned(&lines);
}

#[test]
fn remote_list_gives_a_single_stored_server_the_marker_whether_signed_out_or_guest() {
    for body in ["username = \"bob\"", GUEST_BODY] {
        let home = ListHome::with_servers(&[(REFUSING, body)]);
        let out = home.list();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let text = stdout(&out);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[1].starts_with('*'), "{text}");
        assert_aligned(&lines);
    }
}

#[test]
fn remote_list_with_nothing_stored_hints_on_stderr_and_a_bad_config_fails() {
    let home = ListHome::with_servers(&[]);
    let out = home.list();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "");
    let err = stderr(&out);
    assert!(
        err.contains("no Servers stored; run `locate64 remote login <url> --config"),
        "{err}"
    );
    std::fs::write(home.config_path(), "[servers\n").unwrap();
    let out = home.list();
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
}
