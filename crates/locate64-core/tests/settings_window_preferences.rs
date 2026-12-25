//! Appearance, language, History and thumbnail settings of the settings
//! model, and the shortcut that opens Settings.

use locate64_core::search_window::{Key, Language, Modifiers};
use locate64_core::settings_window::{
    CloseAnswer, ColorScheme, FooterButton, Platform, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, Theme, opens_settings,
};

fn native() -> Platform {
    Platform {
        native_thumbnails: true,
        ..Platform::default()
    }
}

fn window(doc: &str) -> SettingsWindow {
    SettingsWindow::new(doc, native()).unwrap()
}

fn with_os_language(doc: &str, code: &str) -> SettingsWindow {
    SettingsWindow::new(
        doc,
        Platform {
            os_language: Some(code.into()),
            ..native()
        },
    )
    .unwrap()
}

fn written(cmds: &[Cmd]) -> String {
    cmds.iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("a WriteConfig command")
}

fn no_write(cmds: &[Cmd]) -> bool {
    !cmds.iter().any(|c| matches!(c, Cmd::WriteConfig { .. }))
}

fn parsed(text: &str) -> toml::Table {
    text.parse().unwrap()
}

// --- appearance ---

#[test]
fn theme_follows_the_os_by_default() {
    assert_eq!(window("").view().appearance.theme, Theme::System);
}

#[test]
fn theme_is_read_from_the_config() {
    let w = window("[appearance]\ntheme = \"dark\"\n");
    assert_eq!(w.view().appearance.theme, Theme::Dark);
}

#[test]
fn choosing_a_theme_writes_the_key_and_emits_theme_changed() {
    let mut w = window("# mine\n[appearance]\nunknown = 1\n");
    w.send(Ev::ThemeChosen(Theme::Light));
    let cmds = w.drain_commands();
    let text = written(&cmds);
    assert_eq!(parsed(&text)["appearance"]["theme"].as_str(), Some("light"));
    assert!(text.contains("# mine"));
    assert!(text.contains("unknown = 1"));
    assert!(cmds.contains(&Cmd::ThemeChanged {
        theme: Theme::Light
    }));
    assert_eq!(w.view().appearance.theme, Theme::Light);
}

#[test]
fn choosing_the_theme_already_in_use_does_nothing() {
    let mut w = window("[appearance]\ntheme = \"dark\"\n");
    w.send(Ev::ThemeChosen(Theme::Dark));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn language_defaults_to_the_os_language() {
    let v = with_os_language("", "de-DE").view().appearance;
    assert_eq!(v.language, Language::De);
    assert!(v.language_from_os);
}

#[test]
fn an_unsupported_os_language_falls_back_to_english() {
    let v = with_os_language("", "fr_FR").view().appearance;
    assert_eq!(v.language, Language::En);
    assert!(v.language_from_os);
}

#[test]
fn the_config_language_beats_the_os_language() {
    let w = with_os_language("[appearance]\nlanguage = \"en\"\n", "de");
    let v = w.view().appearance;
    assert_eq!(v.language, Language::En);
    assert!(!v.language_from_os);
}

#[test]
fn choosing_a_language_writes_the_key_and_emits_language_changed() {
    let mut w = window("");
    w.send(Ev::LanguageChosen(Some(Language::De)));
    let cmds = w.drain_commands();
    assert_eq!(
        parsed(&written(&cmds))["appearance"]["language"].as_str(),
        Some("de")
    );
    assert!(cmds.contains(&Cmd::LanguageChanged {
        language: Language::De
    }));
    let v = w.view().appearance;
    assert_eq!(v.language, Language::De);
    assert!(!v.language_from_os);
}

#[test]
fn choosing_follow_the_os_removes_the_language_key() {
    let mut w = with_os_language("[appearance]\nlanguage = \"en\"\n", "de");
    w.send(Ev::LanguageChosen(None));
    let cmds = w.drain_commands();
    assert!(parsed(&written(&cmds)).get("appearance").is_none());
    assert!(cmds.contains(&Cmd::LanguageChanged {
        language: Language::De
    }));
    let v = w.view().appearance;
    assert_eq!(v.language, Language::De);
    assert!(v.language_from_os);
}

#[test]
fn following_the_os_emits_no_language_change_when_the_language_stays() {
    let mut w = with_os_language("[appearance]\nlanguage = \"de\"\n", "de");
    w.send(Ev::LanguageChosen(None));
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::LanguageChanged { .. }))
    );
    assert!(w.view().appearance.language_from_os);
}

