//! The settings model and certificate pinning on first use: a Server whose
//! certificate fails verification is shown with its fingerprint and pinned
//! only after confirmation; a pinned Server that presents another certificate
//! is a hard stop until the user explicitly trusts the new one.
use locate64_core::settings_window::{
    ConnectionStatus, Platform, Secret, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev,
};
use locate64_core::{Config, Fingerprint, TokenStorage};

const URL: &str = "https://nas.example:8443";
const OTHER: &str = "https://other.example";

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

fn sign_in(w: &mut SettingsWindow, url: &str) {
    w.send(Ev::SignInSubmitted {
        url: url.into(),
        username: "alice".into(),
        password: Secret::new("hunter2"),
    });
}

fn signed_in(w: &mut SettingsWindow, url: &str) {
    w.send(Ev::SignInSucceeded {
        url: url.into(),
        username: "alice".into(),
        token_id: 7,
        token: Secret::new("l64_secret"),
    });
}

fn written(cmds: &[Cmd]) -> String {
    cmds.iter()
        .rev()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("a config write")
}

fn pin_in(text: &str, url: &str) -> Option<Fingerprint> {
    Config::parse_servers(text)
        .unwrap()
        .into_iter()
        .find(|s| s.url == url)
        .and_then(|s| s.tls_fingerprint)
}

/// A model with Server `URL` signed in and pinned to `fp(1)`.
fn pinned() -> SettingsWindow {
    let doc = format!(
        "[servers.\"{URL}\"]\nusername = \"alice\"\ntoken_id = 7\ntoken_storage = \"keychain\"\ntls_fingerprint = \"{}\"\n",
        fp(1)
    );
    window(&doc)
}

#[test]
fn an_untrusted_certificate_is_shown_for_confirmation_and_nothing_is_pinned_yet() {
    let mut w = window("");
    sign_in(&mut w, URL);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(9),
    });
    let view = w.view();
    let prompt = view.pending_certificate.expect("a confirmation is pending");
    assert_eq!(prompt.url, URL);
    assert_eq!(prompt.fingerprint, fp(9));
    assert!(!view.server_sign_in_pending);
    assert_eq!(view.server_sign_in_error, None);
    assert!(view.servers.is_empty());
    assert!(w.drain_commands().is_empty());
}

#[test]
fn confirming_pins_the_certificate_with_the_server_entry() {
    let mut w = window("");
    sign_in(&mut w, URL);
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(9),
    });
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp(9),
    });
    // the sign-in is retried, trusting exactly that certificate
    assert_eq!(
        w.drain_commands(),
        [Cmd::SignIn {
            url: URL.into(),
            username: "alice".into(),
            password: Secret::new("hunter2"),
            token_name: "locate64".into(),
            pin: Some(fp(9)),
        }]
    );
    let view = w.view();
    assert!(view.pending_certificate.is_none());
    assert!(view.server_sign_in_pending);

    signed_in(&mut w, URL);
    let cmds = w.drain_commands();
    let text = written(&cmds);
    assert_eq!(pin_in(&text, URL), Some(fp(9)));
    assert!(!text.contains("hunter2"));
    let view = w.view();
    assert_eq!(view.servers[0].pinned_fingerprint, Some(fp(9)));
    assert!(view.servers[0].signed_in);
}

#[test]
fn declining_pins_nothing_and_forgets_the_password() {
    let mut w = window("");
    sign_in(&mut w, URL);
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(9),
    });
    w.send(Ev::TrustCertificateDeclined);
    assert!(w.view().pending_certificate.is_none());
    assert!(w.view().servers.is_empty());
    // a confirmation that arrives late has nothing to confirm
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp(9),
    });
    assert!(w.drain_commands().is_empty());
    // nothing of the declined sign-in is left: a report that cannot belong
    // to a sign-in is ignored, and a later sign-in uses its own password
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(8),
    });
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp(8),
    });
    assert!(w.view().pending_certificate.is_none());
    assert!(w.drain_commands().is_empty());
    w.send(Ev::SignInSubmitted {
        url: OTHER.into(),
        username: "bob".into(),
        password: Secret::new("second"),
    });
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: OTHER.into(),
        fingerprint: fp(7),
    });
    w.send(Ev::TrustCertificateConfirmed {
        url: OTHER.into(),
        fingerprint: fp(7),
    });
    let cmds = w.drain_commands();
    let [
        Cmd::SignIn {
            username,
            password,
            pin: Some(pin),
            ..
        },
    ] = cmds.as_slice()
    else {
        panic!("expected one sign-in, got {cmds:?}");
    };
    assert_eq!((username.as_str(), password.expose()), ("bob", "second"));
    assert_eq!(*pin, fp(7));
}

#[test]
fn a_certificate_report_nobody_asked_for_is_ignored() {
    let mut w = window("");
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(9),
    });
    assert!(w.view().pending_certificate.is_none());
    // for another Server than the one being signed in to
    sign_in(&mut w, URL);
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: OTHER.into(),
        fingerprint: fp(9),
    });
    assert!(w.view().pending_certificate.is_none());
    assert!(w.view().server_sign_in_pending);
}

#[test]
fn a_publicly_trusted_certificate_needs_no_pin() {
    let mut w = window("");
    sign_in(&mut w, URL);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
    signed_in(&mut w, URL);
    let text = written(&w.drain_commands());
    assert_eq!(pin_in(&text, URL), None);
    assert!(!text.contains("tls_fingerprint"));
    let view = w.view();
    assert!(view.pending_certificate.is_none());
    assert_eq!(view.servers[0].pinned_fingerprint, None);
}

