//! The settings model and the Guest: the sections a Guest sees, the Admin's
//! "Guest access" switch, the Guest in the Access rules picker, the Add Server
//! "Continue as guest" path and a guest Server in Servers.

use locate64_core::settings_window::Viewer;
use locate64_core::settings_window::{
    AccessAction, AccessEffect, AccessPermission, AccessPrincipal, AdminAction, AdminFailure,
    AdminOutcome, AdminServerView, ConnectionFailure, ConnectionInfo, ConnectionStatus,
    GuestAccessAction, ListedRule, ListedUser, ManagedUser, Platform, RuleSpec, Secret, ServerInfo,
    SettingsSection, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_core::settings_window::{AddServerStep, AddServerView};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\n";

fn guest_web() -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            web: true,
            viewer: Viewer::Guest,
            local_search: true,
            ..Platform::default()
        },
    )
    .unwrap()
}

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

fn server_view(w: &SettingsWindow) -> AdminServerView {
    w.view().admin.unwrap().servers.into_iter().next().unwrap()
}

fn requests(cmds: &[Cmd]) -> Vec<AdminAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.clone()),
            _ => None,
        })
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

fn switch(enabled: bool, locked: bool, has_access: Option<bool>) -> AdminOutcome {
    AdminOutcome::GuestAccess {
        enabled,
        locked,
        has_access,
    }
}

// the Guest's sections

#[test]
fn a_guest_sees_only_the_personal_sections() {
    let mut w = guest_web();
    assert_eq!(
        w.view().sections,
        vec![
            SettingsSection::SignIn,
            SettingsSection::Appearance,
            SettingsSection::History,
            SettingsSection::Remap,
            SettingsSection::SearchLocally,
            SettingsSection::OwnRules,
        ]
    );
    assert!(w.view().own_tokens.is_none());
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::ListOwnTokens))
    );
}

#[test]
fn a_user_still_sees_tokens_and_saved_searches_on_the_web() {
    let w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            ..Platform::default()
        },
    )
    .unwrap();
    let sections = w.view().sections;
    assert!(sections.contains(&SettingsSection::ApiTokens));
    assert!(sections.contains(&SettingsSection::SavedSearches));
    assert!(w.view().own_tokens.is_some());
}

#[test]
fn a_guest_never_triggers_an_account_call() {
    let mut w = guest_web();
    w.drain_commands();
    w.send(Ev::OwnTokensReloadRequested);
    w.send(Ev::OwnTokenRevokeRequested { id: 1 });
    w.send(Ev::OwnTokensListFailed);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_guest_is_not_offered_the_suggested_remap_rules() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            viewer: Viewer::Guest,
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    w.drain_commands();
    assert!(w.view().remap.servers.iter().all(|s| !s.import_enabled));
    w.send(Ev::RemapImportRequested { server: SRV.into() });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::FetchRemapSuggestions { .. }))
    );
}

// the Admin's switch

#[test]
fn the_switch_is_requested_and_shown() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessRequested { server: SRV.into() });
    let wanted = requests(&w.drain_commands());
    assert_eq!(
        wanted,
        vec![AdminAction::GuestAccess(GuestAccessAction::Get)]
    );
    assert!(server_view(&w).guest_access.loading);
    answer(&mut w, &wanted[0], Ok(switch(true, false, Some(true))));
    let v = server_view(&w).guest_access;
    assert!(v.enabled && !v.locked && !v.loading && v.loaded);
    assert!(v.locked_reason.is_none() && v.hint.is_none() && v.error.is_none());
}

#[test]
fn the_admin_turns_guest_access_on_and_off() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: true,
    });
    let wanted = requests(&w.drain_commands());
    assert_eq!(
        wanted,
        vec![AdminAction::GuestAccess(GuestAccessAction::Set {
            enabled: true
        })]
    );
    answer(&mut w, &wanted[0], Ok(switch(true, false, Some(true))));
    assert!(server_view(&w).guest_access.enabled);
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: false,
    });
    let wanted = requests(&w.drain_commands());
    answer(&mut w, &wanted[0], Ok(switch(false, false, Some(true))));
    assert!(!server_view(&w).guest_access.enabled);
}

#[test]
fn a_locked_switch_says_why_and_sends_nothing() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessRequested { server: SRV.into() });
    let wanted = requests(&w.drain_commands());
    answer(&mut w, &wanted[0], Ok(switch(true, true, Some(true))));
    let v = server_view(&w).guest_access;
    assert!(v.locked);
    assert_eq!(v.locked_reason.unwrap().id, "settings-guest-access-locked");
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: false,
    });
    assert!(requests(&w.drain_commands()).is_empty());
    assert!(server_view(&w).guest_access.enabled);
}

#[test]
fn a_409_locked_answer_locks_the_switch() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: false,
    });
    let wanted = requests(&w.drain_commands());
    answer(&mut w, &wanted[0], Err(AdminFailure::GuestAccessLocked));
    let v = server_view(&w).guest_access;
    assert!(v.locked);
    assert_eq!(
        v.error.unwrap().id,
        "settings-admin-error-guest-access-locked"
    );
    // the switch is read again, so `enabled` is what the Server has
    let wanted = requests(&w.drain_commands());
    assert_eq!(
        wanted,
        vec![AdminAction::GuestAccess(GuestAccessAction::Get)]
    );
    answer(&mut w, &wanted[0], Ok(switch(true, true, Some(true))));
    let v = server_view(&w).guest_access;
    assert!(v.enabled && v.locked);
    assert!(v.error.is_some(), "the error stays visible");
}

#[test]
fn a_set_is_not_blocked_by_an_automatic_get_and_either_answer_order_ends_the_same() {
    for get_answered_first in [true, false] {
        let mut w = admin();
        w.send(Ev::AdminGuestAccessRequested { server: SRV.into() });
        let get = requests(&w.drain_commands()).remove(0);
        w.send(Ev::AdminGuestAccessSet {
            server: SRV.into(),
            enabled: true,
        });
        let set = requests(&w.drain_commands());
        assert_eq!(set.len(), 1, "the Set goes out while the Get is open");
        let (stale, fresh) = (
            switch(false, false, Some(true)),
            switch(true, false, Some(true)),
        );
        if get_answered_first {
            answer(&mut w, &get, Ok(stale));
            assert!(server_view(&w).guest_access.loading, "the Set is open");
            answer(&mut w, &set[0], Ok(fresh));
        } else {
            answer(&mut w, &set[0], Ok(fresh));
            answer(&mut w, &get, Ok(stale));
        }
        let v = server_view(&w).guest_access;
        assert!(v.enabled && !v.loading, "get first: {get_answered_first}");
    }
}

#[test]
fn a_second_set_is_refused_while_one_is_in_flight() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: true,
    });
    assert_eq!(requests(&w.drain_commands()).len(), 1);
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: false,
    });
    assert!(requests(&w.drain_commands()).is_empty());
    // nor is a Get let in front of it
    w.send(Ev::AdminGuestAccessRequested { server: SRV.into() });
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn the_hint_shows_while_on_and_the_guest_has_no_access() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessRequested { server: SRV.into() });
    let wanted = requests(&w.drain_commands());
    answer(&mut w, &wanted[0], Ok(switch(true, false, Some(false))));
    assert_eq!(
        server_view(&w).guest_access.hint.unwrap().id,
        "settings-guest-access-no-rules"
    );
    // off: no hint
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: false,
    });
    let wanted = requests(&w.drain_commands());
    answer(&mut w, &wanted[0], Ok(switch(false, false, Some(false))));
    assert!(server_view(&w).guest_access.hint.is_none());
}

// the Guest in the Access rules picker

fn guest_rule(id: i64) -> ListedRule {
    ListedRule {
        id,
        rule: RuleSpec {
            database: "main".into(),
            path: Some("/pub".into()),
            effect: AccessEffect::Allow,
            permission: AccessPermission::Metadata,
        },
    }
}

fn users_listed(w: &mut SettingsWindow) {
    w.send(Ev::AdminUsersRequested { server: SRV.into() });
    let wanted = requests(&w.drain_commands());
    let user = |name: &str, is_admin| ListedUser {
        name: name.into(),
        is_admin,
        disabled: false,
        managed: ManagedUser::default(),
    };
    answer(
        w,
        &wanted[0],
        Ok(AdminOutcome::Users(vec![
            user("admin", true),
            user("ann", false),
        ])),
    );
}