#[test]
fn following_the_os_when_already_doing_so_writes_nothing() {
    let mut w = window("");
    w.send(Ev::LanguageChosen(None));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn an_external_reload_that_changes_the_theme_emits_theme_changed() {
    let mut w = window("");
    w.send(Ev::ConfigReloaded {
        text: "[appearance]\ntheme = \"dark\"\n".into(),
    });
    assert!(
        w.drain_commands()
            .contains(&Cmd::ThemeChanged { theme: Theme::Dark })
    );
}

// --- History ---

#[test]
fn the_history_limit_defaults_to_one_hundred() {
    let h = window("").view().history;
    assert_eq!(h.limit, 100);
    assert_eq!(h.limit_text, "100");
}

#[test]
fn committing_the_history_limit_writes_the_key() {
    let mut w = window("");
    w.send(Ev::HistoryLimitEdited("250".into()));
    w.send(Ev::HistoryLimitCommitted);
    let cmds = w.drain_commands();
    assert_eq!(
        parsed(&written(&cmds))["history"]["limit"].as_integer(),
        Some(250)
    );
    assert_eq!(w.view().history.limit, 250);
}

#[test]
fn typing_the_history_limit_does_not_write_until_committed() {
    let mut w = window("");
    w.send(Ev::HistoryLimitEdited("2".into()));
    w.send(Ev::HistoryLimitEdited("25".into()));
    assert!(w.drain_commands().is_empty());
    let h = w.view().history;
    assert_eq!(h.limit_text, "25");
    assert_eq!(h.limit, 100);
}

#[test]
fn zero_is_a_valid_history_limit() {
    let mut w = window("");
    w.send(Ev::HistoryLimitEdited("0".into()));
    w.send(Ev::HistoryLimitCommitted);
    assert_eq!(
        parsed(&written(&w.drain_commands()))["history"]["limit"].as_integer(),
        Some(0)
    );
}

#[test]
fn a_bad_history_limit_shows_an_error_as_typed_and_is_never_written() {
    for bad in ["", "abc", "-1", "1001", "1.5"] {
        let mut w = window("[history]\nlimit = 50\n");
        w.send(Ev::HistoryLimitEdited(bad.into()));
        let h = w.view().history;
        assert_eq!(h.limit, 50, "{bad:?}");
        assert_eq!(h.limit_text, bad);
        assert_eq!(h.limit_error.unwrap().id, "settings-history-error-limit");
        w.send(Ev::HistoryLimitCommitted);
        assert!(no_write(&w.drain_commands()), "{bad:?}");
        // leaving the field keeps the text and its error: a line that goes when the focus
        // does moves the buttons below it (the focus rule)
        let h = w.view().history;
        assert_eq!(h.limit_text, bad, "{bad:?}");
        assert_eq!(h.limit_error.unwrap().id, "settings-history-error-limit");
        // opened again (a category asked for): the text stays, it is still the User's
        w.send(Ev::SettingsOpened { category: None });
        assert_eq!(w.view().history.limit_text, bad, "{bad:?}");
        // the text goes with the window closing
        w.send(Ev::SettingsClosed);
        let h = w.view().history;
        assert_eq!(h.limit_text, "50");
        assert!(h.limit_error.is_none());
    }
}

#[test]
fn committing_an_unchanged_history_limit_writes_nothing() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("50".into()));
    w.send(Ev::HistoryLimitCommitted);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn picking_the_default_writes_when_the_file_has_no_valid_value() {
    for doc in [
        "",
        "[history]\nlimit = 5000\n",
        "[history]\nlimit = \"x\"\n",
    ] {
        let mut w = window(doc);
        w.send(Ev::HistoryLimitEdited("100".into()));
        w.send(Ev::HistoryLimitCommitted);
        assert_eq!(
            parsed(&written(&w.drain_commands()))["history"]["limit"].as_integer(),
            Some(100),
            "{doc:?}"
        );
    }
    let mut w = window("[thumbnails]\nnetwork_limit_mb = 0\n");
    w.send(Ev::ThumbnailNetworkLimitEdited("16".into()));
    w.send(Ev::ThumbnailNetworkLimitCommitted);
    assert_eq!(
        parsed(&written(&w.drain_commands()))["thumbnails"]["network_limit_mb"].as_integer(),
        Some(16)
    );
    let mut w = window("[appearance]\ntheme = \"blue\"\n");
    w.send(Ev::ThemeChosen(Theme::System));
    assert_eq!(
        parsed(&written(&w.drain_commands()))["appearance"]["theme"].as_str(),
        Some("system")
    );
    let mut w = window("[thumbnails]\nslow_link = \"yes\"\n");
    w.send(Ev::ThumbnailSlowLinkToggled(false));
    assert_eq!(
        parsed(&written(&w.drain_commands()))["thumbnails"]["slow_link"].as_bool(),
        Some(false)
    );
}

#[test]
fn a_mount_limit_that_is_not_a_table_is_replaced() {
    let mut w = window("[thumbnails]\nmount_limit_mb = 5\n");
    w.send(Ev::ThumbnailMountLimitSet {
        mount: "/nas".into(),
        limit: "9".into(),
    });
    assert_eq!(
        parsed(&written(&w.drain_commands()))["thumbnails"]["mount_limit_mb"]["/nas"].as_integer(),
        Some(9)
    );
    assert_eq!(w.view().thumbnails.unwrap().mounts.len(), 1);
}

