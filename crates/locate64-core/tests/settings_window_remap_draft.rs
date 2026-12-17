//! Opening Settings from a `locate64://` link whose path no rule maps: the
//! model opens at the Remap rules with a rule for the prefix half-filled.

use locate64_core::settings_window::{
    Platform, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};

const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"ann\"\n";

fn window() -> SettingsWindow {
    SettingsWindow::new(DOC, Platform::default()).unwrap()
}

fn draft_request() -> Ev {
    Ev::RemapRuleDraftRequested {
        server: "http://srv.test".into(),
        prefix: "/srv/share".into(),
    }
}

#[test]
fn there_is_no_draft_until_a_link_asks_for_one() {
    assert!(window().view().remap.draft.is_none());
}

#[test]
fn a_draft_shows_the_server_and_the_prefix_with_an_empty_target() {
    let mut w = window();
    w.send(draft_request());
    let d = w.view().remap.draft.unwrap();
    assert_eq!(
        (d.server.as_str(), d.from.as_str(), d.to.as_str()),
        ("http://srv.test", "/srv/share", "")
    );
    assert!(d.error.is_none());
}

#[test]
fn a_draft_for_an_unknown_server_is_ignored() {
    let mut w = window();
    w.send(Ev::RemapRuleDraftRequested {
        server: "http://other".into(),
        prefix: "/srv".into(),
    });
    assert!(w.view().remap.draft.is_none());
}

#[test]
fn confirming_adds_the_rule_through_the_normal_path_and_clears_the_draft() {
    let mut w = window();
    w.drain_commands();
    w.send(draft_request());
    w.send(Ev::RemapRuleDraftTargetEdited {
        to: "/mnt/share".into(),
    });
    w.send(Ev::RemapRuleDraftConfirmed);

    assert!(w.view().remap.draft.is_none());
    let server = &w.view().remap.servers[0];
    assert_eq!(
        (server.rules[0].from.as_str(), server.rules[0].to.as_str()),
        ("/srv/share", "/mnt/share")
    );
    let wrote = w.drain_commands().into_iter().any(
        |c| matches!(c, Cmd::WriteConfig { text, .. } if text.contains("/srv/share") && text.contains("/mnt/share")),
    );
    assert!(wrote, "the rule is written to the config at once");
}

#[test]
fn a_refused_rule_keeps_the_draft_with_the_reason() {
    let mut w = window();
    w.send(draft_request());
    // The target is still empty.
    w.send(Ev::RemapRuleDraftConfirmed);
    let d = w.view().remap.draft.unwrap();
    assert_eq!(d.error.unwrap().id, "settings-remap-error-to-empty");
    assert!(w.view().remap.servers[0].rules.is_empty());
}

#[test]
fn cancelling_drops_the_draft() {
    let mut w = window();
    w.send(draft_request());
    w.send(Ev::RemapRuleDraftCancelled);
    assert!(w.view().remap.draft.is_none());
}

#[test]
fn a_normalised_link_server_finds_the_config_spelling_and_the_draft_uses_it() {
    let mut w = SettingsWindow::new(
        "[servers.\"http://SRV.test/\"]\nusername = \"ann\"\n",
        Platform::default(),
    )
    .unwrap();
    w.send(Ev::RemapRuleDraftRequested {
        server: "http://srv.test".into(),
        prefix: "/srv/share".into(),
    });
    let d = w.view().remap.draft.expect("matched");
    assert_eq!(d.server, "http://SRV.test/");
    w.send(Ev::RemapRuleDraftTargetEdited { to: "/mnt".into() });
    w.send(Ev::RemapRuleDraftConfirmed);
    assert_eq!(w.view().remap.servers[0].rules.len(), 1);
}

#[test]
fn a_draft_opens_the_category_that_holds_the_remap_rules() {
    let mut w = window();
    w.send(draft_request());
    assert_eq!(
        w.view().category,
        locate64_core::settings_window::SettingsCategory::WebLinks
    );
}