#[test]
fn the_guest_is_first_in_the_access_rules_picker() {
    let mut w = admin();
    users_listed(&mut w);
    assert_eq!(
        server_view(&w).access_principals,
        vec![
            AccessPrincipal::Guest,
            AccessPrincipal::User("admin".into()),
            AccessPrincipal::User("ann".into())
        ]
    );
}

#[test]
fn selecting_the_guest_lists_the_guest_rules() {
    let mut w = admin();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    let wanted = requests(&w.drain_commands());
    assert!(wanted.contains(&AdminAction::Access(AccessAction::ListDatabases)));
    assert!(
        wanted.contains(&AdminAction::Access(AccessAction::ListRules {
            who: AccessPrincipal::Guest
        }))
    );
    let a = server_view(&w).access;
    assert!(a.guest);
    assert_eq!(a.user, None);
}

#[test]
fn guest_rule_edits_go_to_the_guest_endpoints_and_refresh_the_hint() {
    let mut w = admin();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.drain_commands();
    answer(
        &mut w,
        &AdminAction::Access(AccessAction::ListRules {
            who: AccessPrincipal::Guest,
        }),
        Ok(AdminOutcome::Rules(vec![])),
    );
    w.send(Ev::AccessRuleAdded {
        server: SRV.into(),
        database: "main".into(),
        path: Some("/pub".into()),
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    let wanted = requests(&w.drain_commands());
    let rule = guest_rule(0).rule;
    assert_eq!(
        wanted,
        vec![AdminAction::Access(AccessAction::AddRule {
            who: AccessPrincipal::Guest,
            rule: rule.clone()
        })]
    );
    answer(&mut w, &wanted[0], Ok(AdminOutcome::Done));
    let next = requests(&w.drain_commands());
    assert!(next.contains(&AdminAction::Access(AccessAction::ListRules {
        who: AccessPrincipal::Guest
    })));
    assert!(next.contains(&AdminAction::GuestAccess(GuestAccessAction::Get)));

    w.send(Ev::AccessRuleReplaced {
        server: SRV.into(),
        id: 4,
        database: "main".into(),
        path: Some("/pub".into()),
        effect: AccessEffect::Allow,
        permission: AccessPermission::Metadata,
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![AdminAction::Access(AccessAction::ReplaceRule {
            who: AccessPrincipal::Guest,
            id: 4,
            rule
        })]
    );
    w.send(Ev::AccessRuleRemoved {
        server: SRV.into(),
        id: 4,
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![AdminAction::Access(AccessAction::DeleteRule {
            who: AccessPrincipal::Guest,
            id: 4
        })]
    );
    w.send(Ev::AccessPreviewRequested {
        server: SRV.into(),
        database: None,
    });
    assert_eq!(
        requests(&w.drain_commands()),
        vec![AdminAction::Access(AccessAction::Preview {
            who: AccessPrincipal::Guest,
            database: None
        })]
    );
}

#[test]
fn guest_rules_are_listed_in_the_view() {
    let mut w = admin();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.drain_commands();
    answer(
        &mut w,
        &AdminAction::Access(AccessAction::ListRules {
            who: AccessPrincipal::Guest,
        }),
        Ok(AdminOutcome::Rules(vec![guest_rule(7)])),
    );
    let a = server_view(&w).access;
    assert_eq!(a.rules.len(), 1);
    assert_eq!(a.rules[0].id, 7);
    assert!(a.managed_reason.is_none());
}

fn rules_for(who: AccessPrincipal) -> AdminAction {
    AdminAction::Access(AccessAction::ListRules { who })
}

#[test]
fn a_late_answer_for_the_guest_is_dropped_after_choosing_a_user_and_back() {
    let mut w = admin();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.drain_commands();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    w.drain_commands();
    // the Guest's list arrives while Ann is selected
    answer(
        &mut w,
        &rules_for(AccessPrincipal::Guest),
        Ok(AdminOutcome::Rules(vec![guest_rule(9)])),
    );
    assert!(server_view(&w).access.rules.is_empty());
    // and Ann's while the Guest is selected again
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.drain_commands();
    answer(
        &mut w,
        &rules_for(AccessPrincipal::User("ann".into())),
        Ok(AdminOutcome::Rules(vec![guest_rule(8)])),
    );
    assert!(server_view(&w).access.rules.is_empty());
}

#[test]
fn a_user_named_guest_is_not_the_guest() {
    let mut w = admin();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.drain_commands();
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "guest".into(),
    });
    let wanted = requests(&w.drain_commands());
    assert!(wanted.contains(&rules_for(AccessPrincipal::User("guest".into()))));
    let a = server_view(&w).access;
    assert!(!a.guest);
    assert_eq!(a.user.as_deref(), Some("guest"));
    // the Guest's answer does not land on the User named guest
    answer(
        &mut w,
        &rules_for(AccessPrincipal::Guest),
        Ok(AdminOutcome::Rules(vec![guest_rule(9)])),
    );
    assert!(server_view(&w).access.rules.is_empty());
    answer(
        &mut w,
        &rules_for(AccessPrincipal::User("guest".into())),
        Ok(AdminOutcome::Rules(vec![guest_rule(5)])),
    );
    assert_eq!(server_view(&w).access.rules.len(), 1);
}

#[test]
fn choosing_a_user_after_the_guest_leaves_the_guest() {
    let mut w = admin();
    w.send(Ev::AccessGuestSelected { server: SRV.into() });
    w.send(Ev::AccessUserSelected {
        server: SRV.into(),
        user: "ann".into(),
    });
    let a = server_view(&w).access;
    assert!(!a.guest);
    assert_eq!(a.user.as_deref(), Some("ann"));
}

// Add Server: "Continue as guest"

const URL: &str = "https://files.test";

fn native() -> SettingsWindow {
    SettingsWindow::new("", Platform::default()).unwrap()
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

fn offered(w: &mut SettingsWindow, guest_access: bool) {
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(guest_access)),
    });
    w.drain_commands();
}

#[test]
fn the_server_info_is_looked_up_for_the_typed_url() {
    let mut w = native();
    w.send(Ev::ServerInfoRequested {
        url: " https://files.test/ ".into(),
    });
    let cmds = w.drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [Cmd::LookUpServerInfo { url, pin: None }] if url == "https://files.test"
    ));
    w.send(Ev::ServerInfoRequested { url: "".into() });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn continue_as_guest_is_offered_only_when_the_server_allows_it() {
    let mut w = native();
    assert_eq!(w.view().guest_offer, None);
    offered(&mut w, false);
    assert_eq!(w.view().guest_offer, None);
    offered(&mut w, true);
    assert_eq!(w.view().guest_offer.as_deref(), Some(URL));
}

#[test]
fn a_failed_lookup_makes_no_offer_and_can_be_asked_again() {
    let mut w = native();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Err(ConnectionFailure::Unreachable),
    });
    assert_eq!(w.view().guest_offer, None);
    w.drain_commands();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { url, .. }] if url == URL
    ));
}

#[test]
fn a_late_answer_for_a_url_the_field_no_longer_holds_makes_no_offer() {
    let mut w = native();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerUrlEdited {
        text: "https://other.test".into(),
    });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    assert_eq!(w.view().guest_offer, None);
    // the same text again (what a guest row's "Sign in" sends) keeps the lookup
    let mut w = native();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerUrlEdited { text: URL.into() });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    assert_eq!(w.view().guest_offer.as_deref(), Some(URL));
}

#[test]
fn an_answer_for_another_url_is_ignored() {
    let mut w = native();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoReceived {
        url: "https://other.test".into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    assert_eq!(w.view().guest_offer, None);
}

#[test]
fn asking_for_another_url_withdraws_the_offer() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::ServerInfoRequested {
        url: "https://other.test".into(),
    });
    assert_eq!(w.view().guest_offer, None);
}

