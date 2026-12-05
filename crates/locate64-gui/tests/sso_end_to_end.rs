//! "Sign in with SSO" from the settings model down to a stored token: the
//! real model and host, an in-process Server, and the stub OIDC provider of
//! the Server's own tests. The "browser" is a thread that follows the
//! redirects by hand, approving the login at the provider as a person would.

#[path = "../../locate64-server/tests/support/oidc_stub.rs"]
mod oidc_stub;

use locate64_core::TokenStorage;
use locate64_core::settings_window::{
    Platform, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::secrets::SecretStore;
use locate64_gui::server::{HttpTransport, TokenStore};
use locate64_gui::settings::SettingsHost;
use locate64_server::{ManualClock, OidcSettings, Seed, SeedUser, Server, ServerOptions};
use oidc_stub::{CLIENT_ID, Granted, NOW, SECRET, Stub};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// A browser that signs in as the stub provider's user `alice`.
struct StubBrowser {
    stub: Arc<oidc_stub::StubState>,
    /// What the browser is told to do: how the trip ends.
    trip: Trip,
}

#[derive(Clone, Copy)]
enum Trip {
    /// Follow every redirect to the end.
    Complete,
    /// Never come back: the user leaves the tab.
    Abandon,
}

impl DesktopPlatform for StubBrowser {
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        if matches!(self.trip, Trip::Complete) {
            let (stub, url) = (self.stub.clone(), url.to_string());
            std::thread::spawn(move || browse(&stub, &url));
        }
        Ok(())
    }
}

/// The browser's trip: the Server's login, the provider (approving), the
/// Server's callback, then the loopback address of the desktop app.
fn browse(stub: &oidc_stub::StubState, login: &str) {
    locate64_client::install_default_crypto_provider();
    let browser = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let r = browser.get(login).send().unwrap();
    assert_eq!(r.status(), 303, "the login redirects to the provider");
    let binder = r.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let authorize = reqwest::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
    let asked: HashMap<_, _> = authorize.query_pairs().into_owned().collect();
    let code = format!("provider-code-{}", asked["state"]);
    stub.granted.lock().unwrap().insert(
        code.clone(),
        Granted {
            nonce: asked["nonce"].clone(),
            challenge: asked["code_challenge"].clone(),
        },
    );
    let mut callback = reqwest::Url::parse(login).unwrap();
    callback.set_path("/api/v1/oidc/callback");
    callback
        .query_pairs_mut()
        .clear()
        .append_pair("state", &asked["state"])
        .append_pair("code", &code);
    let r = browser
        .get(callback)
        .header("cookie", binder)
        .send()
        .unwrap();
    assert_eq!(r.status(), 303, "the callback hands back to the loopback");
    let back = r.headers()["location"].to_str().unwrap().to_string();
    assert!(back.starts_with("http://127.0.0.1:"), "{back}");
    let page = browser.get(back).send().unwrap();
    assert!(page.text().unwrap().contains("close this tab"));
}

struct World {
    // dropped last: the Server and the provider run on it
    runtime: tokio::runtime::Runtime,
    _server: locate64_server::RunningServer,
    stub: Stub,
    base: String,
    _state: tempfile::TempDir,
}

fn world() -> World {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let state = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(NOW));
    let (server, stub, base) = runtime.block_on(async {
        let (stub, issuer) = oidc_stub::start_plain_stub(
            clock.clone(),
            "https://files.example.test/api/v1/oidc/callback".into(),
            Some(SECRET),
        )
        .await;
        let server = Server::start_with_clock(
            ServerOptions {
                oidc: Some(OidcSettings {
                    issuer,
                    client_id: CLIENT_ID.into(),
                    client_secret: Some(SECRET.into()),
                    external_url: Some("https://files.example.test/".into()),
                    ..OidcSettings::default()
                }),
                ..ServerOptions::new(
                    state.path().to_path_buf(),
                    Seed {
                        admin_password: Some("pw".into()),
                        users: vec![SeedUser {
                            name: "alice".into(),
                            password: None,
                            disabled: Some(false),
                            rules: Some(vec![]),
                        }],
                        ..Seed::default()
                    },
                )
            },
            clock,
        )
        .await
        .unwrap();
        let base = format!("http://{}", server.addr());
        (server, stub, base)
    });
    World {
        runtime,
        _server: server,
        stub,
        base,
        _state: state,
    }
}

/// The model and the host, as the settings window runs them.
struct App {
    model: SettingsWindow,
    host: SettingsHost,
    secrets: Arc<SecretStore>,
    dir: tempfile::TempDir,
}

fn app(world: &World, trip: Trip, timeout: Duration) -> App {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(SecretStore::new(dir.path().into(), None));
    let host = SettingsHost::new(
        Box::new(HttpTransport::new()),
        secrets.clone(),
        dir.path().join("config.toml"),
    )
    .with_platform(Arc::new(StubBrowser {
        stub: world.stub.state.clone(),
        trip,
    }))
    .with_sso_timeout(timeout);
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
}

#[test]
fn sso_sign_in_ends_with_a_stored_token_and_a_server_entry() {
    let world = world();
    let mut app = app(&world, Trip::Complete, Duration::from_secs(30));
    app.model.send(Ev::SsoSignInSubmitted {
        url: world.base.clone(),
    });
    app.settle();

    let token = app
        .secrets
        .token(&world.base, TokenStorage::File)
        .expect("the token is stored");
    assert!(token.starts_with("l64_"), "{token}");
    assert!(app.config().contains(&world.base), "{}", app.config());
    assert!(app.model.view().server_sign_in_error.is_none());

    // and the stored token works against the Server
    let answers = app.host.execute(Cmd::TestConnection {
        url: world.base.clone(),
        storage: TokenStorage::File,
        pin: None,
    });
    let Some(Ev::ConnectionTested {
        result: Ok(info), ..
    }) = answers.into_iter().next()
    else {
        panic!("the stored token was refused");
    };
    assert_eq!(info.username, "alice");
    drop(world.runtime);
}

#[test]
fn a_user_who_never_returns_leaves_no_token_and_no_server_entry() {
    let world = world();
    let mut app = app(&world, Trip::Abandon, Duration::from_millis(300));
    // The user never returns: the clock jumps to the timeout.
    let clock = std::sync::Arc::new(locate64_gui::clock::ManualClock::new());
    clock.advance_waits_while(|| true);
    app.host = app.host.with_sso_clock(clock);
    app.model.send(Ev::SsoSignInSubmitted {
        url: world.base.clone(),
    });
    app.settle();

    assert!(app.secrets.token(&world.base, TokenStorage::File).is_none());
    assert!(!app.config().contains(&world.base));
    let error = app
        .model
        .view()
        .server_sign_in_error
        .expect("a reason is shown");
    assert_eq!(error.id, "settings-servers-error-sso-timed-out");
    drop(world.runtime);
}
