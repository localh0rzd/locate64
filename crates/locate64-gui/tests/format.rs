use chrono::FixedOffset;
use locate64_gui::format::{chrono_locale, date_time_text, modified_text, pin_date_format};

#[test]
fn sizes_are_human_readable() {
    use locate64_core::size_text;
    assert_eq!(size_text(None), "");
    assert_eq!(size_text(Some(512)), "512 B");
    assert_eq!(size_text(Some(1536)), "1.5 KiB");
    assert_eq!(size_text(Some(3 * 1024 * 1024)), "3.0 MiB");
}

#[test]
fn dates_follow_the_locale_and_the_time_zone() {
    let t = 1_700_000_000; // 11/14/2023 10:13 PM UTC
    let utc = FixedOffset::east_opt(0).unwrap();
    let tokyo = FixedOffset::east_opt(9 * 3600).unwrap();
    let ny = FixedOffset::west_opt(5 * 3600).unwrap();
    let en = chrono_locale(Some("en_US.UTF-8"));
    let de = chrono_locale(Some("de-DE"));
    let ja = chrono_locale(Some("ja_JP"));
    assert_eq!(date_time_text(t, en, &ny), "11/14/2023 05:13 PM");
    assert_eq!(date_time_text(t, de, &utc), "14.11.2023 22:13");
    assert_eq!(date_time_text(t, ja, &tokyo), "2023年11月15日 07:13");
    assert_eq!(date_time_text(0, en, &utc), "01/01/1970 12:00 AM");
}

#[test]
fn an_unknown_locale_falls_back_to_en_us() {
    let utc = FixedOffset::east_opt(0).unwrap();
    let t = 1_700_000_000;
    for text in [None, Some(""), Some("C"), Some("xx_YY.UTF-8"), Some("tlh")] {
        assert_eq!(
            date_time_text(t, chrono_locale(text), &utc),
            "11/14/2023 10:13 PM",
            "{text:?}"
        );
    }
    // a bare language maps to its home region
    assert_eq!(
        date_time_text(t, chrono_locale(Some("de")), &utc),
        "14.11.2023 22:13"
    );
}

#[test]
fn modified_text_uses_the_pinned_locale_and_zone() {
    let _pin = pin_date_format("de_DE.UTF-8", 3600);
    assert_eq!(modified_text(1_700_000_000), "14.11.2023 23:13");
}

use locate64_core::search_window::{
    Message, MessageArg, Platform, SearchWindow, SearchWindowEvent as Ev, Source, SourceHealth,
    SourceId,
};
use locate64_gui::format::{SidebarLine, message_text, sidebar_lines};

fn mixed() -> SearchWindow {
    SearchWindow::new(
        vec![
            Source::local("home"),
            Source::server("media@http://a", "http://a", "media"),
            Source::server("docs@http://a", "http://a", "docs"),
            Source::server("x@http://b", "http://b", "x"),
        ],
        Platform::default(),
    )
}

fn texts(lines: &[SidebarLine]) -> Vec<(bool, String)> {
    lines
        .iter()
        .map(|l| (l.is_header, l.text.clone()))
        .collect()
}

#[test]
fn sidebar_groups_rows_under_their_server_label() {
    let w = mixed();
    let lines = sidebar_lines(&w.view().sidebar);
    assert_eq!(
        texts(&lines),
        vec![
            (true, "Local".to_string()),
            (false, "home".to_string()),
            (true, "http://a".to_string()),
            (false, "media".to_string()),
            (false, "docs".to_string()),
            (true, "http://b".to_string()),
            (false, "x".to_string()),
        ]
    );
}

#[test]
fn sidebar_row_carries_checkbox_health_and_detail_text() {
    let mut w = mixed();
    let media = SourceId::new("media@http://a");
    w.send(Ev::SourceToggled {
        source: media.clone(),
        checked: false,
    });
    w.send(Ev::SourceHealthChanged {
        source: media.clone(),
        health: SourceHealth::Unreachable,
    });
    w.send(Ev::LastSyncedChanged {
        source: media.clone(),
        age_secs: Some(7200),
    });
    let at = |secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    w.send(Ev::UpdateProgressReported {
        source: media.clone(),
        report: locate64_core::ProgressReport {
            progress: locate64_core::UpdateProgress {
                phase: locate64_core::UpdatePhase::Scanning,
                files: 400,
                folders: 0,
                bytes: 0,
                errors: 0,
                recent_dir: String::new(),
                started: at(0),
            },
            previous_entries: Some(1000),
            now: at(5),
        },
    });
    let lines = sidebar_lines(&w.view().sidebar);
    let line = lines.iter().find(|l| l.text == "media").unwrap();
    assert_eq!(line.source, Some(media));
    assert!(!line.checked);
    assert!(line.unreachable);
    assert_eq!(
        line.detail,
        "synced 2 hours ago, \u{2248}40 % \u{b7} 400 entries"
    );
}

