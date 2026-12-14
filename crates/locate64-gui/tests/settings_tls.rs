//! The settings host against a real Server that speaks TLS with its own
//! self-signed certificate: an untrusted certificate is reported with its
//! fingerprint for confirmation, a confirmed pin signs in, and another
//! certificate than the pinned one is a hard error.

use locate64_core::settings_window::{
    ConnectionFailure, Platform, Secret, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev,
};
use locate64_core::{Fingerprint, TokenStorage};
use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::{HttpTransport, Method, Request, TokenStore, Transport, TransportError};
use locate64_gui::settings::SettingsHost;
use locate64_server::{ManualClock, Seed, Server, ServerOptions, Tls};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

struct World {
    // dropped last: the Server runs on it
    runtime: tokio::runtime::Runtime,
    _server: locate64_server::RunningServer,
    /// `https://127.0.0.1:port`
    url: String,
    /// The fingerprint the Server logged for its certificate.
    fingerprint: Fingerprint,
    _state: tempfile::TempDir,
}

fn world() -> World {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = tempfile::tempdir().unwrap();
    let logged = crate::test_log::LogCapture::install();
    let mut options = ServerOptions::new(
        state.path().to_path_buf(),
        Seed {
            admin_password: Some("pw".into()),
            ..Seed::default()
        },
    );
    options.tls = Tls::SelfSigned;
    let server = runtime
        .block_on(Server::start_with_clock(
            options,
            Arc::new(ManualClock::new(1_700_000_000)),
        ))
        .unwrap();
    let fingerprint = logged
        .lines()
        .iter()
        .find_map(|l| l.strip_prefix("TLS certificate SHA-256 fingerprint: "))
        .map(|f| Fingerprint::parse(f.trim()).unwrap())
        .expect("the Server logs its fingerprint");
    let url = format!("https://{}", server.addr());
    World {
        runtime,
        _server: server,
        url,
        fingerprint,
        _state: state,
    }
}

/// A browser that must not be opened.
struct NoBrowser;

impl DesktopPlatform for NoBrowser {
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn open_url(&self, _: &str) -> Result<(), PlatformError> {
        panic!("the browser opens only after the Server is trusted")
    }
}

struct App {
    model: SettingsWindow,
    host: SettingsHost,
    secrets: Arc<SecretStore>,
    dir: tempfile::TempDir,
}

fn app() -> App {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(SecretStore::new(dir.path().into(), None));
    let host = SettingsHost::new(
        Box::new(HttpTransport::new()),
        secrets.clone(),
        dir.path().join("config.toml"),
    )
    .with_platform(Arc::new(NoBrowser))
    .with_sso_timeout(Duration::from_secs(5));
    App {
        model: SettingsWindow::new("", Platform::default()).unwrap(),
        host,
        secrets,
        dir,
    }
}

impl App {
    /// Runs commands and feeds their answers back until the model is idle.
    fn settle(&mut self) {
        loop {
            let commands = self.model.drain_commands();
            if commands.is_empty() {
                return;
            }
            for command in commands {
                for event in self.host.execute(command) {
                    self.model.send(event);
                }
            }
        }
    }

    fn config(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("config.toml")).unwrap_or_default()
    }

    fn sign_in(&mut self, url: &str) {
        self.model.send(Ev::SignInSubmitted {
            url: url.into(),
            username: "admin".into(),
            password: Secret::new("pw"),
        });
        self.settle();
    }
}

fn other_pin() -> Fingerprint {
    Fingerprint::parse(&"cd".repeat(32)).unwrap()
}

#[test]
fn an_untrusted_certificate_is_offered_for_confirmation_with_its_fingerprint() {
    let world = world();
    let mut app = app();
    app.sign_in(&world.url);
    let prompt = app
        .model
        .view()
        .pending_certificate
        .expect("the certificate is shown for confirmation");
    assert_eq!(prompt.url, world.url);
    assert_eq!(prompt.fingerprint, world.fingerprint);
    assert!(
        app.config().is_empty(),
        "nothing is stored before the user confirms"
    );
    assert!(app.model.view().server_sign_in_error.is_none());
    drop(world.runtime);
}