#[test]
fn later_requests_carry_the_pin() {
    let mut w = pinned();
    assert_eq!(w.view().servers[0].pinned_fingerprint, Some(fp(1)));
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::TestConnection {
            url: URL.into(),
            storage: TokenStorage::Keychain,
            pin: Some(fp(1)),
        }]
    );
    w.send(Ev::SignOutRequested { url: URL.into() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::RevokeToken {
            url: URL.into(),
            token_id: 7,
            storage: TokenStorage::Keychain,
            pin: Some(fp(1)),
        }]
    );
    let mut w = pinned();
    sign_in(&mut w, URL);
    let cmds = w.drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [Cmd::SignIn {
            pin: Some(p), ..
        }] if *p == fp(1)
    ));
}

#[test]
fn signing_in_again_keeps_the_stored_pin() {
    let mut w = pinned();
    sign_in(&mut w, URL);
    w.drain_commands();
    signed_in(&mut w, URL);
    let text = written(&w.drain_commands());
    assert_eq!(pin_in(&text, URL), Some(fp(1)));
}

#[test]
fn a_changed_certificate_is_a_hard_error_with_both_fingerprints() {
    let mut w = pinned();
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    let view = w.view();
    let server = &view.servers[0];
    let change = server.certificate_changed.as_ref().expect("hard error");
    assert_eq!(
        (change.pinned.clone(), change.presented.clone()),
        (fp(1), fp(2))
    );
    assert_eq!(server.connection, ConnectionStatus::Untested);
    assert!(!server.test_enabled);
    // still pinned to the old one until the user says otherwise
    assert_eq!(server.pinned_fingerprint, Some(fp(1)));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn no_request_is_sent_to_a_server_with_a_changed_certificate() {
    let mut w = pinned();
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    assert!(w.drain_commands().is_empty());

    sign_in(&mut w, URL);
    assert!(w.drain_commands().is_empty());
    let view = w.view();
    assert!(!view.server_sign_in_pending);
    assert_eq!(
        view.server_sign_in_error.unwrap().id,
        "settings-servers-error-certificate-changed"
    );

    // signing out does not call the Server: the token stays unrevoked, as
    // after any revoke that failed
    w.send(Ev::SignOutRequested { url: URL.into() });
    assert!(
        w.drain_commands()
            .iter()
            .all(|c| !matches!(c, Cmd::RevokeToken { .. }))
    );
    assert!(w.view().server_revoke_error.is_some());
    w.send(Ev::ProceedWithoutRevoking);
    let cmds = w.drain_commands();
    assert!(!written(&cmds).contains("token_id"));

    // another Server is not affected
    sign_in(&mut w, OTHER);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
}

#[test]
fn a_change_found_while_signing_in_ends_the_sign_in() {
    let mut w = pinned();
    sign_in(&mut w, URL);
    w.drain_commands();
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    let view = w.view();
    assert!(!view.server_sign_in_pending);
    assert!(view.servers[0].certificate_changed.is_some());
    assert_eq!(
        view.server_sign_in_error.unwrap().id,
        "settings-servers-error-certificate-changed"
    );
}

#[test]
fn a_change_found_while_revoking_counts_as_a_failed_revoke() {
    let mut w = pinned();
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    assert!(w.view().server_revoke_error.is_some());
    assert!(w.view().servers[0].certificate_changed.is_some());
}

#[test]
fn trusting_the_new_certificate_replaces_the_pin_and_lifts_the_block() {
    let mut w = pinned();
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    w.send(Ev::TrustNewCertificateRequested { url: URL.into() });
    let cmds = w.drain_commands();
    let text = written(&cmds);
    assert_eq!(pin_in(&text, URL), Some(fp(2)));
    // the rest of the entry is kept
    assert!(text.contains("token_id = 7"));
    let view = w.view();
    assert!(view.servers[0].certificate_changed.is_none());
    assert_eq!(view.servers[0].pinned_fingerprint, Some(fp(2)));

    w.send(Ev::TestConnectionRequested { url: URL.into() });
    assert_eq!(
        w.drain_commands(),
        [Cmd::TestConnection {
            url: URL.into(),
            storage: TokenStorage::Keychain,
            pin: Some(fp(2)),
        }]
    );
}

#[test]
fn trusting_a_new_certificate_needs_a_reported_change() {
    let mut w = pinned();
    w.send(Ev::TrustNewCertificateRequested { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().servers[0].pinned_fingerprint, Some(fp(1)));
}

#[test]
fn a_change_for_a_certificate_that_is_not_the_pinned_one_is_ignored() {
    let mut w = pinned();
    // the report must be about the stored pin
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(5),
        presented: fp(2),
    });
    assert!(w.view().servers[0].certificate_changed.is_none());
    w.send(Ev::CertificateChanged {
        url: OTHER.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    assert!(w.view().servers[0].certificate_changed.is_none());
}

#[test]
fn removing_a_server_deletes_its_synced_indexes_of_that_user_and_pin() {
    let mut w = pinned();
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: true,
    });
    w.drain_commands();
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let cmds = w.drain_commands();
    assert!(
        cmds.contains(&Cmd::DeleteSyncedIndexes {
            url: URL.into(),
            username: "alice".into(),
            pin: Some(fp(1)),
        }),
        "{cmds:?}"
    );
}