#[test]
fn sidebar_row_without_detail_has_empty_detail() {
    let lines = sidebar_lines(&mixed().view().sidebar);
    assert_eq!(lines[1].detail, "");
    assert!(lines[1].checked && !lines[1].unreachable);
}

#[test]
fn model_messages_render_as_english() {
    let m = |id, args| Message { id, args };
    assert_eq!(
        message_text(&m(
            "warning-sources-unreachable",
            vec![("count", MessageArg::Number(2))]
        )),
        "2 Sources unreachable"
    );
    assert_eq!(
        message_text(&m(
            "warning-sources-unreachable",
            vec![("count", MessageArg::Number(1))]
        )),
        "1 Source unreachable"
    );
    assert_eq!(
        message_text(&m(
            "warning-sources-unreachable-synced",
            vec![
                ("count", MessageArg::Number(1)),
                ("age", MessageArg::Number(2)),
                ("age_unit", MessageArg::Text("hours".into())),
            ]
        )),
        "1 Source unreachable \u{2014} showing Synced index from 2 hours ago"
    );
}

#[test]
fn settings_messages_have_english_text() {
    use locate64_core::settings_window::{Message, MessageArg};
    assert_eq!(
        message_text(&Message::plain(
            "settings-servers-error-invalid-credentials"
        )),
        "Wrong user name or password."
    );
    assert_eq!(
        message_text(&Message {
            id: "settings-servers-error-too-many-attempts",
            args: vec![("retry_after", MessageArg::Number(30))],
        }),
        "Too many attempts. Try again in 30 seconds."
    );
    assert_eq!(
        message_text(&Message {
            id: "settings-error-duplicate-database-name",
            args: vec![("name", MessageArg::Text("media".into()))],
        }),
        "Another Database is already named \"media\"."
    );
    assert_eq!(
        message_text(&Message {
            id: "settings-error-config-invalid",
            args: vec![("problem", MessageArg::Text("bad root".into()))],
        }),
        "bad root"
    );
}

#[test]
fn a_connection_status_reads_as_a_line() {
    use locate64_core::settings_window::{ConnectionFailure, ConnectionInfo, ConnectionStatus};
    use locate64_gui::format::connection_text;
    assert_eq!(connection_text(&ConnectionStatus::Untested), "");
    assert_eq!(
        connection_text(&ConnectionStatus::Testing),
        "Testing\u{2026}"
    );
    let info = |version: Option<&str>| {
        ConnectionStatus::Reachable(ConnectionInfo {
            version: version.map(str::to_string),
            username: "ann".into(),
            is_admin: false,
        })
    };
    assert_eq!(
        connection_text(&info(Some("1.2.3"))),
        "Connected as ann (Server 1.2.3)"
    );
    assert_eq!(connection_text(&info(None)), "Connected as ann");
    assert_eq!(
        connection_text(&ConnectionStatus::Failed(ConnectionFailure::Unreachable)),
        "Server unreachable"
    );
    assert_eq!(
        connection_text(&ConnectionStatus::Failed(ConnectionFailure::Unauthorized)),
        "Sign-in expired: sign in again"
    );
}

#[test]
fn settings_composed_texts() {
    use locate64_core::settings_window::{ConnectionInfo, ConnectionStatus};
    use locate64_gui::format::{remove_prompt, server_title, sign_in_button_text};
    assert_eq!(
        server_title("http://h", "ann", true, false),
        "http://h (ann)"
    );
    assert_eq!(
        server_title("http://h", "", false, true),
        "http://h (Guest)"
    );
    assert_eq!(
        server_title("http://h", "ann", false, false),
        "http://h (ann) - signed out"
    );
    assert_eq!(remove_prompt("http://h"), "Remove http://h?");
    let guest = ConnectionStatus::Reachable(ConnectionInfo {
        version: Some("1.2".into()),
        username: String::new(),
        is_admin: false,
    });
    assert_eq!(
        locate64_gui::format::connection_text(&guest),
        "Connected as the Guest (Server 1.2)"
    );
    assert_eq!(sign_in_button_text(false), "Sign in");
    assert_eq!(sign_in_button_text(true), "Signing in\u{2026}");
}

