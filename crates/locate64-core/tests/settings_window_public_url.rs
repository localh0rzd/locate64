//! The Admin's Public URL field (ADR 0017) in the settings model: reading it,
//! setting it, what the Server refuses, and following `config_changed`.

use locate64_core::settings_window::{
    AdminAction, AdminFailure, AdminOutcome, AdminServerView, Platform, PublicUrlAction,
    ServerConfigPart, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn admin() -> SettingsWindow {
    SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap()
}

fn view(w: &SettingsWindow) -> locate64_core::settings_window::PublicUrlView {
    let v: AdminServerView = w.view().admin.unwrap().servers.into_iter().next().unwrap();
    v.public_url
}

fn public_url_requests(cmds: &[Cmd]) -> Vec<AdminAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.clone()),
            _ => None,
        })
        .filter(|a| matches!(a, AdminAction::PublicUrl(_)))
        .collect()
}

fn answer(
    w: &mut SettingsWindow,
    action: &AdminAction,
    result: Result<AdminOutcome, AdminFailure>,
) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: action.call(),
        result,
    });
}

fn state(url: Option<&str>, locked: bool, warning_http: bool) -> AdminOutcome {
    AdminOutcome::PublicUrl {
        url: url.map(str::to_string),
        locked,
        warning_http,
    }
}

fn get(w: &mut SettingsWindow) -> AdminAction {
    w.send(Ev::AdminPublicUrlRequested { server: SRV.into() });
    public_url_requests(&w.drain_commands()).remove(0)
}

#[test]
fn the_section_reads_the_public_url_and_says_what_it_is_for() {
    let mut w = admin();
    assert!(!view(&w).loaded);
    let call = get(&mut w);
    assert_eq!(call, AdminAction::PublicUrl(PublicUrlAction::Get));
    assert!(view(&w).loading);
    answer(
        &mut w,
        &call,
        Ok(state(Some("https://a.test/files"), false, false)),
    );
    let v = view(&w);
    assert!(v.loaded && !v.loading && !v.locked);
    assert_eq!(v.url, "https://a.test/files");
    assert_eq!(v.hint.id, "settings-public-url-hint");
    assert!(v.warning.is_none() && v.error.is_none());
}

#[test]
fn an_unset_public_url_is_an_empty_field() {
    let mut w = admin();
    let call = get(&mut w);
    answer(&mut w, &call, Ok(state(None, false, false)));
    assert_eq!(view(&w).url, "");
}

#[test]
fn setting_it_sends_the_text_and_an_http_address_warns() {
    let mut w = admin();
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: " http://nas.lan:26464 ".into(),
    });
    let sent = public_url_requests(&w.drain_commands());
    assert_eq!(
        sent,
        vec![AdminAction::PublicUrl(PublicUrlAction::Set {
            url: "http://nas.lan:26464".into()
        })]
    );
    answer(
        &mut w,
        &sent[0],
        Ok(state(Some("http://nas.lan:26464"), false, true)),
    );
    let v = view(&w);
    assert_eq!(v.url, "http://nas.lan:26464");
    assert_eq!(v.warning.unwrap().id, "settings-public-url-warning-http");
}

#[test]
fn saving_is_told_while_a_set_is_under_way_and_not_while_reading() {
    let mut w = admin();
    assert!(!view(&w).saving, "reading is not saving");
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: "https://a.example".into(),
    });
    let sent = public_url_requests(&w.drain_commands());
    assert!(view(&w).saving);
    answer(
        &mut w,
        &sent[0],
        Ok(state(Some("https://a.example"), false, false)),
    );
    assert!(!view(&w).saving);
}

#[test]
fn what_the_server_refuses_is_said_in_words() {
    for (failure, id) in [
        (
            AdminFailure::PublicUrlNotAUrl,
            "settings-admin-error-public-url-not-a-url",
        ),
        (
            AdminFailure::PublicUrlScheme,
            "settings-admin-error-public-url-scheme",
        ),
        (
            AdminFailure::PublicUrlQueryOrFragment,
            "settings-admin-error-public-url-query-or-fragment",
        ),
    ] {
        let mut w = admin();
        w.send(Ev::AdminPublicUrlSet {
            server: SRV.into(),
            url: "x".into(),
        });
        let sent = public_url_requests(&w.drain_commands());
        answer(&mut w, &sent[0], Err(failure));
        assert_eq!(view(&w).error.unwrap().id, id);
        // what the Server holds is read again
        assert_eq!(
            public_url_requests(&w.drain_commands()),
            vec![AdminAction::PublicUrl(PublicUrlAction::Get)]
        );
    }
}

#[test]
fn a_locked_field_says_why_and_sends_nothing() {
    let mut w = admin();
    let call = get(&mut w);
    answer(
        &mut w,
        &call,
        Ok(state(Some("https://a.test"), true, false)),
    );
    let v = view(&w);
    assert!(v.locked);
    assert_eq!(v.locked_reason.unwrap().id, "settings-public-url-locked");
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: "https://b.test".into(),
    });
    assert!(public_url_requests(&w.drain_commands()).is_empty());
    assert_eq!(view(&w).url, "https://a.test");
}

#[test]
fn a_409_locked_answer_locks_the_field() {
    let mut w = admin();
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: "https://b.test".into(),
    });
    let sent = public_url_requests(&w.drain_commands());
    answer(&mut w, &sent[0], Err(AdminFailure::PublicUrlLocked));
    let v = view(&w);
    assert!(v.locked);
    assert_eq!(
        v.error.unwrap().id,
        "settings-admin-error-public-url-locked"
    );
}

#[test]
fn a_settings_change_on_the_server_reads_it_again_once_shown() {
    let mut w = admin();
    let call = get(&mut w);
    answer(&mut w, &call, Ok(state(None, false, false)));
    w.send(Ev::ServerConfigChanged {
        server: SRV.into(),
        part: ServerConfigPart::Settings,
        database: None,
    });
    let again = public_url_requests(&w.drain_commands());
    assert_eq!(again, vec![AdminAction::PublicUrl(PublicUrlAction::Get)]);
    answer(
        &mut w,
        &again[0],
        Ok(state(Some("https://new.test"), false, false)),
    );
    assert_eq!(view(&w).url, "https://new.test");
}
