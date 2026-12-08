//! The settings model with the web platform input: native-only sections are
//! hidden, and Appearance, language and History live in the browser's storage.

use locate64_core::search_window::Language;
use locate64_core::settings_window::{
    ListedToken, Platform, SettingsSection as Section, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, StoredPreferences, Theme,
};

fn web() -> Platform {
    Platform {
        web: true,
        remap_in_web_storage: true,
        ..Platform::default()
    }
}

fn window() -> SettingsWindow {
    SettingsWindow::new("", web()).unwrap()
}

#[test]
fn native_only_sections_are_absent_on_the_web() {
    let sections = window().view().sections;
    assert_eq!(
        sections,
        vec![
            Section::Appearance,
            Section::History,
            Section::OwnRules,
            Section::WebLinks,
            Section::Remap,
            Section::ApiTokens,
            Section::SavedSearches
        ]
    );
}

#[test]
fn native_shows_the_native_sections() {
    let w = SettingsWindow::new(
        "",
        Platform {
            native_thumbnails: true,
            ..Platform::default()
        },
    )
    .unwrap();
    let sections = w.view().sections;
    for s in [
        Section::Databases,
        Section::Servers,
        Section::Schedule,
        Section::Thumbnails,
        Section::Remap,
        Section::Appearance,
        Section::History,
    ] {
        assert!(sections.contains(&s), "{s:?}");
    }
    assert!(!sections.contains(&Section::SearchLocally));
    assert!(!sections.contains(&Section::SavedSearches));
}

#[test]
fn search_locally_follows_the_local_search_input() {
    let off = window().view().sections;
    assert!(!off.contains(&Section::SearchLocally));
    let on = SettingsWindow::new(
        "",
        Platform {
            local_search: true,
            ..web()
        },
    )
    .unwrap()
    .view()
    .sections;
    assert!(on.contains(&Section::SearchLocally));
    // never natively
    let native = SettingsWindow::new(
        "",
        Platform {
            local_search: true,
            ..Platform::default()
        },
    )
    .unwrap()
    .view()
    .sections;
    assert!(!native.contains(&Section::SearchLocally));
}

#[test]
fn the_web_model_asks_the_host_for_the_stored_preferences() {
    let mut w = window();
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::LoadPreferences, Cmd::ListOwnTokens]
    );
}

#[test]
fn loaded_preferences_apply_without_writing_and_announce() {
    let mut w = window();
    w.drain_commands();
    w.send(Ev::PreferencesLoaded(StoredPreferences {
        theme: Theme::Dark,
        language: Some(Language::De),
        history_limit: Some(40),
    }));
    let v = w.view();
    assert_eq!(v.appearance.theme, Theme::Dark);
    assert_eq!(v.appearance.language, Language::De);
    assert!(!v.appearance.language_from_os);
    assert_eq!(v.history.limit, 40);
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::ThemeChanged { theme: Theme::Dark }));
    assert!(cmds.contains(&Cmd::LanguageChanged {
        language: Language::De
    }));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. } | Cmd::StorePreferences(_)))
    );
}

#[test]
fn an_out_of_range_stored_history_limit_reads_as_the_default() {
    let mut w = window();
    w.send(Ev::PreferencesLoaded(StoredPreferences {
        theme: Theme::System,
        language: None,
        history_limit: Some(5000),
    }));
    assert_eq!(w.view().history.limit, 100);
}

#[test]
fn choices_go_to_web_storage_and_never_the_config() {
    let mut w = window();
    w.drain_commands();
    w.send(Ev::ThemeChosen(Theme::Light));
    assert_eq!(
        w.drain_commands(),
        vec![
            Cmd::StorePreferences(StoredPreferences {
                theme: Theme::Light,
                language: None,
                history_limit: None,
            }),
            Cmd::ThemeChanged {
                theme: Theme::Light
            },
        ]
    );
    w.send(Ev::LanguageChosen(Some(Language::De)));
    w.send(Ev::HistoryLimitEdited("25".into()));
    w.send(Ev::HistoryLimitCommitted);
    let cmds = w.drain_commands();
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::WriteConfig { .. })));
    assert_eq!(
        cmds.iter().rev().find_map(|c| match c {
            Cmd::StorePreferences(p) => Some(p.clone()),
            _ => None,
        }),
        Some(StoredPreferences {
            theme: Theme::Light,
            language: Some(Language::De),
            history_limit: Some(25),
        })
    );
}

#[test]
fn native_still_writes_the_config() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.drain_commands();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let cmds = w.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::WriteConfig { .. })));
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::StorePreferences(_))));
}

fn stored(theme: Theme, history_limit: Option<u32>) -> StoredPreferences {
    StoredPreferences {
        theme,
        language: None,
        history_limit,
    }
}

#[test]
fn a_late_answer_merges_with_a_choice_made_before_it() {
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Light));
    w.drain_commands();
    w.send(Ev::PreferencesLoaded(StoredPreferences {
        theme: Theme::Dark,
        language: Some(Language::De),
        history_limit: Some(40),
    }));
    let v = w.view();
    assert_eq!(v.appearance.theme, Theme::Light);
    assert_eq!(v.appearance.language, Language::De);
    assert_eq!(v.history.limit, 40);
    assert_eq!(
        w.drain_commands(),
        vec![
            Cmd::StorePreferences(StoredPreferences {
                theme: Theme::Light,
                language: Some(Language::De),
                history_limit: Some(40),
            }),
            Cmd::LanguageChanged {
                language: Language::De
            },
        ]
    );
}