#[test]
fn the_new_settings_failures_have_text() {
    use locate64_core::settings_window::Message;
    assert!(
        !message_text(&Message::plain("settings-servers-error-store-secret"))
            .starts_with("settings-")
    );
    assert!(
        !message_text(&Message::plain("settings-error-config-write-failed"))
            .starts_with("settings-")
    );
    assert!(
        !message_text(&Message::plain(
            "settings-servers-error-certificate-changed"
        ))
        .starts_with("settings-")
    );
}

#[test]
fn the_capped_status_shows_the_cap_compactly() {
    let capped = |cap| {
        message_text(&Message {
            id: "status-hit-count-capped",
            args: vec![("cap", MessageArg::Number(cap))],
        })
    };
    assert_eq!(capped(1_000_000), "1M+ Hits \u{2014} refine your Query");
    assert_eq!(capped(10_000), "10k+ Hits \u{2014} refine your Query");
}

#[test]
fn every_databases_and_roots_message_has_english_text() {
    use locate64_core::settings_window::{Message, MessageArg};
    for id in [
        "settings-error-no-roots",
        "settings-error-scan-path-empty",
        "settings-error-scan-path-relative",
        "settings-error-published-path-empty",
        "settings-error-published-path-relative",
        "settings-error-published-path-duplicate",
        "settings-databases-warning-one-filesystem-off",
        "settings-databases-published-path-help",
        "settings-databases-schedule-help",
        "settings-databases-exclude-help",
        "settings-global-exclusions-hint",
        "settings-databases-managed-seed",
        "settings-databases-managed-env",
        "settings-global-exclusions-managed-seed",
        "settings-global-exclusions-managed-env",
        "settings-databases-schedule-managed-seed",
        "settings-databases-schedule-managed-env",
        "settings-databases-error-name",
        "settings-databases-error-remap",
        "settings-admin-error-unreachable",
        "settings-admin-error-not-signed-in",
        "settings-admin-error-not-allowed",
        "settings-admin-error-user-exists",
        "settings-admin-error-database-exists",
        "settings-admin-error-update-running",
        "settings-admin-error-exclude-managed",
        "settings-admin-error-database-busy",
        "settings-admin-error-admin-protected",
        "settings-admin-error-guest-access-locked",
        "settings-guest-access-locked",
        "settings-servers-error-guest-access-off",
        "settings-guest-access-no-rules",
        "settings-public-url-hint",
        "settings-public-url-locked",
        "settings-public-url-warning-http",
        "settings-admin-error-public-url-locked",
        "settings-admin-error-public-url-not-a-url",
        "settings-admin-error-public-url-scheme",
        "settings-admin-error-public-url-query-or-fragment",
        "settings-admin-error-not-found",
        "settings-admin-error-invalid",
        "settings-admin-error-server",
    ] {
        assert_ne!(message_text(&Message::plain(id)), id, "{id}");
    }
    let text = message_text(&Message {
        id: "settings-error-glob-invalid",
        args: vec![
            ("glob", MessageArg::Text("[".into())),
            ("problem", MessageArg::Text("unclosed".into())),
        ],
    });
    assert!(text.contains('[') && text.contains("unclosed"));
    let text = message_text(&Message {
        id: "settings-error-roots-overlap",
        args: vec![("other", MessageArg::Text("/data".into()))],
    });
    assert!(text.contains("/data"));
    let text = message_text(&Message {
        id: "settings-error-database-name-invalid",
        args: vec![("problem", MessageArg::Text("bad name".into()))],
    });
    assert_eq!(text, "bad name");
}

#[test]
fn external_config_error_and_database_removal_prompt_texts() {
    use locate64_core::settings_window::Message;
    use locate64_gui::format::database_removal_prompt;
    assert_eq!(
        message_text(&Message::plain("settings-error-external-config-invalid")),
        "The config file changed on disk but is not valid TOML. It was not reloaded."
    );
    assert!(database_removal_prompt("docs").contains("\"docs\""));
    assert!(!database_removal_prompt("").contains("\"\""));
}

mod streaming_text {
    use locate64_core::search_window::{Message, MessageArg};
    use locate64_gui::format::message_text;

    fn with_count(id: &'static str, count: u64) -> Message {
        Message {
            id,
            args: vec![("count", MessageArg::Number(count))],
        }
    }

