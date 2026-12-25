//! The Admin's Public URL field (ADR 0017) in the settings model: reading it,
//! setting it, what the Server refuses, and following `config_changed`.

use locate64_core::Fingerprint;
use locate64_core::settings_window::{
    AdminAction, AdminFailure, AdminOutcome, AdminServerView, CloseAnswer, FooterButton, Platform,
    PublicUrlAction, SaveMark, SavedKey, ServerConfigPart, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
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

fn type_url(w: &mut SettingsWindow, url: &str) {
    w.send(Ev::AdminPublicUrlEdited {
        server: SRV.into(),
        url: url.into(),
    });
}

fn commit(w: &mut SettingsWindow, url: &str) {
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: url.into(),
    });
}

/// As a host does: the text is typed, then committed.
fn set(w: &mut SettingsWindow, url: &str) {
    type_url(w, url);
    commit(w, url);
}

/// A window that has read the Public URL.
fn holding(url: &str) -> SettingsWindow {
    let mut w = admin();
    let call = get(&mut w);
    answer(&mut w, &call, Ok(state(Some(url), false, false)));
    w.drain_commands();
    w
}

fn put(url: &str) -> AdminAction {
    AdminAction::PublicUrl(PublicUrlAction::Set { url: url.into() })
}

fn get(w: &mut SettingsWindow) -> AdminAction {
    w.send(Ev::AdminPublicUrlRequested { server: SRV.into() });
    public_url_requests(&w.drain_commands()).remove(0)
}

/// Whether the Public URL is marked "Saving…".
fn saving(w: &SettingsWindow) -> bool {
    let key = SavedKey::PublicUrl { server: SRV.into() };
    w.view().mark(&key) == Some(SaveMark::Saving)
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
    set(&mut w, " http://nas.lan:26464 ");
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
    assert!(!saving(&w), "reading is not saving");
    set(&mut w, "https://a.example");
    let sent = public_url_requests(&w.drain_commands());
    assert!(saving(&w));
    answer(
        &mut w,
        &sent[0],
        Ok(state(Some("https://a.example"), false, false)),
    );
    assert!(!saving(&w));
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
        set(&mut w, "x");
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
    set(&mut w, "https://b.test");
    assert!(public_url_requests(&w.drain_commands()).is_empty());
    assert_eq!(view(&w).url, "https://a.test");
}

