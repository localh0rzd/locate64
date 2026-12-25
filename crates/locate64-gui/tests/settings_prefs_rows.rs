//! The Appearance, History and thumbnail parts of the Settings window, and the
//! SSO button of the Add Server dialog: view state to plain texts, controls to
//! model events.

use locate64_core::search_window::Language;
use locate64_core::settings_window::{
    ColorScheme, Platform, SettingsWindow, SettingsWindowEvent as Ev, Theme,
};
use locate64_gui::settings_prefs_rows::{
    block, clear_confirmed_event, language_chosen, language_labels, sso_start_event,
    sso_waiting_text, theme_chosen, theme_labels,
};

fn platform() -> Platform {
    Platform {
        native_thumbnails: true,
        ..Platform::default()
    }
}

fn window() -> SettingsWindow {
    SettingsWindow::new("", platform()).unwrap()
}

#[test]
fn theme_and_language_choices_follow_the_model() {
    let mut w = window();
    assert_eq!(theme_labels(), ["Follow the system", "Light", "Dark"]);
    assert_eq!(
        language_labels(),
        ["Follow the system", "English", "Deutsch"]
    );
    let b = block(&w.view());
    assert_eq!(b.theme_choice, 0);
    assert_eq!(b.language_choice, 0);

    w.send(Ev::ThemeChosen(Theme::Dark));
    w.send(Ev::LanguageChosen(Some(Language::De)));
    let b = block(&w.view());
    assert_eq!(b.theme_choice, 2);
    assert_eq!(b.language_choice, 2);
    assert_eq!(w.view().appearance.color_scheme, ColorScheme::Dark);
}

#[test]
fn choosing_by_index_sends_the_matching_event() {
    assert_eq!(theme_chosen(1), Some(Ev::ThemeChosen(Theme::Light)));
    assert_eq!(theme_chosen(2), Some(Ev::ThemeChosen(Theme::Dark)));
    assert_eq!(theme_chosen(3), None);
    assert_eq!(language_chosen(0), Some(Ev::LanguageChosen(None)));
    assert_eq!(
        language_chosen(1),
        Some(Ev::LanguageChosen(Some(Language::En)))
    );
    assert_eq!(
        language_chosen(2),
        Some(Ev::LanguageChosen(Some(Language::De)))
    );
    assert_eq!(language_chosen(3), None);
}

#[test]
fn the_history_limit_shows_what_was_typed_and_why_it_is_refused() {
    let mut w = window();
    let b = block(&w.view());
    assert_eq!(b.history_limit, "100");
    assert_eq!(b.history_error, "");

    w.send(Ev::HistoryLimitEdited("5000".into()));
    let b = block(&w.view());
    assert_eq!(b.history_limit, "5000");
    assert_eq!(b.history_error, "Enter a number from 0 to 1000.");
}

#[test]
fn the_answer_to_clearing_history_is_a_model_event() {
    assert_eq!(clear_confirmed_event(true), Ev::HistoryClearConfirmed);
    assert_eq!(clear_confirmed_event(false), Ev::HistoryClearCancelled);
}

#[test]
fn thumbnail_settings_list_the_mount_limits_and_errors() {
    let mut w = SettingsWindow::new(
        "[thumbnails]\nslow_link = true\nnetwork_limit_mb = 32\n[thumbnails.mount_limit_mb]\n\"/mnt/nas\" = 64\n",
        platform(),
    )
    .unwrap();
    let t = block(&w.view()).thumbnails.unwrap();
    assert!(t.slow_link);
    assert_eq!(t.network_limit, "32");
    assert_eq!(t.mounts, [("/mnt/nas".to_string(), "64 MB".to_string())]);
    assert_eq!(t.error, "");

    w.send(Ev::ThumbnailMountLimitSet {
        mount: "/mnt/x".into(),
        limit: "0".into(),
    });
    let t = block(&w.view()).thumbnails.unwrap();
    assert_eq!(t.error, "Enter a size from 1 to 10000 MB.");
    w.send(Ev::ThumbnailMountLimitSet {
        mount: " ".into(),
        limit: "5".into(),
    });
    // half an entry is still being typed: nothing new is said
    let t = block(&w.view()).thumbnails.unwrap();
    assert_eq!(t.error, "Enter a size from 1 to 10000 MB.");
    w.send(Ev::ThumbnailMountLimitEdited {
        mount: " ".into(),
        limit: "5".into(),
    });
    w.send(Ev::FooterPressed);
    let t = block(&w.view()).thumbnails.unwrap();
    assert_eq!(t.error, "Enter the path of the mount.");
    assert_eq!((t.new_mount.as_str(), t.new_limit.as_str()), (" ", "5"));
}

#[test]
fn no_thumbnail_part_without_thumbnails() {
    let w = SettingsWindow::new("", Platform::default()).unwrap();
    assert!(block(&w.view()).thumbnails.is_none());
}

#[test]
fn the_sso_line_shows_only_while_the_browser_sign_in_is_under_way() {
    let mut w = window();
    assert_eq!(sso_waiting_text(&w.view()), "");
    assert_eq!(
        sso_start_event("http://h".into()),
        Ev::SsoSignInSubmitted {
            url: "http://h".into()
        }
    );

    w.send(sso_start_event("http://127.0.0.1:1".into()));
    assert_eq!(
        sso_waiting_text(&w.view()),
        "Waiting for the browser\u{2026}"
    );
}

#[test]
fn a_limit_the_file_changed_while_it_is_typed_shows_the_files_value() {
    let mut w = SettingsWindow::new(
        "[history]\nlimit = 50\n[thumbnails]\nnetwork_limit_mb = 4\n",
        platform(),
    )
    .unwrap();
    w.send(Ev::HistoryLimitEdited("70".into()));
    w.send(Ev::ThumbnailNetworkLimitEdited("8".into()));
    w.send(Ev::ConfigReloaded {
        text: "[history]\nlimit = 60\n[thumbnails]\nnetwork_limit_mb = 6\n".into(),
    });
    let b = block(&w.view());
    assert_eq!(
        (b.history_limit.as_str(), b.history_conflict.as_str()),
        ("70", "60")
    );
    let t = b.thumbnails.unwrap();
    assert_eq!(
        (t.network_limit.as_str(), t.network_conflict.as_str()),
        ("8", "6")
    );
}