    #[test]
    fn streaming_progress_and_incomplete_counts_have_text() {
        assert_eq!(
            message_text(&with_count("status-streaming", 1500)),
            "Searching\u{2026} 1500 Hits so far"
        );
        assert_eq!(
            message_text(&with_count("status-hit-count-incomplete", 42)),
            "42 Hits (incomplete)"
        );
        assert_eq!(
            message_text(&Message {
                id: "status-rate-limited",
                args: vec![("seconds", MessageArg::Number(30))],
            }),
            "Too many searches, try again in 30 s"
        );
    }
}

#[test]
fn a_server_databases_state_line_names_state_age_and_size() {
    let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
    use locate64_core::settings_window::ServerUpdateState;
    use locate64_gui::format::{database_form_title, server_database_detail};
    assert_eq!(
        server_database_detail(
            Some(ServerUpdateState::Idle),
            Some(1_700_000_000),
            Some(1234)
        ),
        "Idle, last updated 11/14/2023 10:13 PM, 1,234 entries"
    );
    assert_eq!(
        server_database_detail(Some(ServerUpdateState::NeverUpdated), None, Some(0)),
        "Never updated, 0 entries"
    );
    assert_eq!(server_database_detail(None, None, None), "");
    assert_eq!(database_form_title(None), "New Database");
    assert_eq!(database_form_title(Some("docs")), "Edit docs");
}

#[test]
fn the_transform_choices_and_the_delete_question_have_english_text() {
    use locate64_core::settings_window::TRANSFORM_CHOICES;
    use locate64_gui::format::{
        server_database_delete_prompt, transform_choice_labels, transform_index,
    };
    assert_eq!(
        transform_choice_labels(&TRANSFORM_CHOICES),
        ["None", "Accent folding", "Custom ID"]
    );
    assert_eq!(
        transform_index(&TRANSFORM_CHOICES, locate64_core::TransformPreset::Custom),
        2
    );
    assert!(server_database_delete_prompt("docs").contains("docs"));
    assert_ne!(
        message_text(&locate64_core::settings_window::Message::plain(
            "settings-databases-update-failed-unknown"
        )),
        "settings-databases-update-failed-unknown"
    );
}

#[test]
fn user_markers_and_the_delete_question_have_english_text() {
    use locate64_gui::format::user_delete_prompt;
    for id in [
        "settings-admin-error-name-empty",
        "settings-admin-error-password-empty",
        "settings-users-managed-seed",
        "settings-users-managed-env",
        "settings-users-exists-managed-seed",
        "settings-users-exists-managed-env",
    ] {
        assert_ne!(
            message_text(&locate64_core::settings_window::Message::plain(id)),
            id,
            "{id}"
        );
    }
    assert!(user_delete_prompt("bob").contains("bob"));
}

#[test]
fn en_us_times_are_twelve_hour_and_de_de_times_are_twenty_four() {
    let utc = FixedOffset::east_opt(0).unwrap();
    let en = chrono_locale(Some("en_US"));
    let de = chrono_locale(Some("de_DE"));
    assert_eq!(
        date_time_text(1_700_000_000 - 36_000, en, &utc),
        "11/14/2023 12:13 PM"
    );
    assert_eq!(
        date_time_text(1_700_000_000 - 36_000, de, &utc),
        "14.11.2023 12:13"
    );
}

#[test]
fn script_subtags_are_dropped_and_unlisted_languages_fall_back() {
    assert_eq!(
        chrono_locale(Some("zh-Hans-CN")),
        chrono_locale(Some("zh_CN"))
    );
    assert_eq!(
        chrono_locale(Some("sr-Latn-RS")),
        chrono_locale(Some("sr_RS"))
    );
    assert_eq!(chrono_locale(Some("xx")), chrono_locale(None));
}

#[test]
fn the_linux_date_locale_prefers_lc_all_then_lc_time_then_lang() {
    use locate64_gui::format::time_locale_from_env as f;
    assert_eq!(
        f(Some("de_DE"), Some("fr_FR"), Some("ja_JP")).as_deref(),
        Some("de_DE")
    );
    assert_eq!(
        f(None, Some("fr_FR"), Some("ja_JP")).as_deref(),
        Some("fr_FR")
    );
    assert_eq!(f(Some(""), None, Some("ja_JP")).as_deref(), Some("ja_JP"));
    assert_eq!(f(None, None, None), None);
}

