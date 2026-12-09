//! The certificate prompts of the Servers section: what the window shows for
//! the model's pending confirmation and changed-certificate error, and the
//! model events their buttons stand for.

use locate64_core::Fingerprint;
use locate64_core::settings_window::{
    Platform, Secret, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_gui::settings_certificates::{
    certificate_prompt, changed_notice, confirmed_event, declined_event, trust_new_event,
};

const URL: &str = "https://nas.example:8443";

fn fp(byte: u8) -> Fingerprint {
    Fingerprint::parse(&format!("{byte:02x}").repeat(32)).unwrap()
}

fn prompting() -> SettingsWindow {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "alice".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(0xab),
    });
    w
}

#[test]
fn nothing_is_shown_without_a_pending_certificate() {
    let w = SettingsWindow::new("", Platform::default()).unwrap();
    assert_eq!(certificate_prompt(&w.view()), None);
    assert_eq!(confirmed_event(&w.view()), None);
}

#[test]
fn a_pending_certificate_shows_its_url_and_fingerprint() {
    let w = prompting();
    let p = certificate_prompt(&w.view()).expect("a prompt");
    assert_eq!(p.url, URL);
    assert_eq!(p.fingerprint, "AB:".repeat(31) + "AB");
    assert!(p.text.contains(URL), "{}", p.text);
}

#[test]
fn confirm_pins_exactly_the_shown_certificate_and_retries_the_sign_in() {
    let mut w = prompting();
    let ev = confirmed_event(&w.view()).expect("an event");
    assert_eq!(
        ev,
        Ev::TrustCertificateConfirmed {
            url: URL.into(),
            fingerprint: fp(0xab)
        }
    );
    w.send(ev);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: Some(p), .. }] if *p == fp(0xab)
    ));
    assert_eq!(certificate_prompt(&w.view()), None);
}

#[test]
fn cancel_declines_and_closes_the_prompt() {
    let mut w = prompting();
    w.send(declined_event());
    assert_eq!(certificate_prompt(&w.view()), None);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_add_server_lookup_prompts_and_confirm_looks_up_with_the_pin() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp(0xcd),
    });
    let p = certificate_prompt(&w.view()).expect("a prompt");
    assert_eq!(p.url, URL);
    w.send(confirmed_event(&w.view()).unwrap());
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { pin: Some(p), .. }] if *p == fp(0xcd)
    ));
}

#[test]
fn a_changed_certificate_is_shown_until_the_new_one_is_trusted() {
    let doc = format!(
        "[servers.\"{URL}\"]\nusername = \"alice\"\ntoken_id = 7\ntoken_storage = \"file\"\ntls_fingerprint = \"{}\"\n",
        fp(1)
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    assert_eq!(
        changed_notice(w.view().servers[0].certificate_changed.as_ref()),
        ""
    );
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp(1),
        presented: fp(2),
    });
    let view = w.view();
    let notice = changed_notice(view.servers[0].certificate_changed.as_ref());
    assert!(notice.contains(&fp(1).to_string()), "{notice}");
    assert!(notice.contains(&fp(2).to_string()), "{notice}");

    w.send(trust_new_event(URL));
    let view = w.view();
    assert_eq!(
        changed_notice(view.servers[0].certificate_changed.as_ref()),
        ""
    );
    assert_eq!(view.servers[0].pinned_fingerprint, Some(fp(2)));
}