#[test]
fn following_the_os_drops_the_empty_appearance_table() {
    let mut w = window("[appearance]\nlanguage = \"en\"\n");
    w.send(Ev::LanguageChosen(None));
    assert!(
        parsed(&written(&w.drain_commands()))
            .get("appearance")
            .is_none()
    );
    let mut w = window("[appearance]\nlanguage = \"en\"\ntheme = \"dark\"\n");
    w.send(Ev::LanguageChosen(None));
    assert!(
        parsed(&written(&w.drain_commands()))["appearance"]
            .get("theme")
            .is_some()
    );
}

#[test]
fn a_good_limit_clears_the_error() {
    let mut w = window("");
    w.send(Ev::HistoryLimitEdited("x".into()));
    assert!(w.view().history.limit_error.is_some());
    w.send(Ev::HistoryLimitEdited("10".into()));
    assert!(w.view().history.limit_error.is_none());
}

#[test]
fn clear_history_asks_first_and_emits_the_command_once_confirmed() {
    let mut w = window("");
    w.send(Ev::HistoryClearRequested);
    assert!(w.view().history.clear_pending);
    assert!(w.drain_commands().is_empty());
    w.send(Ev::HistoryClearConfirmed);
    assert_eq!(w.drain_commands(), vec![Cmd::ClearHistory]);
    assert!(!w.view().history.clear_pending);
}

#[test]
fn clear_history_cancelled_emits_nothing() {
    let mut w = window("");
    w.send(Ev::HistoryClearRequested);
    w.send(Ev::HistoryClearCancelled);
    w.send(Ev::HistoryClearConfirmed);
    assert!(w.drain_commands().is_empty());
    assert!(!w.view().history.clear_pending);
}

// --- thumbnails ---

#[test]
fn thumbnail_defaults_are_sixteen_megabytes_and_no_slow_link() {
    let t = window("").view().thumbnails.unwrap();
    assert!(!t.slow_link);
    assert_eq!(t.network_limit_mb, 16);
    assert!(t.mounts.is_empty());
}

#[test]
fn the_slow_link_toggle_writes_its_key() {
    let mut w = window("");
    w.send(Ev::ThumbnailSlowLinkToggled(true));
    assert_eq!(
        parsed(&written(&w.drain_commands()))["thumbnails"]["slow_link"].as_bool(),
        Some(true)
    );
    assert!(w.view().thumbnails.unwrap().slow_link);
}

#[test]
fn the_network_limit_writes_on_commit_and_rejects_bad_values() {
    let mut w = window("");
    w.send(Ev::ThumbnailNetworkLimitEdited("64".into()));
    assert!(w.drain_commands().is_empty());
    w.send(Ev::ThumbnailNetworkLimitCommitted);
    assert_eq!(
        parsed(&written(&w.drain_commands()))["thumbnails"]["network_limit_mb"].as_integer(),
        Some(64)
    );
    for bad in ["", "0", "abc", "10001"] {
        w.send(Ev::ThumbnailNetworkLimitEdited(bad.into()));
        let t = w.view().thumbnails.unwrap();
        assert_eq!(t.network_limit_mb, 64);
        assert_eq!(t.network_limit_text, bad);
        assert_eq!(
            t.network_limit_error.unwrap().id,
            "settings-thumbnails-error-limit"
        );
        w.send(Ev::ThumbnailNetworkLimitCommitted);
        assert!(no_write(&w.drain_commands()), "{bad:?}");
        // the text and its error stay when the focus leaves (the focus rule)
        let t = w.view().thumbnails.unwrap();
        assert_eq!(t.network_limit_text, bad, "{bad:?}");
        assert!(t.network_limit_error.is_some(), "{bad:?}");
        w.send(Ev::SettingsOpened { category: None });
        assert_eq!(w.view().thumbnails.unwrap().network_limit_text, bad);
        w.send(Ev::SettingsClosed);
        let t = w.view().thumbnails.unwrap();
        assert_eq!(t.network_limit_text, "64");
        assert!(t.network_limit_error.is_none());
    }
}