#[test]
fn out_of_range_times_still_show_something() {
    let ny = FixedOffset::west_opt(5 * 3600).unwrap();
    let en = chrono_locale(None);
    assert_eq!(date_time_text(i64::MAX, en, &ny), i64::MAX.to_string());
    assert_eq!(
        date_time_text(10_000_000_000_000, en, &ny),
        "10000000000000"
    );
    assert_eq!(date_time_text(-1, en, &ny), "12/31/1969 06:59 PM");
}

#[test]
fn every_sync_error_message_has_english_text() {
    use locate64_core::{Message, MessageArg};
    for id in [
        "sync-error-source",
        "sync-error-fetch",
        "sync-error-corrupt-chunk",
        "sync-error-store",
        "sync-error-export",
        "sync-error-access-withdrawn",
        "sync-error-version-gone",
    ] {
        assert_ne!(message_text(&Message::plain(id)), id, "{id}");
    }
    let text = message_text(&Message {
        id: "sync-error-unsupported-format",
        args: vec![("version", MessageArg::Number(7))],
    });
    assert!(text.contains('7') && text.contains("newer"), "{text}");
}

#[test]
fn every_storage_warning_message_has_english_text() {
    use locate64_core::{Message, MessageArg};
    for id in [
        "warning-storage-refused",
        "warning-storage-evicted",
        "warning-storage-damaged",
        "warning-storage-unavailable",
    ] {
        let text = message_text(&Message {
            id,
            args: vec![("count", MessageArg::Number(2))],
        });
        assert_ne!(text, id, "{id}");
        assert!(text.starts_with("2 Databases"), "{text}");
    }
}

#[test]
fn certificate_texts_tell_what_to_check() {
    use locate64_gui::format::{certificate_changed_text, certificate_prompt_text};
    assert_eq!(
        certificate_prompt_text("https://h"),
        "https://h presented a certificate that is not publicly trusted. Compare this \
         SHA-256 fingerprint with the one the Server printed, and trust it only if they match."
    );
    assert_eq!(
        certificate_changed_text("AA:AA", "BB:BB"),
        "The Server's certificate is not the pinned one. \
         Nothing is sent to it until you trust the new certificate. \
         Check the new fingerprint against the one the Server printed first.\n\
         Pinned: AA:AA\nPresented now: BB:BB"
    );
}

#[test]
fn a_gone_database_is_named_in_the_status_notice() {
    let mut w = mixed();
    w.send(
        locate64_core::search_window::SearchWindowEvent::LocalDatabasesChanged {
            databases: Vec::new(),
        },
    );
    assert_eq!(
        locate64_gui::format::notice_text(&w.view()),
        "Database 'home' is no longer available"
    );
}

#[test]
fn several_gone_databases_are_named_in_the_plural() {
    let mut w = mixed();
    w.send(
        locate64_core::search_window::SearchWindowEvent::LocalDatabasesChanged {
            databases: vec!["a".into(), "b".into()],
        },
    );
    w.send(
        locate64_core::search_window::SearchWindowEvent::LocalDatabasesChanged {
            databases: Vec::new(),
        },
    );
    assert_eq!(
        locate64_gui::format::notice_text(&w.view()),
        "Databases 'a', 'b' are no longer available"
    );
}

#[test]
fn a_server_that_does_not_answer_and_has_no_databases_keeps_its_header() {
    let mut w = mixed();
    w.send(Ev::ServerUnreachable {
        server: "http://down".into(),
        guest: true,
    });
    let view = w.view();
    let lines = sidebar_lines(&view.sidebar);
    let line = lines.last().unwrap();
    assert!(line.is_header && line.unreachable);
    assert_eq!(line.text, "http://down");
    assert_eq!(line.detail, "unreachable");
    let menu: Vec<_> = line.user_menu.iter().map(|e| e.item).collect();
    assert_eq!(menu, locate64_core::search_window::UserMenuItem::GUEST);
    assert_eq!(
        message_text(&view.warning.unwrap()),
        "Server unreachable: http://down"
    );

    // the Start panel has no headers: its list of Sources names the Server
    let start =
        locate64_gui::views::start_cells(view.start_panel.as_ref().unwrap(), &view.sidebar).sources;
    let listed: Vec<_> = start.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(listed, ["home", "media", "docs", "x", "http://down"]);

    // removed from the config, or answering with no Databases
    w.send(Ev::ServerDatabasesChanged {
        server: "http://down".into(),
        guest: true,
        databases: Vec::new(),
    });
    let view = w.view();
    assert_eq!(texts(&sidebar_lines(&view.sidebar)).len(), 7);
    assert_eq!(view.warning, None);
}
