//! The Server runs `cloudflared` for the Tunnel (ADR 0018, spec "cloudflared"):
//! a stand-in program records its arguments and environment and can exit,
//! hang or ignore the stop signal; the delays read the injected clock.
use locate64_server::ServerOptions;

#[cfg(unix)]
mod with_stand_in {
    use crate::support;
    use crate::test_log::LogCapture;

    use locate64_server::{
        CloudflaredSettings, ManualClock, Seed, Server, ServerOptions, TunnelSettings, TunnelState,
    };
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    const TOKEN: &str = "tunnel-token-do-not-log-4f9a";
    const START: u64 = 1_800_000_000;

    /// A shell script that plays cloudflared. It reads what to do from files next
    /// to it (`mode`, `version`, `lines`) and records each run: `args`, `env`
    /// and, last, its pid in `pids` (so a run is complete once its pid is there).
    struct StandIn {
        dir: tempfile::TempDir,
    }

    impl StandIn {
        fn new() -> StandIn {
            let dir = tempfile::tempdir().unwrap();
            let script = dir.path().join("cloudflared");
            std::fs::write(
                &script,
                r#"#!/bin/sh
dir=$(dirname "$0")
if [ "$1" = "--version" ]; then
  if [ -e "$dir/version-hangs" ]; then touch "$dir/version-asked"; exec sleep 600; fi
  cat "$dir/version"; exit 0
fi
mode=$(cat "$dir/mode")
# the signal handling is in place before the run is recorded: a test stops
# the program as soon as it sees the record
case "$mode" in
  trap-term) trap 'touch "$dir/got-term"; kill $sp; exit 0' TERM ;;
  ignore-term) trap '' TERM ;;
esac
printf '%s\n' "$@" > "$dir/args"
env > "$dir/env"
printf '%s\n' "$$" >> "$dir/pids"
cat "$dir/lines" >&2
case "$mode" in
  exit) exit 3 ;;
  trap-term) sleep 600 & sp=$!; wait $sp ;;
  *) exec sleep 600 ;;