#[test]
fn unchanged_thumbnail_values_write_nothing() {
    let mut w = window("[thumbnails]\nslow_link = true\nnetwork_limit_mb = 32\n");
    w.send(Ev::ThumbnailSlowLinkToggled(true));
    w.send(Ev::ThumbnailNetworkLimitEdited("32".into()));
    w.send(Ev::ThumbnailNetworkLimitCommitted);
    w.send(Ev::ThumbnailMountLimitSet {
        mount: "/nas".into(),
        limit: "8".into(),
    });
    w.drain_commands();
    w.send(Ev::ThumbnailMountLimitSet {
        mount: " /nas ".into(),
        limit: "8".into(),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn edits_keep_comments_next_to_the_keys() {
    let mut w = window(
        "[history]\nlimit = 50 # mine\n[thumbnails]\nslow_link = false # slow\n[thumbnails.mount_limit_mb]\n\"/nas\" = 8 # nas\n",
    );
    w.send(Ev::HistoryLimitEdited("60".into()));
    w.send(Ev::HistoryLimitCommitted);
    w.send(Ev::ThumbnailSlowLinkToggled(true));
    w.send(Ev::ThumbnailMountLimitSet {
        mount: "/nas".into(),
        limit: "9".into(),
    });
    let text = w
        .drain_commands()
        .iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text.clone()),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert!(text.contains("limit = 60 # mine"), "{text}");
    assert!(text.contains("slow_link = true # slow"), "{text}");
    assert!(text.contains("\"/nas\" = 9 # nas"), "{text}");
}

#[test]
fn a_per_mount_limit_is_stored_by_mount_path() {
    let mut w = window("");
    w.send(Ev::ThumbnailMountLimitSet {
        mount: "/mnt/nas".into(),
        limit: "256".into(),
    });
    let t = parsed(&written(&w.drain_commands()));
    assert_eq!(
        t["thumbnails"]["mount_limit_mb"]["/mnt/nas"].as_integer(),
        Some(256)
    );
    let view = w.view().thumbnails.unwrap();
    assert_eq!(view.mounts.len(), 1);
    assert_eq!(view.mounts[0].mount, "/mnt/nas");
    assert_eq!(view.mounts[0].limit_mb, 256);
}

#[test]
fn a_per_mount_limit_can_be_edited_and_removed() {
    let mut w = window("[thumbnails.mount_limit_mb]\n\"/mnt/nas\" = 32\n");
    w.send(Ev::ThumbnailMountLimitSet {
        mount: "/mnt/nas".into(),
        limit: "64".into(),
    });
    assert_eq!(w.view().thumbnails.unwrap().mounts[0].limit_mb, 64);
    w.drain_commands();
    w.send(Ev::ThumbnailMountLimitRemoved {
        mount: "/mnt/nas".into(),
    });
    let text = written(&w.drain_commands());
    assert!(
        parsed(&text)
            .get("thumbnails")
            .and_then(|t| t.get("mount_limit_mb"))
            .is_none()
    );
    assert!(w.view().thumbnails.unwrap().mounts.is_empty());
}

#[test]
fn removing_a_mount_limit_trims_the_mount_like_setting_does() {
    let mut w = window("");
    w.send(Ev::ThumbnailMountLimitSet {
        mount: " /mnt/nas ".into(),
        limit: "5".into(),
    });
    w.drain_commands();
    w.send(Ev::ThumbnailMountLimitRemoved {
        mount: " /mnt/nas ".into(),
    });
    assert!(w.view().thumbnails.unwrap().mounts.is_empty());
}

#[test]
fn a_bad_per_mount_limit_is_refused() {
    let mut w = window("");
    for (mount, limit) in [("/mnt/nas", "0"), ("/mnt/nas", "x")] {
        w.send(Ev::ThumbnailMountLimitSet {
            mount: mount.into(),
            limit: limit.into(),
        });
        assert!(no_write(&w.drain_commands()), "{mount:?} {limit:?}");
        let t = w.view().thumbnails.unwrap();
        assert!(t.mounts.is_empty());
        assert!(t.mount_error.is_some());
    }
}

// --- committing the typed per-mount limit (settings-save/03) ---

fn type_mount(w: &mut SettingsWindow, mount: &str, limit: &str) {
    w.send(Ev::ThumbnailMountLimitEdited {
        mount: mount.into(),
        limit: limit.into(),
    });
}

fn commit_mount(w: &mut SettingsWindow, mount: &str, limit: &str) {
    w.send(Ev::ThumbnailMountLimitSet {
        mount: mount.into(),
        limit: limit.into(),
    });
}

fn typed_mount(w: &SettingsWindow) -> (String, String) {
    let t = w.view().thumbnails.unwrap();
    (t.new_mount, t.new_limit)
}

#[test]
fn committing_a_typed_mount_limit_writes_it_once_and_empties_the_fields() {
    let mut w = window("");
    type_mount(&mut w, "/mnt/nas", "8");
    assert_eq!(w.view().footer.button, FooterButton::Save);
    assert!(no_write(&w.drain_commands()));
    commit_mount(&mut w, "/mnt/nas", "8");
    let t = parsed(&written(&w.drain_commands()));
    assert_eq!(
        t["thumbnails"]["mount_limit_mb"]["/mnt/nas"].as_integer(),
        Some(8)
    );
    assert_eq!(typed_mount(&w), (String::new(), String::new()));
    assert_eq!(w.view().footer.button, FooterButton::Close);
    commit_mount(&mut w, "", ""); // the blur after Return
    assert!(no_write(&w.drain_commands()));
}

#[test]
fn a_half_filled_mount_limit_is_kept_without_an_error() {
    let mut w = window("");
    for (mount, limit) in [("/mnt/nas", ""), ("  ", "5")] {
        type_mount(&mut w, mount, limit);
        commit_mount(&mut w, mount, limit);
        assert!(no_write(&w.drain_commands()));
        assert_eq!(w.view().thumbnails.unwrap().mount_error, None);
        assert_eq!(typed_mount(&w), (mount.into(), limit.into()));
        assert_eq!(w.view().footer.button, FooterButton::Save);
    }
    type_mount(&mut w, "", "");
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn an_invalid_mount_limit_shows_its_error_and_stays_pending() {
    let mut w = window("");
    type_mount(&mut w, "/mnt/nas", "0");
    commit_mount(&mut w, "/mnt/nas", "0");
    assert!(no_write(&w.drain_commands()));
    assert!(w.view().thumbnails.unwrap().mount_error.is_some());
    assert_eq!(w.view().footer.button, FooterButton::Save);
}

#[test]
fn the_footers_save_writes_a_typed_mount_limit_or_says_what_is_missing() {
    let mut w = window("");
    type_mount(&mut w, "/mnt/nas", "");
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty(), "stays open");
    assert_eq!(
        w.view().thumbnails.unwrap().mount_error.unwrap().id,
        "settings-thumbnails-error-limit"
    );
    type_mount(&mut w, "/mnt/nas", "8");
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    written(&cmds);
    for c in cmds {
        if let Cmd::WriteConfig { id, .. } = c {
            w.send(Ev::ConfigWritten { id });
        }
    }
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn discard_drops_a_typed_mount_limit() {
    let mut w = window("");
    type_mount(&mut w, "/mnt/nas", "8");
    w.send(Ev::CloseRequested);
    assert_eq!(
        w.view().close_question.unwrap().pending[0].id,
        "settings-pending-mount-limit"
    );
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    let cmds = w.drain_commands();
    assert!(no_write(&cmds) && cmds.contains(&Cmd::CloseWindow));
    assert_eq!(typed_mount(&w), (String::new(), String::new()));
}

#[test]
fn thumbnail_settings_are_native_only() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    assert!(w.view().thumbnails.is_none());
    w.send(Ev::ThumbnailSlowLinkToggled(true));
    assert!(w.drain_commands().is_empty());
}

// --- keyboard ---

fn mods(ctrl: bool, meta: bool) -> Modifiers {
    Modifiers {
        ctrl,
        meta,
        ..Modifiers::default()
    }
}

#[test]
fn ctrl_comma_opens_settings_off_macos() {
    assert!(opens_settings(Key::Char(','), mods(true, false), false));
    assert!(!opens_settings(Key::Char(','), mods(false, true), false));
    assert!(!opens_settings(Key::Char(','), mods(false, false), false));
}

#[test]
fn cmd_comma_opens_settings_on_macos() {
    assert!(opens_settings(Key::Char(','), mods(false, true), true));
    assert!(!opens_settings(Key::Char(','), mods(true, false), true));
}

#[test]
fn other_keys_or_extra_modifiers_do_not_open_settings() {
    assert!(!opens_settings(Key::Char('.'), mods(true, false), false));
    let alt = Modifiers {
        ctrl: true,
        alt: true,
        ..Modifiers::default()
    };
    assert!(!opens_settings(Key::Char(','), alt, false));
}

// --- OS colour scheme ---

#[test]
fn the_system_theme_follows_the_os_colour_scheme_live() {
    let mut w = window("");
    assert_eq!(w.view().appearance.color_scheme, ColorScheme::Light);
    w.send(Ev::OsColorSchemeChanged(ColorScheme::Dark));
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::ColorSchemeChanged {
        scheme: ColorScheme::Dark
    }));
    assert_eq!(w.view().appearance.color_scheme, ColorScheme::Dark);
    assert!(no_write(&cmds));
}

