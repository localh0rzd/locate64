//! The Add Server dialog's page: the model's view of it as texts and flags.

use locate64_core::settings_window::{
    ConnectionFailure, Platform, Secret, ServerInfo, SettingsWindow, SettingsWindowEvent as Ev,
    SignInFailure,
};
use locate64_gui::settings_add_server::{connect_event, open_event, page};

const URL: &str = "http://h.test";

fn window() -> SettingsWindow {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::Opened);
    w.drain_commands();
    w
}

fn info(password: bool, sso: bool, guest_access: bool) -> ServerInfo {
    ServerInfo {
        guest_access,
        password,
        sso,
    }
}

#[test]
fn nothing_is_shown_until_the_dialog_is_opened() {
    let mut w = window();
    assert_eq!(page(&w.view()), None);
    w.send(open_event(""));
    let p = page(&w.view()).unwrap();
    assert_eq!(p.step, 0);
    assert_eq!(p.url_text, "");
    w.send(Ev::AddServerClosed);
    assert_eq!(page(&w.view()), None);
}

#[test]
fn an_opening_with_a_url_is_step_two_after_the_wait() {
    assert_eq!(open_event(""), Ev::AddServerOpened { url: None });
    let mut w = window();
    w.send(open_event(URL));
    let p = page(&w.view()).unwrap();
    assert_eq!((p.step, p.server.as_str()), (1, URL), "the visible wait");
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(info(true, false, false)),
    });
    let p = page(&w.view()).unwrap();
    assert_eq!(p.step, 2);
    assert!(p.password && !p.sso && !p.guest);
}

#[test]
fn connect_walks_the_steps_and_back_keeps_the_typed_url() {
    let mut w = window();
    w.send(open_event(""));
    w.send(Ev::ServerUrlEdited { text: URL.into() });
    w.send(connect_event(URL.into()));
    assert_eq!(page(&w.view()).unwrap().step, 1);
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Err(ConnectionFailure::Unreachable),
    });
    let p = page(&w.view()).unwrap();
    assert_eq!(p.step, 3);
    assert_eq!(p.reason, "Server unreachable.");
    w.send(Ev::AddServerBack);
    let p = page(&w.view()).unwrap();
    assert_eq!((p.step, p.url_text.as_str()), (0, URL));
}

#[test]
fn an_invalid_url_shows_its_error_on_step_one() {
    let mut w = window();
    w.send(open_event(""));
    w.send(connect_event("nope".into()));
    let p = page(&w.view()).unwrap();
    assert_eq!(p.step, 0);
    assert_eq!(p.url_error, "Not a valid http(s) URL.");
}

#[test]
fn a_failed_sign_in_shows_its_reason_and_the_form_is_free_again() {
    let mut w = window();
    w.send(open_event(""));
    w.send(connect_event(URL.into()));
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(info(true, true, true)),
    });
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    let p = page(&w.view()).unwrap();
    assert!(p.signing_in);
    assert_eq!(p.sign_in_label, "Signing in\u{2026}");
    w.send(Ev::SignInFailed {
        reason: SignInFailure::InvalidCredentials,
    });
    let p = page(&w.view()).unwrap();
    assert!(!p.signing_in);
    assert_eq!(p.sign_in_error, "Wrong user name or password.");
    assert_eq!(p.step, 2);
    assert!(p.password && p.sso && p.guest);
}

#[test]
fn the_sso_wait_has_its_text() {
    let mut w = window();
    w.send(open_event(""));
    w.send(connect_event(URL.into()));
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(info(false, true, false)),
    });
    w.send(Ev::SsoSignInSubmitted { url: URL.into() });
    let p = page(&w.view()).unwrap();
    assert!(p.sso_waiting);
    assert_eq!(p.waiting_text, "Waiting for the browser\u{2026}");
}