#[test]
fn confirming_the_fingerprint_signs_in_and_pins_the_certificate() {
    let world = world();
    let mut app = app();
    app.sign_in(&world.url);
    app.model.send(Ev::TrustCertificateConfirmed {
        url: world.url.clone(),
        fingerprint: world.fingerprint.clone(),
    });
    app.settle();
    assert!(app.model.view().server_sign_in_error.is_none());
    let token = app
        .secrets
        .token(&world.url, TokenStorage::File)
        .expect("the token is stored");
    assert!(token.starts_with("l64_"), "{token}");
    assert!(
        app.config().contains(&world.fingerprint.to_string()),
        "{}",
        app.config()
    );
    assert_eq!(
        app.model.view().servers[0].pinned_fingerprint,
        Some(world.fingerprint.clone())
    );

    // later requests carry the pin and work
    let answers = app.host.execute(Cmd::TestConnection {
        url: world.url.clone(),
        storage: TokenStorage::File,
        pin: Some(world.fingerprint.clone()),
    });
    let [
        Ev::ConnectionTested {
            result: Ok(info), ..
        },
    ] = answers.as_slice()
    else {
        panic!("{answers:?}");
    };
    assert_eq!(info.username, "admin");
    drop(world.runtime);
}

#[test]
fn another_certificate_than_the_pinned_one_is_a_hard_error_for_every_pinned_call() {
    let world = world();
    let pin = other_pin();
    let host = app().host;
    let changed = Ev::CertificateChanged {
        url: world.url.clone(),
        pinned: pin.clone(),
        presented: world.fingerprint.clone(),
    };
    for command in [
        Cmd::SignIn {
            url: world.url.clone(),
            username: "admin".into(),
            password: Secret::new("pw"),
            token_name: "t".into(),
            pin: Some(pin.clone()),
        },
        Cmd::SsoSignIn {
            url: world.url.clone(),
            token_name: "t".into(),
            pin: Some(pin.clone()),
        },
        Cmd::LookUpServerInfo {
            url: world.url.clone(),
            pin: Some(pin.clone()),
        },
        Cmd::ConnectAsGuest {
            url: world.url.clone(),
            pin: Some(pin.clone()),
        },
        Cmd::TestGuestConnection {
            url: world.url.clone(),
            pin: Some(pin.clone()),
        },
    ] {
        assert_eq!(
            host.execute(command.clone()),
            vec![changed.clone()],
            "{command:?}"
        );
    }
    drop(world.runtime);
}

#[test]
fn a_server_lookup_and_a_guest_connection_report_an_untrusted_certificate_too() {
    let world = world();
    let host = app().host;
    let untrusted = Ev::CertificateUntrusted {
        url: world.url.clone(),
        fingerprint: world.fingerprint.clone(),
    };
    for command in [
        Cmd::LookUpServerInfo {
            url: world.url.clone(),
            pin: None,
        },
        Cmd::ConnectAsGuest {
            url: world.url.clone(),
            pin: None,
        },
        Cmd::SsoSignIn {
            url: world.url.clone(),
            token_name: "t".into(),
            pin: None,
        },
    ] {
        assert_eq!(
            host.execute(command.clone()),
            vec![untrusted.clone()],
            "{command:?}"
        );
    }
    // a connection test never prompts: the Server just is not reachable
    let answers = host.execute(Cmd::TestGuestConnection {
        url: world.url.clone(),
        pin: None,
    });
    assert_eq!(
        answers,
        vec![Ev::GuestConnectionTested {
            url: world.url.clone(),
            result: Err(ConnectionFailure::Unreachable),
        }]
    );
    drop(world.runtime);
}