#[test]
fn continuing_as_guest_needs_the_offer() {
    let mut w = native();
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    offered(&mut w, false);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_guest_server_is_stored_without_a_token() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    let cmds = w.drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [Cmd::ConnectAsGuest { url, pin: None }] if url == URL
    ));
    assert!(w.view().server_sign_in_pending);
    w.send(Ev::GuestSignInSucceeded { url: URL.into() });
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::StoreSecret { .. } | Cmd::DeleteSecret { .. }))
    );
    let text = written(&cmds);
    assert!(text.contains("guest = true"), "{text}");
    assert!(
        !text.contains("token_id") && text.contains("username = \"\""),
        "{text}"
    );
    let v = w.view();
    assert!(!v.server_sign_in_pending);
    assert_eq!(v.guest_offer, None);
    let s = &v.servers[0];
    assert!(s.guest && !s.signed_in);
    assert!(!s.sign_out_enabled);
}

fn fp(byte: &str) -> locate64_core::Fingerprint {
    locate64_core::Fingerprint::parse(&byte.repeat(32)).unwrap()
}

/// The lookup of a self-signed Server, up to the prompt.
fn untrusted_lookup(w: &mut SettingsWindow, fingerprint: &locate64_core::Fingerprint) {
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fingerprint.clone(),
    });
}

#[test]
fn a_self_signed_guest_server_is_pinned_after_the_lookup_is_confirmed() {
    let pin = fp("ab");
    let mut w = native();
    untrusted_lookup(&mut w, &pin);
    let prompt = w.view().pending_certificate.expect("the same prompt");
    assert_eq!((prompt.url.as_str(), &prompt.fingerprint), (URL, &pin));
    assert!(w.view().guest_offer.is_none());

    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: pin.clone(),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { pin: Some(p), .. }] if *p == pin
    ));
    assert!(w.view().pending_certificate.is_none());
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    assert_eq!(w.view().guest_offer.as_deref(), Some(URL));

    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::ConnectAsGuest { pin: Some(p), .. }] if *p == pin
    ));
    // nothing is stored until the sign-in worked
    assert!(w.view().servers.is_empty());
    w.send(Ev::GuestSignInSucceeded { url: URL.into() });
    let text = written(&w.drain_commands());
    assert!(
        text.contains("guest = true") && text.contains(&pin.to_string()),
        "{text}"
    );
}

#[test]
fn a_password_sign_in_after_the_confirmed_lookup_carries_the_pin_too() {
    let pin = fp("ab");
    let mut w = native();
    untrusted_lookup(&mut w, &pin);
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: pin.clone(),
    });
    w.drain_commands();
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: Some(p), .. }] if *p == pin
    ));
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "ann".into(),
        token_id: 1,
        token: Secret::new("t"),
    });
    let text = written(&w.drain_commands());
    assert!(text.contains(&pin.to_string()), "{text}");
}

#[test]
fn declining_the_lookups_certificate_forgets_it() {
    let pin = fp("ab");
    let mut w = native();
    untrusted_lookup(&mut w, &pin);
    w.send(Ev::TrustCertificateDeclined);
    assert!(w.view().pending_certificate.is_none());
    assert!(w.drain_commands().is_empty());
    // a later sign-in does not carry the declined fingerprint
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
}

#[test]
fn a_confirmed_fingerprint_is_forgotten_when_the_url_changes() {
    let pin = fp("ab");
    let mut w = native();
    untrusted_lookup(&mut w, &pin);
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: pin.clone(),
    });
    w.drain_commands();
    w.send(Ev::ServerUrlEdited {
        text: "https://other.test".into(),
    });
    w.send(Ev::ServerInfoRequested {
        url: "https://other.test".into(),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { pin: None, .. }]
    ));
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
}

#[test]
fn a_changed_fingerprint_after_the_confirmation_is_refused() {
    let pin = fp("ab");
    let mut w = native();
    untrusted_lookup(&mut w, &pin);
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: pin.clone(),
    });
    w.drain_commands();
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: pin.clone(),
        presented: fp("cd"),
    });
    let v = w.view();
    assert!(v.guest_offer.is_none() && v.pending_certificate.is_none());
    assert!(v.server_sign_in_error.is_some());
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
}

#[test]
fn a_stored_pin_is_never_replaced_by_an_untrusted_lookup() {
    let stored = fp("ab");
    let doc = format!(
        "[servers.\"{URL}\"]\nguest = true\nusername = \"\"\ntls_fingerprint = \"{stored}\"\n"
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { pin: Some(p), .. }] if *p == stored
    ));
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp("cd"),
    });
    assert!(w.view().pending_certificate.is_none());
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp("cd"),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_failed_guest_sign_in_stores_nothing() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.drain_commands();
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::Unreachable,
    });
    assert!(w.view().servers.is_empty());
    assert!(w.view().server_sign_in_error.is_some());
    assert!(!w.view().server_sign_in_pending);
}

const GUEST_DOC: &str = "[servers.\"https://files.test\"]\nguest = true\n";

#[test]
fn a_guest_server_is_tested_without_a_token() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    let cmds = w.drain_commands();
    assert!(matches!(cmds.as_slice(), [Cmd::TestGuestConnection { .. }]));
    w.send(Ev::GuestConnectionTested {
        url: URL.into(),
        result: Ok(ConnectionInfo {
            version: None,
            username: String::new(),
            is_admin: false,
        }),
    });
    assert!(matches!(
        w.view().servers[0].connection,
        ConnectionStatus::Reachable(_)
    ));
}

#[test]
fn a_401_on_a_guest_server_says_to_sign_in_again() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    w.drain_commands();
    w.send(Ev::GuestConnectionTested {
        url: URL.into(),
        result: Err(ConnectionFailure::Unauthorized),
    });
    let s = &w.view().servers[0];
    assert_eq!(
        s.connection,
        ConnectionStatus::Failed(ConnectionFailure::Unauthorized)
    );
    assert!(s.guest);
}

#[test]
fn opening_does_not_probe_a_guest_server() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::Opened);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn removing_a_guest_server_has_no_token_to_revoke_or_delete() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::RevokeToken { .. } | Cmd::DeleteSecret { .. }))
    );
    assert!(!written(&cmds).contains("files.test"));
}

#[test]
fn signing_in_to_a_guest_server_makes_it_an_ordinary_server() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "ann".into(),
        token_id: 3,
        token: Secret::new("l64_x"),
    });
    let text = written(&w.drain_commands());
    assert!(!text.contains("guest"), "{text}");
    assert!(text.contains("token_id = 3"), "{text}");
    let s = &w.view().servers[0];
    assert!(!s.guest && s.signed_in);
}

#[test]
fn a_signed_in_server_cannot_be_turned_into_a_guest_server() {
    let doc = "[servers.\"https://files.test\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    offered(&mut w, true);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(w.drain_commands().is_empty());
}

fn info(is_admin: bool) -> ConnectionInfo {
    ConnectionInfo {
        version: None,
        username: String::new(),
        is_admin,
    }
}

#[test]
fn a_late_guest_test_answer_does_not_touch_a_server_signed_in_since() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    // a guest test is out, then the Server is signed in, then a token test
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::TestGuestConnection { .. }]
    ));
    begin(&mut w, Way::Password);
    succeed(&mut w, Way::Password);
    w.drain_commands();
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::TestConnection { .. }]
    ));
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Testing);
    // the guest answer is for the Server it no longer is
    w.send(Ev::GuestConnectionTested {
        url: URL.into(),
        result: Ok(info(false)),
    });
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Testing);
}

#[test]
fn a_late_token_test_answer_does_not_give_a_guest_server_an_admin_section() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::ConnectionTested {
        url: URL.into(),
        result: Ok(info(true)),
    });
    assert!(w.view().admin.is_none());
}

// a hand-edited Server with both a token and `guest = true` is a token Server

#[test]
fn removing_a_server_with_a_token_and_a_stray_guest_flag_deletes_its_secret() {
    let doc = "[servers.\"https://files.test\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\nguest = true\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    assert!(!w.view().servers[0].guest);
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::RevokeToken { token_id: 3, .. }))
    );
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 3,
        result: Ok(()),
    });
    let cmds = w.drain_commands();
    assert!(
        cmds.iter().any(|c| matches!(c, Cmd::DeleteSecret { .. })),
        "{cmds:?}"
    );
}

// signing in over a guest Server