#[test]
fn a_409_locked_answer_locks_the_field() {
    let mut w = admin();
    set(&mut w, "https://b.test");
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

// ---- committing the typed text (settings-save/03) ----

#[test]
fn typing_is_pending_and_committing_sends_once() {
    let mut w = holding("https://a.test");
    type_url(&mut w, "https://b.test");
    assert_eq!(w.view().footer.button, FooterButton::Save);
    assert_eq!(view(&w).text, "https://b.test");
    assert!(public_url_requests(&w.drain_commands()).is_empty());
    commit(&mut w, "https://b.test");
    commit(&mut w, "https://b.test"); // the blur after Return
    assert_eq!(
        public_url_requests(&w.drain_commands()),
        vec![put("https://b.test")]
    );
    assert!(saving(&w));
    assert_eq!(view(&w).text, "https://b.test");
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn leaving_the_field_unchanged_sends_nothing() {
    let mut w = holding("https://a.test");
    commit(&mut w, "https://a.test");
    type_url(&mut w, " https://a.test ");
    assert_eq!(w.view().footer.button, FooterButton::Close);
    commit(&mut w, " https://a.test ");
    assert!(public_url_requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_refused_address_is_pending_and_leaving_the_field_does_not_ask_again() {
    let mut w = holding("https://a.test");
    set(&mut w, "ftp://x");
    let sent = public_url_requests(&w.drain_commands());
    answer(&mut w, &sent[0], Err(AdminFailure::PublicUrlScheme));
    w.drain_commands();
    assert_eq!(view(&w).text, "ftp://x");
    assert_eq!(view(&w).url, "https://a.test");
    assert_eq!(w.view().footer.button, FooterButton::Save);
    commit(&mut w, "ftp://x");
    assert!(public_url_requests(&w.drain_commands()).is_empty());
    assert!(view(&w).error.is_some());
    w.send(Ev::CloseRequested);
    assert_eq!(
        w.view().close_question.unwrap().pending[0].id,
        "settings-pending-public-url"
    );
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert_eq!(view(&w).text, "https://a.test");
}

#[test]
fn an_emptied_field_clears_the_address() {
    let mut w = holding("https://a.test");
    set(&mut w, "");
    assert_eq!(public_url_requests(&w.drain_commands()), vec![put("")]);
}

#[test]
fn a_commit_while_the_first_is_unanswered_follows_it() {
    let mut w = holding("https://a.test");
    set(&mut w, "https://b.test");
    let first = public_url_requests(&w.drain_commands());
    set(&mut w, "https://c.test");
    assert!(public_url_requests(&w.drain_commands()).is_empty());
    assert_eq!(view(&w).text, "https://c.test");
    answer(
        &mut w,
        &first[0],
        Ok(state(Some("https://b.test"), false, false)),
    );
    assert_eq!(
        public_url_requests(&w.drain_commands()),
        vec![put("https://c.test")]
    );
}

#[test]
fn an_answer_after_more_typing_keeps_the_typing() {
    let mut w = holding("https://a.test");
    set(&mut w, "https://b.test");
    let sent = public_url_requests(&w.drain_commands());
    type_url(&mut w, "https://bb");
    answer(
        &mut w,
        &sent[0],
        Ok(state(Some("https://b.test"), false, false)),
    );
    assert_eq!(view(&w).text, "https://bb");
    assert_eq!(w.view().footer.button, FooterButton::Save);
}

#[test]
fn the_footers_save_waits_for_the_server_and_stays_open_on_a_refusal() {
    let mut w = holding("https://a.test");
    type_url(&mut w, "ftp://x");
    w.send(Ev::FooterPressed);
    let sent = public_url_requests(&w.drain_commands());
    assert_eq!(sent, vec![put("ftp://x")]);
    assert!(w.view().footer.saving.is_some());
    answer(&mut w, &sent[0], Err(AdminFailure::PublicUrlScheme));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(w.view().footer.saving, None);

    type_url(&mut w, "https://c.test");
    w.send(Ev::FooterPressed);
    let sent = public_url_requests(&w.drain_commands());
    let save = sent.iter().find(|a| **a == put("https://c.test"));
    answer(
        &mut w,
        save.unwrap(),
        Ok(state(Some("https://c.test"), false, false)),
    );
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_revert_clears_the_error_also_when_the_reread_answers_before_the_commit() {
    let mut w = holding("https://a.test");
    set(&mut w, "ftp://x");
    let sent = public_url_requests(&w.drain_commands());
    answer(&mut w, &sent[0], Err(AdminFailure::PublicUrlScheme));
    let reread = public_url_requests(&w.drain_commands());
    type_url(&mut w, "https://a.test");
    answer(
        &mut w,
        &reread[0],
        Ok(state(Some("https://a.test"), false, false)),
    );
    commit(&mut w, "https://a.test");
    assert_eq!(view(&w).error, None);
    assert!(public_url_requests(&w.drain_commands()).is_empty());
}

#[test]
fn return_asks_for_a_refused_address_again_and_the_blur_after_it_does_not() {
    let mut w = holding("https://a.test");
    set(&mut w, "ftp://x");
    let sent = public_url_requests(&w.drain_commands());
    answer(&mut w, &sent[0], Err(AdminFailure::PublicUrlScheme));
    w.drain_commands();
    set(&mut w, "ftp://x"); // Return: typed, then committed
    commit(&mut w, "ftp://x");
    let sets: Vec<_> = public_url_requests(&w.drain_commands())
        .into_iter()
        .filter(|a| *a == put("ftp://x"))
        .collect();
    assert_eq!(sets.len(), 1);
}

#[test]
fn a_second_close_asks_about_a_queued_address() {
    let mut w = holding("https://a.test");
    set(&mut w, "https://b.test");
    let first = public_url_requests(&w.drain_commands());
    set(&mut w, "https://c.test");
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseRequested);
    assert_eq!(
        w.view().close_question.unwrap().pending[0].id,
        "settings-pending-public-url"
    );
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    answer(
        &mut w,
        &first[0],
        Ok(state(Some("https://b.test"), false, false)),
    );
    assert!(public_url_requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_failed_address_a_queued_one_replaces_does_not_keep_the_window_open() {
    let mut w = holding("https://a.test");
    set(&mut w, "ftp://x");
    let first = public_url_requests(&w.drain_commands());
    set(&mut w, "https://c.test");
    w.send(Ev::FooterPressed);
    answer(&mut w, &first[0], Err(AdminFailure::PublicUrlScheme));
    let second = public_url_requests(&w.drain_commands()).remove(0);
    assert_eq!(second, put("https://c.test"));
    answer(
        &mut w,
        &second,
        Ok(state(Some("https://c.test"), false, false)),
    );
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_changed_certificate_during_save_ends_the_waiting() {
    let fp = |byte: &str| Fingerprint::parse(&byte.repeat(32)).unwrap();
    let doc = format!("{DOC}tls_fingerprint = \"{}\"\n", fp("01"));
    let mut w = SettingsWindow::new(
        &doc,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    type_url(&mut w, "https://b.test");
    w.send(Ev::FooterPressed);
    assert!(w.view().footer.saving.is_some());
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: fp("01"),
        presented: fp("02"),
    });
    assert_eq!(w.view().footer.saving, None);
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_save_the_server_answers_as_not_signed_in_keeps_the_window_open() {
    let mut w = holding("https://old.example");
    type_url(&mut w, "https://a.example");
    w.send(Ev::FooterPressed);
    let call = public_url_requests(&w.drain_commands()).remove(0);
    answer(&mut w, &call, Err(AdminFailure::NotSignedIn));
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    assert_eq!(w.view().footer.saving, None);
}

#[test]
fn the_address_committed_behind_a_failed_one_is_sent_even_if_it_looks_held() {
    // the Server may have taken what it did not answer
    let mut w = holding("https://old.example");
    set(&mut w, "https://a.example");
    set(&mut w, "https://old.example");
    let call = public_url_requests(&w.drain_commands()).remove(0);
    answer(&mut w, &call, Err(AdminFailure::Unreachable));
    assert_eq!(
        public_url_requests(&w.drain_commands()),
        vec![put("https://old.example")]
    );
    assert!(view(&w).error.is_none(), "of the replaced address");
}

#[test]
fn an_unanswered_address_the_server_turns_out_to_hold_is_no_longer_typed() {
    let mut w = holding("https://old.example");
    set(&mut w, "https://a.example");
    let call = public_url_requests(&w.drain_commands()).remove(0);
    answer(&mut w, &call, Err(AdminFailure::Unreachable));
    let reread = public_url_requests(&w.drain_commands()).remove(0);
    answer(
        &mut w,
        &reread,
        Ok(state(Some("https://a.example"), false, false)),
    );
    assert_eq!(w.view().footer.button, FooterButton::Close);
    assert!(view(&w).error.is_none(), "it was saved after all");
    // another client's change is taken over, not overwritten by Save
    let call = get(&mut w);
    answer(
        &mut w,
        &call,
        Ok(state(Some("https://c.example"), false, false)),
    );
    assert_eq!(view(&w).text, "https://c.example");
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn a_read_that_a_set_overtook_is_read_again() {
    let mut w = holding("https://old.example");
    let read = get(&mut w);
    set(&mut w, "https://a.example");
    let call = public_url_requests(&w.drain_commands()).remove(0);
    answer(
        &mut w,
        &call,
        Ok(state(Some("https://a.example"), false, false)),
    );
    answer(
        &mut w,
        &read,
        Ok(state(Some("https://old.example"), false, false)),
    );
    assert_eq!(view(&w).url, "https://a.example");
    assert_eq!(public_url_requests(&w.drain_commands()), vec![read]);
}

#[test]
fn a_read_overtaken_by_a_failed_set_keeps_its_error_and_is_read_again() {
    let mut w = holding("https://old.example");
    let read = get(&mut w);
    set(&mut w, "x");
    let call = public_url_requests(&w.drain_commands()).remove(0);
    answer(&mut w, &call, Err(AdminFailure::PublicUrlNotAUrl));
    let old = Ok(state(Some("https://old.example"), false, false));
    answer(&mut w, &read, old.clone());
    assert!(view(&w).error.is_some());
    assert_eq!(public_url_requests(&w.drain_commands()), vec![read.clone()]);
    answer(&mut w, &read, old);
    assert!(view(&w).error.is_some());
    assert!(public_url_requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_401_to_another_call_keeps_the_window_open_while_an_address_is_unsaved() {
    let guest = Ev::AdminGuestAccessRequested { server: SRV.into() };
    for other in [Ev::AdminPublicUrlRequested { server: SRV.into() }, guest] {
        // with one Set open, and with a second one queued behind it
        for queued in [false, true] {
            let mut w = holding("https://old.example");
            w.send(other.clone());
            let call = w
                .drain_commands()
                .into_iter()
                .find_map(|c| match c {
                    Cmd::AdminRequest { action, .. } => Some(action),
                    _ => None,
                })
                .unwrap();
            if queued {
                set(&mut w, "https://a.example");
            }
            type_url(&mut w, "https://b.example");
            w.send(Ev::FooterPressed);
            w.drain_commands();
            answer(&mut w, &call, Err(AdminFailure::NotSignedIn));
            assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
            assert_eq!(w.view().footer.saving, None);
        }
    }
}

#[test]
fn after_a_failed_set_the_old_address_is_sent_before_the_server_was_read_again() {
    // the Server may have taken what it did not answer
    let mut w = holding("https://old.example");
    set(&mut w, "https://b.example");
    let call = public_url_requests(&w.drain_commands()).remove(0);
    answer(&mut w, &call, Err(AdminFailure::Unreachable));
    w.drain_commands(); // the re-read, not answered yet
    set(&mut w, "https://old.example");
    assert_eq!(
        public_url_requests(&w.drain_commands()),
        vec![put("https://old.example")]
    );
}

#[test]
fn after_a_set_lost_to_a_changed_certificate_the_old_address_is_sent() {
    let fp = |byte: &str| Fingerprint::parse(&byte.repeat(32)).unwrap();
    let doc = format!("{DOC}tls_fingerprint = \"{}\"\n", fp("01"));
    let platform = Platform {
        admin_servers: vec![SRV.into()],
        ..Platform::default()
    };
    let mut w = SettingsWindow::new(&doc, platform).unwrap();
    let call = get(&mut w);
    let old = state(Some("https://old.example"), false, false);
    answer(&mut w, &call, Ok(old));
    set(&mut w, "https://b.example");
    w.drain_commands();
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: fp("01"),
        presented: fp("02"),
    });
    w.drain_commands();
    set(&mut w, "https://old.example");
    assert_eq!(
        public_url_requests(&w.drain_commands()),
        vec![put("https://old.example")]
    );
}