#[test]
fn only_the_first_answer_counts() {
    let mut w = window();
    w.send(Ev::PreferencesLoaded(stored(Theme::Dark, None)));
    w.send(Ev::PreferencesLoaded(stored(Theme::Light, None)));
    assert_eq!(w.view().appearance.theme, Theme::Dark);
}

#[test]
fn stored_preferences_are_ignored_natively() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::PreferencesLoaded(stored(Theme::Dark, Some(7))));
    assert_eq!(w.view().appearance.theme, Theme::System);
    assert_eq!(w.view().history.limit, 100);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_stored_default_history_limit_drops_the_key() {
    let mut w = SettingsWindow::new(
        "[history]\nlimit = 7\n",
        Platform {
            web: true,
            ..Platform::default()
        },
    )
    .unwrap();
    assert_eq!(w.view().history.limit, 7);
    w.send(Ev::PreferencesLoaded(stored(Theme::System, None)));
    assert_eq!(w.view().history.limit, 100);
}

#[test]
fn a_web_platform_has_web_remap_storage_and_no_native_thumbnails() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            native_thumbnails: true,
            remap_in_web_storage: false,
            remap_servers: vec!["http://srv.test".into()],
            ..Platform::default()
        },
    )
    .unwrap();
    assert!(w.view().thumbnails.is_none());
    assert!(w.drain_commands().contains(&Cmd::LoadRemapRules {
        server: "http://srv.test".into()
    }));
}

fn token(id: i64) -> ListedToken {
    ListedToken {
        id,
        name: format!("t{id}"),
        created: 10,
    }
}

#[test]
fn the_web_model_lists_the_own_tokens() {
    let mut w = window();
    assert!(w.drain_commands().contains(&Cmd::ListOwnTokens));
    assert!(w.view().own_tokens.unwrap().loading);
    w.send(Ev::OwnTokensListed(vec![token(1), token(2)]));
    let v = w.view().own_tokens.unwrap();
    assert!(!v.loading);
    assert_eq!(v.tokens, vec![token(1), token(2)]);
    assert!(v.error.is_none());
}

#[test]
fn a_failed_listing_says_so() {
    let mut w = window();
    w.send(Ev::OwnTokensListFailed);
    let v = w.view().own_tokens.unwrap();
    assert!(!v.loading);
    assert!(v.error.is_some());
}

#[test]
fn revoking_an_own_token_removes_its_row_when_the_server_confirms() {
    let mut w = window();
    w.send(Ev::OwnTokensListed(vec![token(1), token(2)]));
    w.drain_commands();
    w.send(Ev::OwnTokenRevokeRequested { id: 1 });
    assert_eq!(w.drain_commands(), vec![Cmd::RevokeOwnToken { id: 1 }]);
    assert_eq!(w.view().own_tokens.unwrap().tokens.len(), 2);
    w.send(Ev::OwnTokenRevoked { id: 1 });
    assert_eq!(w.view().own_tokens.unwrap().tokens, vec![token(2)]);
}

#[test]
fn a_failed_revoke_keeps_the_row_and_says_so() {
    let mut w = window();
    w.send(Ev::OwnTokensListed(vec![token(1)]));
    w.send(Ev::OwnTokenRevokeRequested { id: 1 });
    w.send(Ev::OwnTokenRevokeFailed { id: 1 });
    let v = w.view().own_tokens.unwrap();
    assert_eq!(v.tokens, vec![token(1)]);
    assert!(v.error.is_some());
    assert!(v.revoking.is_empty());
}

#[test]
fn unknown_or_repeated_revokes_send_nothing() {
    let mut w = window();
    w.send(Ev::OwnTokensListed(vec![token(1)]));
    w.drain_commands();
    w.send(Ev::OwnTokenRevokeRequested { id: 9 });
    w.send(Ev::OwnTokenRevokeRequested { id: 1 });
    w.send(Ev::OwnTokenRevokeRequested { id: 1 });
    assert_eq!(w.drain_commands(), vec![Cmd::RevokeOwnToken { id: 1 }]);
}

#[test]
fn native_has_no_own_tokens() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    assert!(w.view().own_tokens.is_none());
    assert!(!w.drain_commands().contains(&Cmd::ListOwnTokens));
    w.send(Ev::OwnTokenRevokeRequested { id: 1 });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn reloading_the_own_tokens_lists_them_again() {
    let mut w = window();
    w.send(Ev::OwnTokensListFailed);
    w.drain_commands();
    w.send(Ev::OwnTokensReloadRequested);
    assert_eq!(w.drain_commands(), vec![Cmd::ListOwnTokens]);
    let v = w.view().own_tokens.unwrap();
    assert!(v.loading);
    assert!(v.error.is_none());
}

#[test]
fn own_token_answers_are_ignored_natively() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::OwnTokensReloadRequested);
    w.send(Ev::OwnTokensListed(vec![token(1)]));
    w.send(Ev::OwnTokensListFailed);
    w.send(Ev::OwnTokenRevoked { id: 1 });
    w.send(Ev::OwnTokenRevokeFailed { id: 1 });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().own_tokens.is_none());
}

#[test]
fn the_web_has_no_schedule_or_protocol_registration() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            schedule_backend: true,
            protocol_registration: true,
            ..Platform::default()
        },
    )
    .unwrap();
    assert!(w.view().protocol.is_none());
    assert!(!w.view().sections.contains(&Section::Protocol));
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| format!("{c:?}").contains("Protocol"))
    );
}