#[test]
fn a_fixed_theme_ignores_the_os_colour_scheme() {
    let mut w = window("[appearance]\ntheme = \"light\"\n");
    w.send(Ev::OsColorSchemeChanged(ColorScheme::Dark));
    let cmds = w.drain_commands();
    assert!(cmds.is_empty());
    assert_eq!(w.view().appearance.color_scheme, ColorScheme::Light);
}

#[test]
fn choosing_system_applies_the_os_colour_scheme() {
    let mut w = window("[appearance]\ntheme = \"light\"\n");
    w.send(Ev::OsColorSchemeChanged(ColorScheme::Dark));
    w.send(Ev::ThemeChosen(Theme::System));
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::ColorSchemeChanged {
        scheme: ColorScheme::Dark
    }));
}

#[test]
fn the_theme_can_be_read_from_config_text_without_a_window() {
    use locate64_core::settings_window::theme_from_text;
    assert_eq!(
        theme_from_text("[appearance]\ntheme = \"dark\"\n"),
        Theme::Dark
    );
    assert_eq!(theme_from_text(""), Theme::System);
    assert_eq!(theme_from_text("not [ toml"), Theme::System);
}

#[test]
fn the_language_in_use_resolves_from_config_text_and_os_locale() {
    use locate64_core::settings_window::language_from_text;
    assert_eq!(language_from_text("", Some("de_DE.UTF-8")), Language::De);
    assert_eq!(language_from_text("", Some("fr_FR")), Language::En);
    assert_eq!(language_from_text("", None), Language::En);
    let en = "[appearance]\nlanguage = \"en\"\n";
    assert_eq!(language_from_text(en, Some("de")), Language::En);
    assert_eq!(language_from_text("not [ toml", Some("de")), Language::De);
}