#[test]
fn a_failed_secret_store_after_signing_in_over_a_guest_server_leaves_it_a_guest_server() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "ann".into(),
        token_id: 3,
        token: Secret::new("l64_x"),
    });
    w.drain_commands();
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 3,
    });
    let text = written(&w.drain_commands());
    assert!(
        text.contains("guest = true") && !text.contains("token_id"),
        "{text}"
    );
    assert!(w.view().servers[0].guest);
    assert!(!text.contains("ann"), "{text}");
}

// the offer

#[test]
fn no_guest_offer_for_a_server_that_is_signed_in() {
    let doc = "[servers.\"https://files.test\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    offered(&mut w, true);
    assert!(w.view().guest_offer.is_none());
}

#[test]
fn a_changed_certificate_clears_the_previous_urls_lookup_and_offer() {
    let pin = fp("ab");
    let doc = format!(
        "[servers.\"https://pinned.test\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\ntls_fingerprint = \"{pin}\"\n"
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    offered(&mut w, true);
    assert!(w.view().guest_offer.is_some());
    w.send(Ev::CertificateChanged {
        url: "https://pinned.test".into(),
        pinned: pin,
        presented: fp("cd"),
    });
    w.send(Ev::ServerInfoRequested {
        url: "https://pinned.test".into(),
    });
    assert!(w.view().guest_offer.is_none());
    assert!(w.drain_commands().is_empty());
    // the answer of the lookup before is not taken either
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    assert!(w.view().guest_offer.is_none());
}

#[test]
fn a_guest_sign_in_refused_because_guest_access_is_off_says_so_and_withdraws_the_offer() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.drain_commands();
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::GuestAccessOff,
    });
    let v = w.view();
    assert_eq!(
        v.server_sign_in_error.unwrap().id,
        "settings-servers-error-guest-access-off"
    );
    assert!(v.guest_offer.is_none());
}

// round 2: certificate flow

#[derive(Clone, Copy, Debug)]
enum Way {
    Guest,
    Password,
    Sso,
}

const WAYS: [Way; 3] = [Way::Guest, Way::Password, Way::Sso];

/// Starts a sign-in of the given way for `URL` and drains its command.
fn begin(w: &mut SettingsWindow, way: Way) {
    match way {
        Way::Guest => w.send(Ev::GuestSignInSubmitted { url: URL.into() }),
        Way::Password => w.send(Ev::SignInSubmitted {
            url: URL.into(),
            username: "ann".into(),
            password: Secret::new("pw"),
        }),
        Way::Sso => w.send(Ev::SsoSignInSubmitted { url: URL.into() }),
    }
    w.drain_commands();
}

/// The success event of the given way.
fn succeed(w: &mut SettingsWindow, way: Way) {
    match way {
        Way::Guest => w.send(Ev::GuestSignInSucceeded { url: URL.into() }),
        Way::Password | Way::Sso => w.send(Ev::SignInSucceeded {
            url: URL.into(),
            username: "ann".into(),
            token_id: 1,
            token: Secret::new("t"),
        }),
    }
}

/// A lookup of a self-signed Server, confirmed, and the Server offering the Guest.
fn confirmed_lookup(w: &mut SettingsWindow, pin: &locate64_core::Fingerprint) {
    untrusted_lookup(w, pin);
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: pin.clone(),
    });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    w.drain_commands();
}

#[test]
fn a_certificate_change_ends_a_sign_in_that_used_the_confirmed_lookup_pin() {
    for way in WAYS {
        let pin = fp("ab");
        let mut w = native();
        confirmed_lookup(&mut w, &pin);
        begin(&mut w, way);
        assert!(w.view().server_sign_in_pending, "{way:?}");
        w.send(Ev::CertificateChanged {
            url: URL.into(),
            pinned: pin.clone(),
            presented: fp("cd"),
        });
        let v = w.view();
        assert!(!v.server_sign_in_pending, "{way:?}: the form hangs");
        assert!(v.server_sign_in_error.is_some(), "{way:?}");
        // a later success writes nothing
        succeed(&mut w, way);
        assert!(
            w.drain_commands()
                .iter()
                .all(|c| matches!(c, Cmd::DiscardToken { .. })),
            "{way:?}"
        );
        assert!(w.view().servers.is_empty(), "{way:?}");
    }
}

const OTHER: &str = "https://other.test";

#[test]
fn a_confirmation_for_another_url_or_fingerprint_trusts_nothing() {
    // the lookup's prompt
    let mut w = native();
    untrusted_lookup(&mut w, &fp("ab"));
    for (url, print) in [(URL, fp("cd")), (OTHER, fp("ab"))] {
        w.send(Ev::TrustCertificateConfirmed {
            url: url.into(),
            fingerprint: print,
        });
        assert!(w.drain_commands().is_empty());
        let prompt = w.view().pending_certificate.expect("still asked");
        assert_eq!((prompt.url.as_str(), prompt.fingerprint), (URL, fp("ab")));
    }
    // a sign-in's prompt
    let mut w = native();
    begin(&mut w, Way::Password);
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp("ab"),
    });
    for (url, print) in [(URL, fp("cd")), (OTHER, fp("ab"))] {
        w.send(Ev::TrustCertificateConfirmed {
            url: url.into(),
            fingerprint: print,
        });
        assert!(w.drain_commands().is_empty());
        assert!(w.view().pending_certificate.is_some());
    }
}

#[test]
fn an_unconfirmed_prompt_does_not_survive_a_sign_in_to_another_server() {
    let mut w = native();
    untrusted_lookup(&mut w, &fp("ab"));
    w.send(Ev::SignInSubmitted {
        url: OTHER.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    assert!(w.view().pending_certificate.is_none());
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::Unreachable,
    });
    assert!(w.view().pending_certificate.is_none(), "it came back");
    // and a confirmation for it trusts nothing
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp("ab"),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn asking_again_while_the_prompt_is_open_keeps_the_shown_fingerprint() {
    let mut w = native();
    untrusted_lookup(&mut w, &fp("ab"));
    // the Trust click blurs the URL field: the lookup is sent again
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp("cd"),
    });
    assert_eq!(w.view().pending_certificate.unwrap().fingerprint, fp("ab"));
    // the click then confirms what was shown
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp("ab"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { pin: Some(p), .. }] if *p == fp("ab")
    ));
}

#[test]
fn a_pin_stored_while_the_sign_in_was_out_is_not_replaced_by_its_success() {
    for way in WAYS {
        let mut w = native();
        confirmed_lookup(&mut w, &fp("ab"));
        begin(&mut w, way);
        // the file changed meanwhile: it now pins another certificate
        let doc = format!(
            "[servers.\"{URL}\"]\nguest = true\nusername = \"\"\ntls_fingerprint = \"{}\"\n",
            fp("cd")
        );
        w.send(Ev::ConfigReloaded { text: doc });
        w.drain_commands();
        succeed(&mut w, way);
        // nothing is written or stored; a token the Server issued for the
        // password or SSO way is revoked, with the pin the sign-in was sent with
        let expected = match way {
            Way::Guest => Vec::new(),
            Way::Password | Way::Sso => vec![Cmd::DiscardToken {
                url: URL.into(),
                token_id: 1,
                token: Secret::new("t"),
                pin: Some(fp("ab")),
            }],
        };
        assert_eq!(w.drain_commands(), expected, "{way:?}");
        let v = w.view();
        assert!(!v.server_sign_in_pending, "{way:?}");
        assert!(v.server_sign_in_error.is_some(), "{way:?}");
        assert_eq!(v.servers.len(), 1, "{way:?}");
        assert!(v.servers[0].guest, "{way:?}: the entry is untouched");
    }
}

#[test]
fn a_guest_sign_in_does_not_overwrite_a_token_stored_while_it_was_out() {
    let mut w = native();
    offered(&mut w, true);
    begin(&mut w, Way::Guest);
    w.send(Ev::ConfigReloaded {
        text: format!("[servers.\"{URL}\"]\nusername = \"ann\"\ntoken_id = 3\n"),
    });
    w.drain_commands();
    succeed(&mut w, Way::Guest);
    assert!(w.drain_commands().is_empty());
    assert!(!w.view().servers[0].guest);
}