esac
"#,
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            let s = StandIn { dir };
            s.set("mode", "run");
            s.set(
                "version",
                "cloudflared version 2026.12.0 (built 2026-12-01)\n",
            );
            s.set("lines", "");
            s
        }

        fn path(&self) -> String {
            self.dir.path().join("cloudflared").display().to_string()
        }

        fn set(&self, file: &str, text: &str) {
            std::fs::write(self.dir.path().join(file), text).unwrap();
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.dir.path().join(file)).unwrap_or_default()
        }

        fn pids(&self) -> Vec<i32> {
            self.read("pids")
                .lines()
                .map(|l| l.parse().unwrap())
                .collect()
        }

        fn args(&self) -> Vec<String> {
            self.read("args").lines().map(str::to_string).collect()
        }

        fn env_names(&self) -> Vec<String> {
            self.read("env")
                .lines()
                .filter_map(|l| l.split_once('=').map(|(k, _)| k.to_string()))
                .collect()
        }

        /// Waits until the stand-in has been started `n` times.
        async fn started(&self, n: usize) -> Vec<i32> {
            support::until(&format!("the stand-in started {n} times"), || async {
                self.pids().len() >= n
            })
            .await;
            self.pids()
        }
    }

    #[cfg(target_os = "linux")]
    fn alive(pid: i32) -> bool {
        // a zombie is gone as far as anyone is concerned
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| {
                s.rsplit_once(')')
                    .map(|(_, rest)| rest.trim_start().starts_with(|c| c != 'Z'))
            })
            .unwrap_or(false)
    }

    struct Tun {
        server: locate64_server::RunningServer,
        stand_in: StandIn,
        clock: Arc<ManualClock>,
        log: LogCapture,
        http: reqwest::Client,
        _state: tempfile::TempDir,
    }

    struct Opts {
        /// The program; `None` is the stand-in.
        program: Option<&'static str>,
        token: Option<&'static str>,
        admin_password: bool,
        grace: Duration,
        bind: std::net::SocketAddr,
        /// Settings of the stand-in before the Server starts.
        stand_in: fn(&StandIn),
    }

    impl Default for Opts {
        fn default() -> Self {
            Opts {
                program: None,
                token: Some(TOKEN),
                admin_password: true,
                grace: Duration::from_secs(5),
                bind: "127.0.0.1:0".parse().unwrap(),
                stand_in: |_| {},
            }
        }
    }

    async fn start(opts: Opts) -> Tun {
        let log = LogCapture::install();
        let stand_in = StandIn::new();
        (opts.stand_in)(&stand_in);
        let state = tempfile::tempdir().unwrap();
        let seed = Seed {
            admin_password: opts.admin_password.then(|| "adm1n-p4ss".to_string()),
            ..Seed::default()
        };
        let mut o = ServerOptions::new(state.path().to_path_buf(), seed);
        o.tunnel = TunnelSettings {
            token: opts.token.map(str::to_string),
            bind: opts.bind,
        };
        o.cloudflared = CloudflaredSettings {
            path: opts.program.map_or_else(|| stand_in.path(), str::to_string),
            status_poll: Duration::from_millis(20),
        };
        o.shutdown_grace = opts.grace;
        let clock = Arc::new(ManualClock::new(START));
        let server = Server::start_with_clock(o, clock.clone()).await.unwrap();
        Tun {
            server,
            stand_in,
            clock,
            log,
            http: reqwest::Client::new(),
            _state: state,
        }
    }

    impl Tun {
        async fn state_is(&self, what: &str, f: impl Fn(&TunnelState) -> bool) -> TunnelState {
            let mut last = TunnelState::Off;
            support::until(what, || {
                last = self.server.tunnel_state();
                let ok = f(&last);
                async move { ok }
            })
            .await;
            last
        }

        /// Waits for a failure with a next try and returns the delay it names.
        async fn next_delay(&self) -> u64 {
            let state = self
                .state_is("a failure with a next try", |s| {
                    matches!(
                        s,
                        TunnelState::Failed {
                            retry_at: Some(_),
                            ..
                        }
                    )
                })
                .await;
            let TunnelState::Failed {
                retry_at: Some(at), ..
            } = state
            else {
                unreachable!()
            };
            at - self.clock.now()
        }

        /// The delay of the failure showing now, if one shows.
        fn next_delay_now(&self) -> Option<u64> {
            match self.server.tunnel_state() {
                TunnelState::Failed {
                    retry_at: Some(at), ..
                } => at.checked_sub(self.clock.now()).filter(|d| *d > 0),
                _ => None,
            }
        }

        /// Waits out the delay of a failure (as the clock counts it).
        async fn wait_out(&self, delay: u64) {
            self.clock.advance(Duration::from_secs(delay));
        }
    }

    use locate64_server::Clock;

    /// Answers `GET /ready` on `port` as cloudflared's metrics server does:
    /// `(status, readyConnections)`.
    async fn metrics_server(port: u16, answer: Arc<(AtomicU32, AtomicU32, AtomicU32)>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                answer.2.fetch_add(1, Ordering::SeqCst);
                let (status, ready) = (
                    answer.0.load(Ordering::SeqCst),
                    answer.1.load(Ordering::SeqCst),
                );
                let body = json!({"status": status, "readyConnections": ready, "connectorId": "x"})
                    .to_string();
                let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
            }
        });
    }

    #[tokio::test]
    async fn cloudflared_gets_the_token_only_in_its_environment_and_no_self_update() {
        let t = start(Opts::default()).await;
        t.stand_in.started(1).await;
        let args = t.stand_in.args();
        assert_eq!(&args[..3], ["tunnel", "--no-autoupdate", "--metrics"]);
        let (host, port) = args[3].split_once(':').unwrap();
        assert_eq!(host, "127.0.0.1");
        assert!(port.parse::<u16>().unwrap() > 0);
        assert_eq!(
            &args[4..],
            ["--output", "json", "--grace-period", "5s", "run"]
        );
        assert!(args.iter().all(|a| !a.contains(TOKEN)), "{args:?}");

        let env = t.stand_in.read("env");
        assert!(env.lines().any(|l| l == format!("TUNNEL_TOKEN={TOKEN}")));
        // none of the Server's other variables (this test's own environment has
        // many, `CARGO_*` among them), only what a program needs to run
        const ALLOWED: &[&str] = &[
            "TUNNEL_TOKEN",
            "PATH",
            "HOME",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
            "all_proxy",
            // the stand-in's shell sets these itself
            "PWD",
            "SHLVL",
            "_",
            "OLDPWD",
        ];
        for name in t.stand_in.env_names() {
            assert!(
                ALLOWED.contains(&name.as_str()),
                "unexpected variable {name}"
            );
        }
        assert!(t.log.lines().iter().all(|l| !l.contains(TOKEN)));
    }

    #[tokio::test]
    async fn json_logs_are_asked_for_only_from_a_version_that_has_them() {
        for (version, json) in [
            ("cloudflared version 2025.6.1 (built 2025-06-01)\n", true),
            ("cloudflared version 2025.5.0 (built 2025-05-01)\n", false),
            ("cloudflared version 2024.12.2\n", false),
            ("something unexpected\n", false),
        ] {
            let t = start_with_version(version).await;
            t.stand_in.started(1).await;
            let args = t.stand_in.args();
            assert_eq!(
                args.windows(2).any(|w| w == ["--output", "json"]),
                json,
                "{version}: {args:?}"
            );
            assert_eq!(args.last().unwrap(), "run");
        }
    }

    async fn start_with_version(version: &'static str) -> Tun {
        // each case needs its own stand-in file content before the start
        thread_local!(static V: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") });
        V.set(version);
        start(Opts {
            stand_in: |s| V.with(|v| s.set("version", v.get())),
            ..Opts::default()
        })
        .await
    }

    #[tokio::test]
    async fn without_a_token_nothing_runs_and_the_state_is_off() {
        let t = start(Opts {
            token: None,
            ..Opts::default()
        })
        .await;
        assert_eq!(t.server.tunnel_state(), TunnelState::Off);
        assert!(t.stand_in.pids().is_empty());
    }

    #[tokio::test]
    async fn without_an_admin_password_nothing_starts_until_it_is_set() {
        let t = start(Opts {
            admin_password: false,
            ..Opts::default()
        })
        .await;
        assert_eq!(
            t.server.tunnel_state(),
            TunnelState::WaitingForAdminPassword
        );
        let line = t.log.line_containing("Admin password").await;
        assert!(line.contains("Tunnel"), "{line}");
        assert!(t.stand_in.pids().is_empty());

        let setup = t
            .log
            .lines()
            .iter()
            .find_map(|l| l.split_once(locate64_server::SETUP_TOKEN_PREFIX))
            .map(|(_, token)| token.trim().to_string())
            .unwrap();
        let r = t
            .http
            .post(format!(
                "http://{}/api/v1/setup/admin-password",
                t.server.addr()
            ))
            .json(&json!({"token": setup, "password": "a-new-password"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 204);
        // no restart: the same Server starts it
        t.stand_in.started(1).await;
        t.state_is("connecting", |s| *s == TunnelState::Connecting)
            .await;
    }

    #[tokio::test]
    async fn a_missing_program_is_logged_as_an_error_the_server_serves_on_and_retries_with_growing_delays()
     {
        let t = start(Opts {
            program: Some("/nonexistent/locate64-no-cloudflared"),
            ..Opts::default()
        })
        .await;
        let mut delays = Vec::new();
        for _ in 0..11 {
            let d = t.next_delay().await;
            delays.push(d);
            t.wait_out(d).await;
            // the next failure is a new one: wait for the state to change
            support::until("the retry", || async {
                !matches!(
                    t.server.tunnel_state(),
                    TunnelState::Failed { retry_at: Some(at), .. } if at <= t.clock.now()
                )
            })
            .await;
        }
        assert_eq!(delays, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
        let TunnelState::Failed { error, .. } = t.server.tunnel_state() else {
            panic!("{:?}", t.server.tunnel_state())
        };
        assert!(
            error.contains("/nonexistent/locate64-no-cloudflared"),
            "{error}"
        );
        // the way out is named: the seed file's setting
        assert!(error.contains("cloudflared_path = \"...\""), "{error}");
        let line = t.log.line_containing("locate64-no-cloudflared").await;
        assert!(line.contains("cloudflared"), "{line}");
        // the Server goes on serving
        let r = t
            .http
            .get(format!("http://{}/healthz", t.server.addr()))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
    }

    #[tokio::test]
    async fn an_exit_is_logged_with_cloudflareds_last_error_and_retried_from_one_second() {
        let t = start(Opts {
        stand_in: |s| {
            s.set("mode", "exit");
            s.set(
                "lines",
                "{\"level\":\"error\",\"message\":\"tunnel exploded\"}\n{\"level\":\"warn\",\"message\":\"later warning\"}\n",
            );
        },
        ..Opts::default()
    })
    .await;
        assert_eq!(t.next_delay().await, 1);
        let TunnelState::Failed { error, .. } = t.server.tunnel_state() else {
            panic!()
        };
        // the error line wins over the warning after it
        assert!(error.contains("tunnel exploded"), "{error}");
        assert!(!error.contains("later warning"), "{error}");
        assert!(error.contains("exit"), "{error}");
        t.log.line_containing("cloudflared exited").await;
        // not before its time
        assert_eq!(t.stand_in.pids().len(), 1);
        t.wait_out(1).await;
        t.stand_in.started(2).await;
    }

    #[tokio::test]
    async fn the_delay_resets_only_after_ten_minutes_of_running() {
        let t = start(Opts {
            stand_in: |s| s.set("mode", "exit"),
            ..Opts::default()
        })
        .await;
        // two quick exits: 1 s, then 2 s
        assert_eq!(t.next_delay().await, 1);
        t.wait_out(1).await;
        t.stand_in.started(2).await;
        assert_eq!(t.next_delay().await, 2);
        t.stand_in.set("mode", "run");
        t.wait_out(2).await;
        let pids = t.stand_in.started(3).await;
        // 599 s of running do not reset it: the next delay is 4 s
        t.clock.advance(Duration::from_secs(599));
        unsafe { libc::kill(pids[2], libc::SIGKILL) };
        assert_eq!(t.next_delay().await, 4);
        t.wait_out(4).await;
        let pids = t.stand_in.started(4).await;
        // 600 s do
        t.clock.advance(Duration::from_secs(600));
        unsafe { libc::kill(pids[3], libc::SIGKILL) };
        assert_eq!(t.next_delay().await, 1);
    }

    #[tokio::test]
    async fn the_state_follows_cloudflareds_ready_endpoint() {
        let t = start(Opts::default()).await;
        t.stand_in.started(1).await;
        let port: u16 = t.stand_in.args()[3]
            .rsplit_once(':')
            .unwrap()
            .1
            .parse()
            .unwrap();
        // nothing answers yet
        assert_eq!(t.server.tunnel_state(), TunnelState::Connecting);
        let answer = Arc::new((AtomicU32::new(503), AtomicU32::new(0), AtomicU32::new(0)));
        metrics_server(port, answer.clone()).await;
        // an answer of 503 is still connecting: wait for a few of them
        support::until("the Server asked /ready again", || async {
            answer.2.load(Ordering::SeqCst) >= 3
        })
        .await;
        assert_eq!(t.server.tunnel_state(), TunnelState::Connecting);
        answer.0.store(200, Ordering::SeqCst);
        answer.1.store(2, Ordering::SeqCst);
        t.state_is("connected", |s| *s == TunnelState::Connected)
            .await;
        answer.0.store(503, Ordering::SeqCst);
        answer.1.store(0, Ordering::SeqCst);
        t.state_is("connecting again", |s| *s == TunnelState::Connecting)
            .await;
    }

    #[tokio::test]
    async fn warnings_and_errors_reach_the_log_and_the_token_never_does() {
        let t = start(Opts {
            stand_in: |s| {
                s.set(
                    "lines",
                    &format!(
                        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n",
                        r#"{"level":"warn","message":"edge is slow"}"#,
                        r#"{"level":"error","message":"no route","error":"dial failed"}"#,
                        r#"{"level":"info","message":"routine chatter"}"#,
                        "2026-12-15T10:00:00Z WRN plain warning",
                        "2026-12-15T10:00:00Z ERR plain error",
                        "something unstructured",
                        r#"{"level":"warn","message":"token TOKEN was seen"}"#
                            .replace("TOKEN", TOKEN),
                    ),
                );
            },
            ..Opts::default()
        })
        .await;
        t.log.line_containing("token [redacted] was seen").await;
        let lines = t.log.lines();
        for expected in [
            "edge is slow",
            "no route",
            "dial failed",
            "plain warning",
            "plain error",
            "something unstructured",
        ] {
            assert!(
                lines.iter().any(|l| l.contains(expected)),
                "{expected} missing in {lines:?}"
            );
        }
        assert!(lines.iter().all(|l| !l.contains("routine chatter")));
        assert!(lines.iter().all(|l| !l.contains(TOKEN)), "{lines:?}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn shutdown_sends_a_stop_signal_and_waits_for_cloudflared() {
        let t = start(Opts {
            stand_in: |s| s.set("mode", "trap-term"),
            ..Opts::default()
        })
        .await;
        let pid = t.stand_in.started(1).await[0];
        let (stand_in, started) = (t.stand_in, Instant::now());
        t.server.shutdown().await;
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(stand_in.dir.path().join("got-term").exists());
        assert!(!alive(pid));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_cloudflared_that_ignores_the_stop_signal_is_killed_at_the_end_of_the_grace() {
        let t = start(Opts {
            stand_in: |s| s.set("mode", "ignore-term"),
            grace: Duration::from_millis(300),
            ..Opts::default()
        })
        .await;
        let pid = t.stand_in.started(1).await[0];
        let log = t.log;
        t.server.shutdown().await;
        assert!(!alive(pid));
        assert!(
            log.lines().iter().any(|l| l.contains("killing")),
            "{:?}",
            log.lines()
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn dropping_the_server_ends_cloudflared() {
        let t = start(Opts::default()).await;
        let pid = t.stand_in.started(1).await[0];
        drop(t.server);
        support::until("cloudflared ended", || async { !alive(pid) }).await;
    }

    #[tokio::test]
    async fn a_taken_tunnel_port_is_reported_and_retried_with_the_same_delays() {
        let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = holder.local_addr().unwrap();
        let t = start(Opts {
            bind,
            ..Opts::default()
        })
        .await;
        assert_eq!(t.server.tunnel_addr(), None);
        // the failure is read from the state, not from the log: the capture is
        // pinned to this thread, and a callsite another test registered first
        // can make a line vanish from it under load (the log line of a taken
        // port is checked by `tunnel::a_taken_tunnel_port_is_logged_...`)
        assert_eq!(t.next_delay().await, 1);
        let TunnelState::Failed { error, .. } = t.server.tunnel_state() else {
            panic!()
        };
        assert!(error.contains(&bind.to_string()), "{error}");
        t.wait_out(1).await;
        support::until("the second try", || async { t.next_delay_now() == Some(2) }).await;
        assert!(t.stand_in.pids().is_empty());
        // freed: the next try takes the port and starts cloudflared
        drop(holder);
        // A parallel test that forks a child holds a copy of the freed
        // socket until its exec, so a try may still find the port taken:
        // wait out every delay until cloudflared starts.
        support::until("cloudflared started once the port was free", || async {
            if let Some(delay) = t.next_delay_now() {
                t.wait_out(delay).await;
            }
            !t.stand_in.pids().is_empty()
        })
        .await;
        assert_eq!(t.server.tunnel_addr(), Some(bind));
        t.state_is("connecting", |s| *s == TunnelState::Connecting)
            .await;
    }

    #[tokio::test]
    async fn a_stop_during_the_version_check_ends_without_starting_cloudflared() {
        let t = start(Opts {
            stand_in: |s| s.set("version-hangs", ""),
            ..Opts::default()
        })
        .await;
        support::until("the version was asked", || async {
            t.stand_in.dir.path().join("version-asked").exists()
        })
        .await;
        let started = Instant::now();
        let stand_in = t.stand_in;
        t.server.shutdown().await;
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(stand_in.pids().is_empty());
    }
}

#[test]
fn the_program_comes_from_the_variable_or_the_seed_key_and_defaults_to_a_name_in_path() {
    let resolve = |seed: Option<&str>, path: Option<&'static str>| {
        ServerOptions::resolve(seed, &move |k| match k {
            "LOCATE64_DATA_DIR" => Some("/tmp/locate64-unused".to_string()),
            "LOCATE64_CLOUDFLARED_PATH" => path.map(str::to_string),
            _ => None,
        })
        .unwrap()
        .cloudflared
        .path
    };
    assert_eq!(resolve(None, None), "cloudflared");
    assert_eq!(
        resolve(Some("cloudflared_path = \"/opt/cf\""), None),
        "/opt/cf"
    );
    assert_eq!(
        resolve(Some("cloudflared_path = \"/opt/cf\""), Some("/usr/bin/cf2")),
        "/usr/bin/cf2"
    );
}