#[test]
fn a_config_text_that_does_not_parse_has_no_theme() {
    use locate64_core::settings_window::try_theme_from_text;
    assert_eq!(try_theme_from_text("not [ toml"), None);
    assert_eq!(try_theme_from_text(""), Some(Theme::System));
    assert_eq!(
        try_theme_from_text("[appearance]\ntheme = \"dark\"\n"),
        Some(Theme::Dark)
    );
}

#[test]
fn the_history_limit_of_config_text_is_the_default_unless_valid() {
    use locate64_core::settings_window::{HISTORY_LIMIT_DEFAULT, history_limit_from_text};
    assert_eq!(history_limit_from_text(""), HISTORY_LIMIT_DEFAULT);
    assert_eq!(history_limit_from_text("[history]\nlimit = 25\n"), 25);
    assert_eq!(history_limit_from_text("[history]\nlimit = 0\n"), 0);
    assert_eq!(
        history_limit_from_text("[history]\nlimit = -1\n"),
        HISTORY_LIMIT_DEFAULT
    );
    assert_eq!(
        history_limit_from_text("not = [toml"),
        HISTORY_LIMIT_DEFAULT
    );
}

fn write_id(cmds: &[Cmd]) -> u64 {
    cmds.iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a WriteConfig command")
}

#[test]
fn a_changed_history_limit_is_announced_once_the_config_is_written() {
    let mut w = window("");
    w.send(Ev::HistoryLimitEdited("5".into()));
    w.send(Ev::HistoryLimitCommitted);
    let cmds = w.drain_commands();
    assert!(!cmds.contains(&Cmd::HistoryLimitChanged { limit: 5 }));
    w.send(Ev::ConfigWritten {
        id: write_id(&cmds),
    });
    assert!(
        w.drain_commands()
            .contains(&Cmd::HistoryLimitChanged { limit: 5 })
    );
}

#[test]
fn a_failed_config_write_does_not_announce_the_history_limit() {
    let mut w = window("");
    w.send(Ev::HistoryLimitEdited("5".into()));
    w.send(Ev::HistoryLimitCommitted);
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::HistoryLimitChanged { .. }))
    );
}

#[test]
fn a_write_that_leaves_the_history_limit_alone_announces_nothing() {
    let mut w = window("");
    w.send(Ev::ThemeChosen(Theme::Dark));
    let id = write_id(&w.drain_commands());
    w.send(Ev::ConfigWritten { id });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::HistoryLimitChanged { .. }))
    );
}

// --- the file changes a General field while it is being edited ---

fn reloaded(w: &mut SettingsWindow, text: &str) {
    w.send(Ev::ConfigReloaded { text: text.into() });
    w.drain_commands();
}

#[test]
fn an_outside_change_to_the_history_limit_being_edited_marks_the_field() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    reloaded(&mut w, "[history]\nlimit = 60\n");
    let h = w.view().history;
    assert_eq!(h.limit_text, "70");
    assert_eq!(h.limit, 60);
    assert_eq!(h.limit_conflict.as_deref(), Some("60"));
    // leaving the field does not overwrite the file's value
    w.send(Ev::HistoryLimitCommitted);
    assert!(no_write(&w.drain_commands()));
    assert_eq!(w.view().history.limit_conflict.as_deref(), Some("60"));
    assert_eq!(w.view().history.limit_text, "70");
}

#[test]
fn the_history_limit_in_conflict_takes_the_files_value_or_keeps_mine() {
    use locate64_core::settings_window::FieldId;
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    reloaded(&mut w, "[history]\nlimit = 60\n");
    w.send(Ev::FieldFileValueUsed {
        field: FieldId::HistoryLimit,
    });
    let h = w.view().history;
    assert_eq!((h.limit_text.as_str(), h.limit_conflict), ("60", None));
    assert!(no_write(&w.drain_commands()));

    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    reloaded(&mut w, "[history]\nlimit = 60\n");
    w.send(Ev::FieldMineKept {
        field: FieldId::HistoryLimit,
    });
    assert_eq!(
        parsed(&written(&w.drain_commands()))["history"]["limit"].as_integer(),
        Some(70)
    );
    let h = w.view().history;
    assert_eq!((h.limit, h.limit_conflict), (70, None));
}