#[test]
fn the_guest_offer_goes_when_a_password_or_sso_sign_in_works() {
    for way in [Way::Password, Way::Sso] {
        let mut w = native();
        offered(&mut w, true);
        assert!(w.view().guest_offer.is_some());
        begin(&mut w, way);
        succeed(&mut w, way);
        assert!(w.view().guest_offer.is_none(), "{way:?}");
    }
}

#[test]
fn a_reload_that_signs_the_server_in_withdraws_the_guest_offer() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::ConfigReloaded {
        text: format!("[servers.\"{URL}\"]\nusername = \"ann\"\ntoken_id = 3\n"),
    });
    assert!(w.view().guest_offer.is_none());
}

#[test]
fn a_refused_guest_sign_in_does_not_forget_a_secret_store_still_to_fail() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    begin(&mut w, Way::Password);
    succeed(&mut w, Way::Password);
    w.drain_commands();
    // a stray Continue as guest for the Server now signed in
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 1,
    });
    let text = written(&w.drain_commands());
    assert!(text.contains("guest = true"), "{text}");
    assert!(w.view().servers[0].guest);
}

// round 2: the switch stays right across overlapping calls

fn get() -> AdminAction {
    AdminAction::GuestAccess(GuestAccessAction::Get)
}

fn set(enabled: bool) -> AdminAction {
    AdminAction::GuestAccess(GuestAccessAction::Set { enabled })
}

fn guest_rule_changed(w: &mut SettingsWindow) -> Vec<AdminAction> {
    let add = AdminAction::Access(AccessAction::AddRule {
        who: AccessPrincipal::Guest,
        rule: guest_rule(0).rule,
    });
    answer(w, &add, Ok(AdminOutcome::Done));
    requests(&w.drain_commands())
}

fn read_switch(w: &mut SettingsWindow) -> Vec<AdminAction> {
    w.send(Ev::AdminGuestAccessRequested { server: SRV.into() });
    requests(&w.drain_commands())
}

fn set_switch(w: &mut SettingsWindow, enabled: bool) -> Vec<AdminAction> {
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled,
    });
    requests(&w.drain_commands())
}

#[test]
fn a_get_wanted_while_a_get_is_open_is_sent_once_the_open_one_answers() {
    let mut w = admin();
    assert_eq!(read_switch(&mut w), vec![get()]);
    // a Guest rule changed: the open Get may predate it
    assert!(guest_rule_changed(&mut w).is_empty(), "never two Gets open");
    answer(&mut w, &get(), Ok(switch(true, false, Some(true))));
    assert_eq!(requests(&w.drain_commands()), vec![get()]);
    assert!(server_view(&w).guest_access.loading);
    answer(&mut w, &get(), Ok(switch(true, false, Some(false))));
    let v = server_view(&w).guest_access;
    assert!(
        !v.loading && v.hint.is_some(),
        "the newer answer is the one shown"
    );
    assert!(requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_guest_rule_change_during_a_set_asks_for_the_switch_after_it() {
    let mut w = admin();
    assert_eq!(set_switch(&mut w, true), vec![set(true)]);
    assert!(guest_rule_changed(&mut w).is_empty());
    answer(&mut w, &set(true), Ok(switch(true, false, Some(true))));
    assert_eq!(requests(&w.drain_commands()), vec![get()]);
    answer(&mut w, &get(), Ok(switch(true, false, Some(false))));
    assert!(server_view(&w).guest_access.hint.is_some());
}

#[test]
fn a_failed_set_that_overtook_the_first_get_ends_loaded_with_its_error_kept() {
    for get_answered_first in [true, false] {
        let mut w = admin();
        assert_eq!(read_switch(&mut w), vec![get()]);
        assert_eq!(set_switch(&mut w, true), vec![set(true)]);
        let mut next = Vec::new();
        if get_answered_first {
            answer(&mut w, &get(), Ok(switch(false, false, Some(true))));
            assert!(requests(&w.drain_commands()).is_empty());
            answer(&mut w, &set(true), Err(AdminFailure::Unreachable));
            next = requests(&w.drain_commands());
        } else {
            answer(&mut w, &set(true), Err(AdminFailure::Unreachable));
            assert!(requests(&w.drain_commands()).is_empty(), "the Get is open");
            answer(&mut w, &get(), Ok(switch(false, false, Some(true))));
            next.extend(requests(&w.drain_commands()));
        }
        assert_eq!(next, vec![get()], "get first: {get_answered_first}");
        answer(&mut w, &get(), Ok(switch(false, false, Some(true))));
        let v = server_view(&w).guest_access;
        assert!(v.loaded && !v.loading, "get first: {get_answered_first}");
        assert!(!v.enabled);
        assert!(v.error.is_some(), "the Set's error stays visible");
        // the next Set clears it
        assert_eq!(set_switch(&mut w, true), vec![set(true)]);
        assert!(server_view(&w).guest_access.error.is_none());
    }
}

#[test]
fn an_explicit_request_clears_the_error_of_a_failed_set() {
    let mut w = admin();
    assert_eq!(set_switch(&mut w, true), vec![set(true)]);
    answer(&mut w, &set(true), Err(AdminFailure::Unreachable));
    assert_eq!(requests(&w.drain_commands()), vec![get()]);
    answer(&mut w, &get(), Ok(switch(false, false, Some(true))));
    assert!(server_view(&w).guest_access.error.is_some());
    assert_eq!(read_switch(&mut w), vec![get()]);
    answer(&mut w, &get(), Ok(switch(false, false, Some(true))));
    assert!(server_view(&w).guest_access.error.is_none());
}

// round 2: one test per guard

#[test]
fn a_confirmed_lookup_pin_is_for_its_own_url_only() {
    let mut w = native();
    confirmed_lookup(&mut w, &fp("ab"));
    // a sign-in to another Server, without looking it up
    w.send(Ev::SignInSubmitted {
        url: OTHER.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: None, .. }]
    ));
    w.send(Ev::SignInSucceeded {
        url: OTHER.into(),
        username: "ann".into(),
        token_id: 1,
        token: Secret::new("t"),
    });
    let text = written(&w.drain_commands());
    assert!(!text.contains(&fp("ab").to_string()), "{text}");
}

#[test]
fn a_confirmed_lookup_pin_is_not_written_over_a_server_that_has_one() {
    let stored = fp("cd");
    let mut w = native();
    confirmed_lookup(&mut w, &fp("ab"));
    // the entry got a pin of its own meanwhile (hand-edited file)
    w.send(Ev::ConfigReloaded {
        text: format!(
            "[servers.\"{URL}\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\ntls_fingerprint = \"{stored}\"\n"
        ),
    });
    w.drain_commands();
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: Some(p), .. }] if *p == stored
    ));
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "ann".into(),
        token_id: 4,
        token: Secret::new("t"),
    });
    let text = written(&w.drain_commands());
    assert!(text.contains(&stored.to_string()), "{text}");
    assert!(!text.contains(&fp("ab").to_string()), "{text}");
}

#[test]
fn a_late_untrusted_report_after_the_confirmation_changes_nothing() {
    let mut w = native();
    untrusted_lookup(&mut w, &fp("ab"));
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: fp("ab"),
    });
    w.drain_commands();
    // the answer to the first lookup, arriving after the click
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp("cd"),
    });
    assert!(w.view().pending_certificate.is_none());
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::SignIn { pin: Some(p), .. }] if *p == fp("ab")
    ));
}

#[test]
fn a_guest_success_does_not_complete_another_kind_of_sign_in() {
    let mut w = native();
    begin(&mut w, Way::Password);
    w.send(Ev::GuestSignInSucceeded { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().servers.is_empty());
    assert!(
        w.view().server_sign_in_pending,
        "the password sign-in goes on"
    );
}

#[test]
fn a_guest_server_in_a_native_window_cannot_import_remap_suggestions() {
    let mut w = SettingsWindow::new(GUEST_DOC, Platform::default()).unwrap();
    w.drain_commands();
    let remap = w.view().remap;
    let row = remap.servers.iter().find(|s| s.url == URL).expect("listed");
    assert!(!row.import_enabled);
    w.send(Ev::RemapImportRequested { server: URL.into() });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::FetchRemapSuggestions { .. }))
    );
    // a token Server of the same window can
    let doc = "[servers.\"https://files.test\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    assert!(w.view().remap.servers.iter().any(|s| s.import_enabled));
    w.send(Ev::RemapImportRequested { server: URL.into() });
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::FetchRemapSuggestions { .. }))
    );
}