#[test]
fn the_pin_is_used_for_server_calls_that_carry_one() {
    let world = world();
    let host = app().host;
    let answers = host.execute(Cmd::LookUpServerInfo {
        url: world.url.clone(),
        pin: Some(world.fingerprint.clone()),
    });
    let [Ev::ServerInfoReceived { result: Ok(_), .. }] = answers.as_slice() else {
        panic!("{answers:?}");
    };
    drop(world.runtime);
}

#[test]
fn the_transport_pins_per_request_and_by_origin() {
    let world = world();
    let get = |transport: &HttpTransport, pin: Option<&Fingerprint>| {
        let mut request = Request::new(
            Method::Get,
            format!("{}/api/v1/version", world.url),
            Duration::from_secs(10),
        );
        if let Some(pin) = pin {
            request = request.pinned(pin.clone());
        }
        transport.send(&request).map(|r| r.status)
    };
    let plain = HttpTransport::new();
    assert_eq!(get(&plain, Some(&world.fingerprint)).unwrap(), 200);
    assert!(get(&plain, None).is_err());
    assert!(get(&plain, Some(&other_pin())).is_err());

    // the search window pins the Servers of its config once
    let by_origin =
        HttpTransport::new().with_pins([(world.url.clone(), world.fingerprint.clone())]);
    assert_eq!(get(&by_origin, None).unwrap(), 200);
    drop(world.runtime);
}

fn version_request(url: &str) -> Request {
    Request::new(
        Method::Get,
        format!("{url}/api/v1/version"),
        Duration::from_secs(10),
    )
}

/// `url` with its host replaced by `localhost`: another TLS server name for
/// the same listener.
fn as_localhost(url: &str) -> String {
    url.replace("127.0.0.1", "localhost")
}