#[test]
fn a_history_limit_typed_to_what_the_file_now_has_is_no_conflict() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("60".into()));
    reloaded(&mut w, "[history]\nlimit = 60\n");
    assert_eq!(w.view().history.limit_conflict, None);
    // a field that was not being edited just follows the file
    let mut w = window("[history]\nlimit = 50\n");
    reloaded(&mut w, "[history]\nlimit = 60\n");
    let h = w.view().history;
    assert_eq!((h.limit_text.as_str(), h.limit_conflict), ("60", None));
    // a file change elsewhere is no conflict
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    reloaded(
        &mut w,
        "[history]\nlimit = 50\n[appearance]\ntheme = \"dark\"\n",
    );
    assert_eq!(w.view().history.limit_conflict, None);
}

#[test]
fn an_outside_change_to_the_network_limit_being_edited_marks_the_field() {
    use locate64_core::settings_window::FieldId;
    let mut w = window("[thumbnails]\nnetwork_limit_mb = 4\n");
    w.send(Ev::ThumbnailNetworkLimitEdited("8".into()));
    reloaded(&mut w, "[thumbnails]\nnetwork_limit_mb = 6\n");
    let t = w.view().thumbnails.unwrap();
    assert_eq!(t.network_limit_text, "8");
    assert_eq!(t.network_limit_conflict.as_deref(), Some("6"));
    w.send(Ev::ThumbnailNetworkLimitCommitted);
    assert!(no_write(&w.drain_commands()));
    w.send(Ev::FieldMineKept {
        field: FieldId::NetworkLimit,
    });
    assert_eq!(
        parsed(&written(&w.drain_commands()))["thumbnails"]["network_limit_mb"].as_integer(),
        Some(8)
    );
    assert_eq!(w.view().thumbnails.unwrap().network_limit_conflict, None);

    let mut w = window("[thumbnails]\nnetwork_limit_mb = 4\n");
    w.send(Ev::ThumbnailNetworkLimitEdited("8".into()));
    reloaded(&mut w, "[thumbnails]\nnetwork_limit_mb = 6\n");
    w.send(Ev::FieldFileValueUsed {
        field: FieldId::NetworkLimit,
    });
    let t = w.view().thumbnails.unwrap();
    assert_eq!(
        (t.network_limit_text.as_str(), t.network_limit_conflict),
        ("6", None)
    );
}

fn write_id_of(cmds: &[Cmd]) -> u64 {
    cmds.iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a WriteConfig command")
}

#[test]
fn a_limit_written_while_the_file_changed_it_too_is_refused_in_conflict_not_written_over() {
    use locate64_core::settings_window::FieldId;
    // History
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::HistoryLimitCommitted);
    let id = write_id_of(&w.drain_commands());
    w.send(Ev::ConfigWriteRefused {
        id,
        current: "[history]\nlimit = 60\n".into(),
    });
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { text, .. } if text.contains("70"))),
        "{cmds:?}"
    );
    let h = w.view().history;
    assert_eq!(
        (h.limit, h.limit_text.as_str(), h.limit_conflict.as_deref()),
        (60, "70", Some("60"))
    );
    w.send(Ev::FieldMineKept {
        field: FieldId::HistoryLimit,
    });
    assert_eq!(
        parsed(&written(&w.drain_commands()))["history"]["limit"].as_integer(),
        Some(70)
    );

    // the network limit
    let mut w = window("[thumbnails]\nnetwork_limit_mb = 4\n");
    w.send(Ev::ThumbnailNetworkLimitEdited("8".into()));
    w.send(Ev::ThumbnailNetworkLimitCommitted);
    let id = write_id_of(&w.drain_commands());
    w.send(Ev::ConfigWriteRefused {
        id,
        current: "[thumbnails]\nnetwork_limit_mb = 6\n".into(),
    });
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { text, .. } if text.contains("= 8"))),
        "{cmds:?}"
    );
    let t = w.view().thumbnails.unwrap();
    assert_eq!(
        (
            t.network_limit_text.as_str(),
            t.network_limit_conflict.as_deref()
        ),
        ("8", Some("6"))
    );

    // a file that changed it to what we wrote is no conflict
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::HistoryLimitCommitted);
    let id = write_id_of(&w.drain_commands());
    w.send(Ev::ConfigWriteRefused {
        id,
        current: "[history]\nlimit = 70\n[appearance]\ntheme = \"dark\"\n".into(),
    });
    w.drain_commands();
    assert_eq!(w.view().history.limit_conflict, None);
}