#[test]
fn a_guest_gets_no_token_list_even_when_an_answer_arrives() {
    let mut w = guest_web();
    w.drain_commands();
    w.send(Ev::OwnTokensListed(vec![]));
    w.send(Ev::OwnTokensListFailed);
    assert!(w.view().own_tokens.is_none());
    assert!(w.drain_commands().is_empty());
}

// round 3

const PINNED_DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_storage = \"file\"\ntls_fingerprint = \"abababababababababababababababababababababababababababababababab\"\n";

fn pinned_admin() -> SettingsWindow {
    SettingsWindow::new(
        PINNED_DOC,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap()
}

fn certificate_changes_and_is_trusted(w: &mut SettingsWindow) {
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: fp("ab"),
        presented: fp("cd"),
    });
    w.send(Ev::TrustNewCertificateRequested { url: SRV.into() });
    w.drain_commands();
}

#[test]
fn a_certificate_change_instead_of_a_get_answer_does_not_leave_the_switch_stuck() {
    let mut w = pinned_admin();
    assert_eq!(read_switch(&mut w), vec![get()]);
    certificate_changes_and_is_trusted(&mut w);
    assert_eq!(
        read_switch(&mut w),
        vec![get()],
        "the Get is not still open"
    );
    // the answer of the dropped call, should it ever come, is ignored
    answer(&mut w, &get(), Ok(switch(true, false, Some(true))));
    assert!(!server_view(&w).guest_access.loading || server_view(&w).guest_access.loaded);
}

#[test]
fn a_certificate_change_instead_of_a_set_answer_does_not_leave_the_switch_stuck() {
    let mut w = pinned_admin();
    assert_eq!(set_switch(&mut w, true), vec![set(true)]);
    certificate_changes_and_is_trusted(&mut w);
    assert_eq!(read_switch(&mut w), vec![get()]);
    answer(&mut w, &get(), Ok(switch(false, false, Some(true))));
    assert_eq!(
        set_switch(&mut w, true),
        vec![set(true)],
        "Sets are not refused"
    );
}

#[test]
fn an_old_error_on_a_locked_switch_is_cleared_by_the_next_answer() {
    let mut w = admin();
    assert_eq!(read_switch(&mut w), vec![get()]);
    answer(&mut w, &get(), Err(AdminFailure::Unreachable));
    assert!(server_view(&w).guest_access.error.is_some());
    assert_eq!(read_switch(&mut w), vec![get()]);
    answer(&mut w, &get(), Ok(switch(true, true, Some(true))));
    let v = server_view(&w).guest_access;
    assert!(v.locked && v.error.is_none(), "{:?}", v.error);
}

#[test]
fn the_error_of_a_click_on_a_locked_switch_survives_an_automatic_get() {
    let mut w = admin();
    assert_eq!(read_switch(&mut w), vec![get()]);
    answer(&mut w, &get(), Ok(switch(true, true, Some(true))));
    assert!(set_switch(&mut w, false).is_empty());
    assert!(server_view(&w).guest_access.error.is_some());
    assert_eq!(guest_rule_changed(&mut w), vec![get()]);
    answer(&mut w, &get(), Ok(switch(true, true, Some(true))));
    assert!(server_view(&w).guest_access.error.is_some());
}

#[test]
fn a_failed_sets_error_does_not_outlive_the_get_that_follows_it() {
    let mut w = admin();
    assert_eq!(set_switch(&mut w, true), vec![set(true)]);
    answer(&mut w, &set(true), Err(AdminFailure::Unreachable));
    assert_eq!(requests(&w.drain_commands()), vec![get()]);
    answer(&mut w, &get(), Err(AdminFailure::Unreachable));
    assert!(server_view(&w).guest_access.error.is_some());
    // a later automatic Get that works leaves no error
    assert_eq!(guest_rule_changed(&mut w), vec![get()]);
    answer(&mut w, &get(), Ok(switch(true, false, Some(true))));
    assert!(server_view(&w).guest_access.error.is_none());
}

fn same_server_pinned_after_a_confirmed_lookup() -> SettingsWindow {
    let doc = "[servers.\"https://files.test\"]\nusername = \"ann\"\ntoken_id = 3\ntoken_storage = \"file\"\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    confirmed_lookup(&mut w, &fp("ab"));
    w.send(Ev::ConfigReloaded {
        text: format!("{doc}tls_fingerprint = \"{}\"\n", fp("ab")),
    });
    w.drain_commands();
    w
}

#[test]
fn a_certificate_change_met_after_a_confirmed_lookup_still_blocks_a_sign_out() {
    let mut w = same_server_pinned_after_a_confirmed_lookup();
    w.send(Ev::SignOutRequested { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::RevokeToken { .. }]
    ));
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp("ab"),
        presented: fp("cd"),
    });
    let v = w.view();
    assert!(v.servers[0].certificate_changed.is_some(), "recorded");
    assert!(v.server_revoke_error.is_some(), "the revoke failed");
    w.send(Ev::ProceedWithoutRevoking);
    assert!(w.view().server_leaving.is_none());
}

#[test]
fn a_certificate_change_met_after_a_confirmed_lookup_ends_a_connection_test() {
    let mut w = same_server_pinned_after_a_confirmed_lookup();
    w.send(Ev::TestConnectionRequested { url: URL.into() });
    w.drain_commands();
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Testing);
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: fp("ab"),
        presented: fp("cd"),
    });
    assert_eq!(w.view().servers[0].connection, ConnectionStatus::Untested);
    assert!(w.view().servers[0].certificate_changed.is_some());
}

#[test]
fn a_guest_sign_in_for_a_signed_in_server_keeps_the_error_of_the_failed_one() {
    let mut w = native();
    offered(&mut w, true);
    begin(&mut w, Way::Password);
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::Unreachable,
    });
    assert!(w.view().server_sign_in_error.is_some());
    w.send(Ev::ConfigReloaded {
        text: format!("[servers.\"{URL}\"]\nusername = \"ann\"\ntoken_id = 3\n"),
    });
    // the Server the file brings is asked for its Databases
    w.drain_commands();
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().server_sign_in_error.is_some());
}

#[test]
fn editing_the_url_field_does_not_move_the_offer_but_it_is_for_one_url_only() {
    let mut w = native();
    offered(&mut w, true);
    // the offer belongs to the Server that was asked (Connect), not to the text
    w.send(Ev::ServerUrlEdited {
        text: " https://files.test/ ".into(),
    });
    assert_eq!(w.view().guest_offer.as_deref(), Some(URL));
    // "Continue as guest" for another URL does not work
    w.send(Ev::GuestSignInSubmitted {
        url: "https://files.tes".into(),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_same_url_is_not_looked_up_twice() {
    let mut w = native();
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    assert_eq!(w.drain_commands().len(), 1, "a second Connect does nothing");
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    // Back to step one, another URL is asked
    w.send(Ev::AddServerBack);
    w.send(Ev::ServerInfoRequested {
        url: "https://other.test".into(),
    });
    assert_eq!(w.drain_commands().len(), 1);
}

#[test]
fn a_server_stored_as_the_guest_is_not_offered_again() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.send(Ev::GuestSignInSucceeded { url: URL.into() });
    let id = w
        .drain_commands()
        .iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    w.send(Ev::ConfigWritten { id });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(ServerInfo::password_only(true)),
    });
    assert_eq!(w.view().guest_offer, None);
    w.drain_commands();
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(w.drain_commands().is_empty());
}

// The Add Server dialog

fn add_view(w: &SettingsWindow) -> AddServerView {
    w.view().add_server
}

fn offers(password: bool, sso: bool, guest_access: bool) -> ServerInfo {
    ServerInfo {
        guest_access,
        password,
        sso,
    }
}

fn answered(w: &mut SettingsWindow, info: ServerInfo) {
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Ok(info),
    });
}

