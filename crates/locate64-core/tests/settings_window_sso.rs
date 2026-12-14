//! The settings model and "Sign in with SSO": the host runs the OIDC flow in
//! the system browser with a loopback redirect and answers like a password
//! sign-in; cancelling or timing out leaves no Server entry and shows why.
use locate64_core::settings_window::{
    Platform, Secret, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
    SignInFailure,
};
use locate64_core::{Config, Fingerprint, TokenStorage};

const URL: &str = "https://nas.example:8443";

fn fp(byte: u8) -> Fingerprint {
    Fingerprint::parse(&format!("{byte:02x}").repeat(32)).unwrap()
}

fn window(doc: &str) -> SettingsWindow {
    SettingsWindow::new(
        doc,
        Platform {
            keychain: true,
            ..Platform::default()
        },
    )
    .unwrap()
}

fn sso(w: &mut SettingsWindow, url: &str) {
    w.send(Ev::SsoSignInSubmitted { url: url.into() });
}

fn signed_in(w: &mut SettingsWindow, url: &str) {
    w.send(Ev::SignInSucceeded {
        url: url.into(),
        username: "alice".into(),
        token_id: 7,
        token: Secret::new("l64_secret"),
    });
}

fn written(cmds: &[Cmd]) -> Option<String> {
    cmds.iter().rev().find_map(|c| match c {
        Cmd::WriteConfig { text, .. } => Some(text.clone()),
        _ => None,
    })
}

fn servers(text: &str) -> Vec<locate64_core::ServerDef> {
    Config::parse_servers(text).unwrap()
}

#[test]
fn signing_in_with_sso_asks_the_host_to_run_the_browser_flow() {
    let mut w = window("");
    sso(&mut w, "https://nas.example:8443/");
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    let Cmd::SsoSignIn {
        url,
        token_name,
        pin,
    } = &cmds[0]
    else {
        panic!("expected SsoSignIn, got {:?}", cmds[0]);
    };
    assert_eq!(url, "https://nas.example:8443");
    assert_eq!(
        token_name,
        locate64_core::settings_window::DEFAULT_TOKEN_NAME
    );
    assert_eq!(*pin, None);
    let view = w.view();
    assert!(view.server_sign_in_pending);
    assert!(!view.sign_in_enabled);
    assert!(view.servers.is_empty());
}

fn error_id(w: &SettingsWindow) -> Option<&'static str> {
    w.view().server_sign_in_error.map(|m| m.id)
}

#[test]
fn a_finished_sso_flow_stores_the_token_and_adds_the_server() {
    let mut w = window("");
    sso(&mut w, URL);
    w.drain_commands();
    signed_in(&mut w, URL);
    let cmds = w.drain_commands();
    assert!(
        cmds.contains(&Cmd::StoreSecret {
            url: URL.into(),
            token_id: 7,
            secret: Secret::new("l64_secret"),
            storage: TokenStorage::Keychain,
        }),
        "{cmds:?}"
    );
    let found = servers(&written(&cmds).expect("config written"));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].url, URL);
    assert_eq!(found[0].username, "alice");
    assert_eq!(found[0].token_id, Some(7));
    assert!(!w.view().server_sign_in_pending);
}

#[test]
fn an_sso_failure_leaves_no_server_entry_and_shows_why() {
    let cases = [
        (
            SignInFailure::Cancelled,
            "settings-servers-error-sso-cancelled",
        ),
        (
            SignInFailure::TimedOut,
            "settings-servers-error-sso-timed-out",
        ),
        (
            SignInFailure::SsoUnavailable,
            "settings-servers-error-sso-unavailable",
        ),
        (
            SignInFailure::SsoRefused,
            "settings-servers-error-sso-refused",
        ),
        (
            SignInFailure::Unreachable,
            "settings-servers-error-unreachable",
        ),
    ];
    for (reason, id) in cases {
        let mut w = window("");
        sso(&mut w, URL);
        w.drain_commands();
        w.send(Ev::SignInFailed { reason });
        let cmds = w.drain_commands();
        assert!(cmds.is_empty(), "{cmds:?}");
        let view = w.view();
        assert!(view.servers.is_empty());
        assert!(!view.server_sign_in_pending);
        assert!(view.sign_in_enabled);
        assert_eq!(error_id(&w), Some(id));
    }
}