#[test]
fn keeping_mine_with_text_the_field_does_not_take_keeps_the_text_the_error_and_the_conflict() {
    use locate64_core::settings_window::FieldId;
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    reloaded(&mut w, "[history]\nlimit = 60\n");
    w.send(Ev::HistoryLimitEdited("abc".into()));
    w.send(Ev::FieldMineKept {
        field: FieldId::HistoryLimit,
    });
    assert!(no_write(&w.drain_commands()));
    let h = w.view().history;
    assert_eq!(h.limit_text, "abc");
    assert!(h.limit_error.is_some());
    assert_eq!(h.limit_conflict.as_deref(), Some("60"));
    assert_eq!(h.limit, 60);
}

#[test]
fn a_limit_whose_write_failed_is_not_written_over_a_file_that_changed_it_meanwhile() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::HistoryLimitCommitted);
    let id = write_id_of(&w.drain_commands());
    w.send(Ev::ConfigWriteFailed { id });
    w.drain_commands();
    reloaded(&mut w, "[history]\nlimit = 60\n");
    let cmds = w.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { text, .. } if text.contains("70"))),
        "{cmds:?}"
    );
    let h = w.view().history;
    assert_eq!(
        (h.limit, h.limit_text.as_str(), h.limit_conflict.as_deref()),
        (60, "70", Some("60"))
    );
}

#[test]
fn a_limit_in_conflict_is_not_kept_for_a_later_write_when_the_window_gives_up_writing() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::HistoryLimitCommitted);
    let mut id = write_id_of(&w.drain_commands());
    // refused again and again for other reasons, until the last one also changes the limit
    for n in 0..5 {
        let current = if n == 4 {
            "[history]\nlimit = 60\n".to_string()
        } else {
            format!("[history]\nlimit = 50\n# edit {n}\n")
        };
        w.send(Ev::ConfigWriteRefused { id, current });
        let cmds = w.drain_commands();
        if n < 4 {
            id = write_id_of(&cmds);
        }
    }
    // a later edit elsewhere writes the file; the limit of ours is not in it
    w.send(Ev::ThemeChosen(Theme::Dark));
    let text = written(&w.drain_commands());
    assert_eq!(
        parsed(&text)["history"]["limit"].as_integer(),
        Some(60),
        "{text}"
    );
}

#[test]
fn a_limit_typed_after_the_write_is_kept_when_the_write_is_refused_in_conflict() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::HistoryLimitCommitted);
    let id = write_id_of(&w.drain_commands());
    w.send(Ev::HistoryLimitEdited("90".into()));
    w.send(Ev::ConfigWriteRefused {
        id,
        current: "[history]\nlimit = 60\n".into(),
    });
    w.drain_commands();
    let h = w.view().history;
    assert_eq!(
        (h.limit_text.as_str(), h.limit_conflict.as_deref()),
        ("90", Some("60"))
    );
}

#[test]
fn closing_settings_commits_a_valid_limit_and_drops_only_the_rest() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::ThumbnailNetworkLimitEdited("abc".into()));
    w.drain_commands();
    w.send(Ev::SettingsClosed);
    let doc = parsed(&written(&w.drain_commands()));
    assert_eq!(doc["history"]["limit"].as_integer(), Some(70));
    assert!(doc.get("thumbnails").is_none());
    assert_eq!(w.view().history.limit_text, "70");
    assert_eq!(w.view().thumbnails.unwrap().network_limit_text, "16");
}

#[test]
fn a_limit_waiting_for_the_files_value_or_mine_survives_settings_opened_again() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    reloaded(&mut w, "[history]\nlimit = 60\n");
    assert_eq!(w.view().history.limit_conflict.as_deref(), Some("60"));
    w.send(Ev::SettingsOpened { category: None });
    let h = w.view().history;
    assert_eq!(h.limit_text, "70");
    assert_eq!(h.limit_conflict.as_deref(), Some("60"));
    // closing decides nothing for a conflict: the text goes, nothing is written
    w.drain_commands();
    w.send(Ev::SettingsClosed);
    assert!(no_write(&w.drain_commands()));
    assert_eq!(w.view().history.limit_conflict, None);
}

#[test]
fn saving_on_closing_commits_a_valid_limit_still_being_typed_and_not_an_invalid_one() {
    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::ThumbnailNetworkLimitEdited("32".into()));
    w.send(Ev::FooterPressed);
    let cmds = w.drain_commands();
    let doc = parsed(&written(&cmds));
    assert_eq!(doc["history"]["limit"].as_integer(), Some(70));
    assert_eq!(doc["thumbnails"]["network_limit_mb"].as_integer(), Some(32));

    let mut w = window("[history]\nlimit = 50\n");
    w.send(Ev::HistoryLimitEdited("abc".into()));
    w.send(Ev::FooterPressed);
    assert!(no_write(&w.drain_commands()));
}