#[test]
fn the_dialog_opens_at_step_one_and_looks_nothing_up_until_connect() {
    let mut w = native();
    assert!(!add_view(&w).open);
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerUrlEdited { text: URL.into() });
    // leaving the field is nothing the model hears of: only Connect looks up
    assert!(w.drain_commands().is_empty());
    let v = add_view(&w);
    assert!(v.open);
    assert_eq!(v.step, AddServerStep::Url);
    assert_eq!(v.url_text, URL);
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { url, pin: None }] if url == URL
    ));
    assert_eq!(add_view(&w).step, AddServerStep::Connecting);
}

#[test]
fn step_two_shows_exactly_what_the_server_offers() {
    for password in [false, true] {
        for sso in [false, true] {
            for guest in [false, true] {
                let mut w = native();
                w.send(Ev::AddServerOpened { url: None });
                w.send(Ev::ServerInfoRequested { url: URL.into() });
                answered(&mut w, offers(password, sso, guest));
                let v = add_view(&w);
                assert_eq!(v.step, AddServerStep::Offers);
                assert_eq!(v.url, URL);
                assert_eq!(
                    (v.password, v.sso, v.guest),
                    (password, sso, guest),
                    "offers {password} {sso} {guest}"
                );
            }
        }
    }
}

#[test]
fn a_server_that_cannot_be_reached_says_why_and_back_returns_to_the_typed_url() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerUrlEdited { text: URL.into() });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoReceived {
        url: URL.into(),
        result: Err(ConnectionFailure::Unreachable),
    });
    let v = add_view(&w);
    assert_eq!(v.step, AddServerStep::Unreachable);
    assert_eq!(
        v.reason.as_ref().map(|m| m.id),
        Some("settings-servers-error-unreachable")
    );
    assert!(!v.password && !v.sso && !v.guest);
    w.send(Ev::AddServerBack);
    let v = add_view(&w);
    assert_eq!(v.step, AddServerStep::Url);
    assert_eq!(v.url_text, URL);
    assert!(v.open);
}

#[test]
fn a_second_connect_while_one_runs_does_nothing() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::ServerInfoRequested {
        url: "https://other.test".into(),
    });
    assert_eq!(w.drain_commands().len(), 1);
    assert_eq!(add_view(&w).url, URL);
}

#[test]
fn an_answer_for_a_url_the_user_left_is_ignored() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::AddServerBack);
    answered(&mut w, offers(true, true, true));
    assert_eq!(add_view(&w).step, AddServerStep::Url);
    // closing leaves nothing either
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    w.send(Ev::AddServerClosed);
    answered(&mut w, offers(true, true, true));
    let v = add_view(&w);
    assert!(!v.open);
    assert_eq!(v.step, AddServerStep::Url);
}

#[test]
fn an_invalid_url_is_reported_at_connect_without_a_lookup() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested {
        url: "not a url".into(),
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        w.view().server_url_error.as_ref().map(|m| m.id),
        Some("settings-servers-error-invalid-url")
    );
    assert_eq!(add_view(&w).step, AddServerStep::Url);
}

#[test]
fn sign_in_on_a_guest_row_opens_step_two_for_that_url() {
    let mut w = native();
    offered(&mut w, true);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.send(Ev::GuestSignInSucceeded { url: URL.into() });
    w.drain_commands();
    assert!(!add_view(&w).open, "success closes the dialog");
    w.send(Ev::AddServerOpened {
        url: Some(URL.into()),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { url, .. }] if url == URL
    ));
    let v = add_view(&w);
    assert!(v.open);
    assert_eq!(v.step, AddServerStep::Connecting);
    answered(&mut w, offers(true, false, true));
    let v = add_view(&w);
    assert_eq!(v.step, AddServerStep::Offers);
    assert!(v.password && !v.sso);
    assert!(!v.guest, "it is the guest entry already");
}

#[test]
fn trusting_the_certificate_goes_on_without_pressing_connect_again() {
    let pin = fp("ab");
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    untrusted_lookup(&mut w, &pin);
    assert_eq!(add_view(&w).step, AddServerStep::Connecting);
    assert!(w.view().pending_certificate.is_some());
    // a Connect while the question is up does nothing
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::TrustCertificateConfirmed {
        url: URL.into(),
        fingerprint: pin.clone(),
    });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::LookUpServerInfo { pin: Some(p), .. }] if *p == pin
    ));
    answered(&mut w, offers(true, false, false));
    assert_eq!(add_view(&w).step, AddServerStep::Offers);
}

#[test]
fn a_password_sign_in_error_stays_in_the_open_dialog_and_success_closes_it() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::InvalidCredentials,
    });
    assert!(w.view().server_sign_in_error.is_some());
    let v = add_view(&w);
    assert!(v.open);
    assert_eq!(v.step, AddServerStep::Offers);
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "ann".into(),
        token_id: 7,
        token: Secret::new("tok"),
    });
    assert!(!add_view(&w).open);
}

#[test]
fn closing_the_dialog_cancels_a_sso_sign_in_and_forgets_the_errors() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(false, true, false));
    w.send(Ev::SsoSignInSubmitted { url: URL.into() });
    w.drain_commands();
    assert!(w.view().server_sign_in_sso_pending);
    w.send(Ev::AddServerClosed);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::CancelSsoSignIn { url }] if url == URL
    ));
    assert!(!w.view().server_sign_in_sso_pending);
    assert!(w.view().server_sign_in_error.is_none());
    assert!(!add_view(&w).open);
}

#[test]
fn a_failed_secret_store_brings_the_dialog_back_with_the_reason() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "ann".into(),
        password: Secret::new("pw"),
    });
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "ann".into(),
        token_id: 7,
        token: Secret::new("tok"),
    });
    assert!(!add_view(&w).open);
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    assert!(add_view(&w).open);
    assert!(w.view().server_sign_in_error.is_some());
}

// Review round: a closed dialog ends its sign-in

const URL_B: &str = "https://other.test";

fn submit_password(w: &mut SettingsWindow, url: &str, user: &str) {
    w.send(Ev::SignInSubmitted {
        url: url.into(),
        username: user.into(),
        password: Secret::new("pw"),
    });
}

fn password_sign_in_under_way() -> SettingsWindow {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, true));
    submit_password(&mut w, URL, "ann");
    w.drain_commands();
    assert!(w.view().server_sign_in_pending);
    w
}

fn late_success(w: &mut SettingsWindow, url: &str, user: &str) {
    w.send(Ev::SignInSucceeded {
        url: url.into(),
        username: user.into(),
        token_id: 7,
        token: Secret::new("tok"),
    });
}

fn late_failure(w: &mut SettingsWindow) {
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::InvalidCredentials,
    });
}

#[test]
fn closing_ends_a_password_sign_in_and_its_late_answers_change_nothing() {
    let mut w = password_sign_in_under_way();
    w.send(Ev::AddServerClosed);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::CancelSignIn { url }] if url == URL
    ));
    assert!(!w.view().server_sign_in_pending);
    // a late failure shows nothing
    late_failure(&mut w);
    assert!(w.view().server_sign_in_error.is_none());
    // a late success adds no Server, keeps the dialog closed, and the token
    // it minted is thrown away
    late_success(&mut w, URL, "ann");
    assert!(w.view().servers.is_empty());
    assert!(!add_view(&w).open);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::DiscardToken { url, token_id: 7, .. }] if url == URL
    ));
}

#[test]
fn a_dialog_reopened_for_another_server_is_not_touched_by_the_old_sign_in() {
    let mut w = password_sign_in_under_way();
    w.send(Ev::AddServerClosed);
    w.send(Ev::AddServerOpened {
        url: Some(URL_B.into()),
    });
    let cmds = w.drain_commands();
    assert!(
        matches!(&cmds[0], Cmd::CancelSignIn { url } if url == URL),
        "{cmds:?}"
    );
    late_failure(&mut w);
    assert!(w.view().server_sign_in_error.is_none());
    late_success(&mut w, URL, "ann");
    assert!(w.view().servers.is_empty());
    let v = add_view(&w);
    assert!(v.open);
    assert_eq!(v.step, AddServerStep::Connecting);
    assert_eq!(v.url_text, URL_B);
}