#[test]
fn cancelling_stops_the_host_and_shows_a_reason_without_a_server_entry() {
    let mut w = window("");
    sso(&mut w, URL);
    w.drain_commands();
    w.send(Ev::SsoSignInCancelled);
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::CancelSsoSignIn { url: URL.into() }]
    );
    let view = w.view();
    assert!(view.servers.is_empty());
    assert!(!view.server_sign_in_pending);
    assert!(view.sign_in_enabled);
    assert_eq!(error_id(&w), Some("settings-servers-error-sso-cancelled"));
}

#[test]
fn an_answer_after_cancelling_is_ignored() {
    let mut w = window("");
    sso(&mut w, URL);
    w.drain_commands();
    w.send(Ev::SsoSignInCancelled);
    w.drain_commands();
    signed_in(&mut w, URL);
    // nothing is stored; a token it brought is thrown away
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| matches!(c, Cmd::DiscardToken { .. }))
    );
    assert!(w.view().servers.is_empty());
}

#[test]
fn cancelling_without_an_sso_sign_in_does_nothing() {
    let mut w = window("");
    w.send(Ev::SsoSignInCancelled);
    assert!(w.drain_commands().is_empty());
    assert_eq!(error_id(&w), None);
}

#[test]
fn an_sso_sign_in_cannot_start_while_another_is_pending() {
    let mut w = window("");
    sso(&mut w, URL);
    w.drain_commands();
    sso(&mut w, "https://other.example");
    assert!(w.drain_commands().is_empty());
}

#[test]
fn an_invalid_url_does_not_start_an_sso_sign_in() {
    let mut w = window("");
    sso(&mut w, "not a url");
    assert!(w.drain_commands().is_empty());
    assert!(w.view().server_url_error.is_some());
}

#[test]
fn an_untrusted_certificate_is_pinned_after_confirmation_and_the_flow_repeated() {
    let mut w = window("");
    sso(&mut w, URL);
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(0xab),
    });
    assert!(w.view().pending_certificate.is_some());
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp(0xab),
    });
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::SsoSignIn {
            url: URL.into(),
            token_name: locate64_core::settings_window::DEFAULT_TOKEN_NAME.into(),
            pin: Some(fp(0xab)),
        }]
    );
    signed_in(&mut w, URL);
    let cmds = w.drain_commands();
    let found = servers(&written(&cmds).unwrap());
    assert_eq!(found[0].tls_fingerprint, Some(fp(0xab)));
}

#[test]
fn a_signed_in_server_re_signs_in_with_its_pin_and_replaces_its_token() {
    let doc = format!(
        "[servers.\"{URL}\"]\nusername = \"alice\"\ntoken_id = 3\ntoken_storage = \"keychain\"\ntls_fingerprint = \"{}\"\n",
        fp(0x11)
    );
    let mut w = window(&doc);
    sso(&mut w, URL);
    let cmds = w.drain_commands();
    assert!(
        matches!(&cmds[0], Cmd::SsoSignIn { pin: Some(p), .. } if *p == fp(0x11)),
        "{cmds:?}"
    );
    signed_in(&mut w, URL);
    let cmds = w.drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::RevokeToken { token_id: 3, .. })),
        "{cmds:?}"
    );
}

#[test]
fn the_view_tells_an_sso_wait_from_a_password_one() {
    let mut w = window("");
    assert!(!w.view().server_sign_in_sso_pending);
    sso(&mut w, URL);
    let view = w.view();
    assert!(view.server_sign_in_pending && view.server_sign_in_sso_pending);
    w.send(Ev::SsoSignInCancelled);
    assert!(!w.view().server_sign_in_sso_pending);
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "alice".into(),
        password: Secret::new("pw"),
    });
    let view = w.view();
    assert!(view.server_sign_in_pending && !view.server_sign_in_sso_pending);
}