#[test]
fn concurrent_requests_to_two_ports_of_one_host_each_report_their_own_certificate() {
    let (a, b) = (world(), world());
    assert_ne!(a.fingerprint, b.fingerprint);
    let (url_a, url_b) = (a.url.clone(), b.url.clone());
    let transport = Arc::new(HttpTransport::new());
    let run = |url: String, expected: Fingerprint| {
        let transport = transport.clone();
        std::thread::spawn(move || {
            for _ in 0..25 {
                match transport.send(&version_request(&url)) {
                    Err(TransportError::Untrusted { fingerprint }) => {
                        assert_eq!(fingerprint, expected, "{url}")
                    }
                    other => panic!("{url}: {other:?}"),
                }
            }
        })
    };
    let threads: Vec<_> = (0..3)
        .flat_map(|_| {
            [
                run(url_a.clone(), a.fingerprint.clone()),
                run(url_b.clone(), b.fingerprint.clone()),
            ]
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}

#[test]
fn a_pin_is_for_its_origin_only() {
    let (a, b) = (world(), world());
    let transport = HttpTransport::new().with_pins([(a.url.clone(), a.fingerprint.clone())]);
    assert_eq!(
        transport.send(&version_request(&a.url)).unwrap().status,
        200
    );
    // another port of the same host
    assert_eq!(
        transport.send(&version_request(&b.url)),
        Err(TransportError::Untrusted {
            fingerprint: b.fingerprint.clone()
        })
    );
    // another host of the same port
    assert_eq!(
        transport.send(&version_request(&as_localhost(&a.url))),
        Err(TransportError::Untrusted {
            fingerprint: a.fingerprint.clone()
        })
    );
}

#[test]
fn a_streamed_request_reports_a_changed_certificate_too() {
    let world = world();
    let transport = HttpTransport::new();
    let cancel = locate64_gui::server::CancelSignal::default();
    let stream = |pin: Fingerprint| {
        transport.send_streaming(
            &version_request(&world.url).pinned(pin),
            &cancel,
            &mut |_| true,
        )
    };
    assert!(matches!(
        stream(world.fingerprint.clone()),
        Ok(locate64_gui::server::StreamReply::Json(r)) if r.status == 200
    ));
    assert_eq!(
        stream(other_pin()),
        Err(TransportError::Changed {
            pinned: other_pin(),
            presented: world.fingerprint.clone()
        })
    );
}

#[test]
fn a_refused_connection_is_not_blamed_on_tls() {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let transport = HttpTransport::new();
    let Err(TransportError::Failed(message)) =
        transport.send(&version_request(&format!("https://127.0.0.1:{port}")))
    else {
        panic!("expected a plain failure");
    };
    assert!(!message.contains("TLS"), "{message}");
}

#[test]
fn an_answer_over_the_limit_is_too_large_over_tls_as_well() {
    let world = world();
    let transport = HttpTransport::new();
    let request = version_request(&world.url)
        .pinned(world.fingerprint.clone())
        .max_body(2);
    assert_eq!(
        transport.send_bytes(&request),
        Err(TransportError::TooLarge)
    );
}

#[test]
fn an_unused_token_is_discarded_over_the_pin_last_used_unless_the_pin_is_gone() {
    let world = world();
    let host = app().host;
    let mint = || {
        let answers = host.execute(Cmd::SignIn {
            url: world.url.clone(),
            username: "admin".into(),
            password: Secret::new("pw"),
            token_name: "t".into(),
            pin: Some(world.fingerprint.clone()),
        });
        let [
            Ev::SignInSucceeded {
                token_id, token, ..
            },
        ] = answers.as_slice()
        else {
            panic!("{answers:?}");
        };
        host.execute(Cmd::StoreSecret {
            url: world.url.clone(),
            token_id: *token_id,
            secret: Secret::new(token.expose()),
            storage: TokenStorage::File,
        });
        (*token_id, Secret::new(token.expose()))
    };
    let works = || {
        let answers = host.execute(Cmd::TestConnection {
            url: world.url.clone(),
            storage: TokenStorage::File,
            pin: Some(world.fingerprint.clone()),
        });
        matches!(
            answers.as_slice(),
            [Ev::ConnectionTested { result: Ok(_), .. }]
        )
    };

    // the pin the host remembers reaches the Server: the token is revoked
    let (id, token) = mint();
    assert!(works());
    host.discard_token(&world.url, id, &token);
    assert!(!works(), "the token was revoked");

    // the model stopped pinning the Server: nothing is trusted, nothing is sent
    let (id, token) = mint();
    host.execute(Cmd::TestGuestConnection {
        url: world.url.clone(),
        pin: None,
    });
    host.discard_token(&world.url, id, &token);
    assert!(works(), "the token was not revoked");
}

#[test]
fn a_changed_certificate_on_a_web_links_call_is_reported_not_swallowed() {
    let world = world();
    let pin = other_pin();
    let app = app();
    app.secrets
        .write(&world.url, "tok", TokenStorage::File)
        .unwrap();
    let changed = Ev::CertificateChanged {
        url: world.url.clone(),
        pinned: pin.clone(),
        presented: world.fingerprint.clone(),
    };
    for command in [
        Cmd::LoadWebLinks {
            server: world.url.clone(),
            storage: TokenStorage::File,
            pin: Some(pin.clone()),
        },
        Cmd::StoreAdminWebLinks {
            server: world.url.clone(),
            storage: TokenStorage::File,
            pin: Some(pin.clone()),
            links: vec![],
        },
        Cmd::StoreOwnWebLinks {
            server: world.url.clone(),
            storage: TokenStorage::File,
            pin: Some(pin.clone()),
            links: vec![],
        },
    ] {
        assert_eq!(
            app.host.execute(command.clone()),
            vec![changed.clone()],
            "{command:?}"
        );
    }
    drop(world.runtime);
}

#[test]
fn a_pin_changed_while_running_is_used_by_the_next_request() {
    let world = world();
    let transport = HttpTransport::new();
    assert!(transport.send(&version_request(&world.url)).is_err());
    transport.set_pins([(world.url.clone(), world.fingerprint.clone())]);
    assert_eq!(
        transport.send(&version_request(&world.url)).unwrap().status,
        200
    );
    // a pin taken away (the Server signed out) trusts the system roots again
    transport.set_pins([]);
    assert!(transport.send(&version_request(&world.url)).is_err());
}