#[test]
fn opening_without_closing_ends_the_sign_in_too() {
    let mut w = password_sign_in_under_way();
    w.send(Ev::AddServerOpened {
        url: Some(URL_B.into()),
    });
    let cmds = w.drain_commands();
    assert!(
        matches!(&cmds[0], Cmd::CancelSignIn { url } if url == URL),
        "{cmds:?}"
    );
    assert!(!w.view().server_sign_in_pending);
}

#[test]
fn back_ends_the_sign_in_and_a_new_user_for_the_same_url_starts_clean() {
    let mut w = password_sign_in_under_way();
    w.send(Ev::AddServerBack);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::CancelSignIn { url }] if url == URL
    ));
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    w.drain_commands();
    submit_password(&mut w, URL, "bob");
    let cmds = w.drain_commands();
    assert!(
        matches!(cmds.as_slice(), [Cmd::SignIn { username, .. }] if username == "bob"),
        "{cmds:?}"
    );
    late_success(&mut w, URL, "bob");
    let v = w.view();
    assert_eq!(v.servers.len(), 1);
    assert_eq!(v.servers[0].username, "bob");
}

#[test]
fn a_certificate_question_of_a_closed_sign_in_goes_with_it() {
    let mut w = password_sign_in_under_way();
    w.send(Ev::CertificateUntrusted {
        url: URL.into(),
        fingerprint: fp("ab"),
    });
    assert!(w.view().pending_certificate.is_some());
    w.send(Ev::AddServerClosed);
    assert!(w.view().pending_certificate.is_none());
    // and the lookup of another self-signed Server is not held back by it
    w.send(Ev::AddServerOpened {
        url: Some(URL_B.into()),
    });
    w.drain_commands();
    w.send(Ev::CertificateUntrusted {
        url: URL_B.into(),
        fingerprint: fp("cd"),
    });
    assert_eq!(
        w.view().pending_certificate.map(|p| p.url),
        Some(URL_B.to_string())
    );
}

#[test]
fn a_guest_sign_in_that_is_closed_is_cancelled_too() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, true));
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.drain_commands();
    w.send(Ev::AddServerClosed);
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::CancelSignIn { url }] if url == URL
    ));
    w.send(Ev::GuestSignInSucceeded { url: URL.into() });
    assert!(w.view().servers.is_empty());
}

// one source of truth for "Continue as guest"

#[test]
fn continue_as_guest_still_works_after_a_failed_secret_store() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, true));
    submit_password(&mut w, URL, "ann");
    late_success(&mut w, URL, "ann");
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    w.drain_commands();
    let v = add_view(&w);
    assert!(v.open && v.guest);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::ConnectAsGuest { .. }]
    ));
}

#[test]
fn continue_as_guest_goes_when_the_server_turned_guest_access_off() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, true));
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    w.drain_commands();
    w.send(Ev::SignInFailed {
        reason: locate64_core::settings_window::SignInFailure::GuestAccessOff,
    });
    let v = add_view(&w);
    assert!(!v.guest, "the offer is gone from the view ...");
    assert!(v.password);
    w.send(Ev::GuestSignInSubmitted { url: URL.into() });
    assert!(w.drain_commands().is_empty(), "... and from the submit");
}

// a pinned guest row whose certificate changed

#[test]
fn signing_in_on_a_pinned_guest_row_whose_certificate_changed_says_so() {
    let stored = fp("ab");
    let doc = format!(
        "[servers.\"{URL}\"]\nguest = true\nusername = \"\"\ntls_fingerprint = \"{stored}\"\n"
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::AddServerOpened {
        url: Some(URL.into()),
    });
    w.drain_commands();
    assert_eq!(add_view(&w).step, AddServerStep::Connecting);
    w.send(Ev::CertificateChanged {
        url: URL.into(),
        pinned: stored,
        presented: fp("cd"),
    });
    let v = add_view(&w);
    assert_eq!(v.step, AddServerStep::Unreachable);
    assert_eq!(
        v.reason.map(|m| m.id),
        Some("settings-servers-error-certificate-changed")
    );
}

// a failed secret store and a dialog that has moved on

#[test]
fn a_failed_secret_store_does_not_hide_behind_a_dialog_for_another_server() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    submit_password(&mut w, URL, "ann");
    late_success(&mut w, URL, "ann");
    w.send(Ev::AddServerOpened {
        url: Some(URL_B.into()),
    });
    w.drain_commands();
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    let v = add_view(&w);
    assert_eq!(v.url_text, URL_B, "the dialog stays on the other Server");
    assert!(w.view().server_sign_in_error.is_none());
    assert_eq!(
        w.view().servers_error.map(|m| m.id),
        Some("settings-servers-error-store-secret")
    );
}

#[test]
fn a_failed_secret_store_comes_back_to_a_dialog_that_is_on_that_server_or_closed() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, true, false));
    submit_password(&mut w, URL, "ann");
    late_success(&mut w, URL, "ann");
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    let v = add_view(&w);
    assert!(v.open);
    assert_eq!(
        (v.step, v.password, v.sso),
        (AddServerStep::Offers, true, true)
    );
    assert_eq!(v.url, URL);
    assert!(w.view().servers_error.is_none());
    assert!(w.view().server_sign_in_error.is_some());
}

// Review round: the error line names its Server, and every unwanted token is revoked

#[test]
fn a_failed_secret_store_of_an_older_token_does_not_undo_a_newer_entry() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    submit_password(&mut w, URL, "ann");
    late_success(&mut w, URL, "ann");
    w.drain_commands();
    // the failure of some other token (an earlier sign-in's) is not this one's
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 99,
    });
    assert_eq!(w.view().servers.len(), 1);
    assert!(w.view().server_sign_in_error.is_none());
    assert!(w.drain_commands().is_empty());
    // this one's does
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    assert!(w.view().servers.is_empty());
}

#[test]
fn the_servers_error_of_a_failed_secret_store_names_its_server() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    submit_password(&mut w, URL, "ann");
    late_success(&mut w, URL, "ann");
    w.send(Ev::AddServerOpened {
        url: Some(URL_B.into()),
    });
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    let message = w.view().servers_error.unwrap();
    assert_eq!(
        message.args,
        vec![("url", locate64_core::MessageArg::Text(URL.into()))]
    );
}

#[test]
fn a_sign_in_to_another_server_does_not_take_the_servers_error_back() {
    let mut w = native();
    w.send(Ev::AddServerOpened { url: None });
    w.send(Ev::ServerInfoRequested { url: URL.into() });
    answered(&mut w, offers(true, false, false));
    submit_password(&mut w, URL, "ann");
    late_success(&mut w, URL, "ann");
    w.send(Ev::AddServerOpened {
        url: Some(URL_B.into()),
    });
    w.send(Ev::SecretStoreFailed {
        url: URL.into(),
        token_id: 7,
    });
    assert!(w.view().servers_error.is_some());
    // the dialog signs in to the other Server meanwhile
    w.send(Ev::ServerInfoRequested { url: URL_B.into() });
    w.send(Ev::ServerInfoReceived {
        url: URL_B.into(),
        result: Ok(offers(true, false, false)),
    });
    submit_password(&mut w, URL_B, "bob");
    late_success(&mut w, URL_B, "bob");
    assert!(
        w.view().servers_error.is_some(),
        "the message is about the other Server"
    );
}

#[test]
fn a_token_for_another_server_than_the_sign_in_under_way_is_discarded() {
    let mut w = password_sign_in_under_way();
    late_success(&mut w, URL_B, "bob");
    assert!(
        matches!(
            w.drain_commands().as_slice(),
            [Cmd::DiscardToken { url, token_id: 7, .. }] if url == URL_B
        ),
        "the unwanted token is revoked"
    );
    assert!(
        w.view().server_sign_in_pending,
        "the sign-in under way goes on"
    );
}

#[test]
fn a_discarded_token_carries_the_pin_its_sign_in_used() {
    let pin = fp("ab");
    let mut w = native();
    confirmed_lookup(&mut w, &pin);
    submit_password(&mut w, URL, "ann");
    w.drain_commands();
    w.send(Ev::AddServerClosed);
    w.drain_commands();
    late_success(&mut w, URL, "ann");
    assert!(
        matches!(
            w.drain_commands().as_slice(),
            [Cmd::DiscardToken { pin: Some(p), .. }] if *p == pin
        ),
        "the revoke can reach a self-signed Server"
    );
}
