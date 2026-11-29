use locate64_gui::format::{modified_text, size_text};

#[test]
fn sizes_are_human_readable() {
    assert_eq!(size_text(None), "");
    assert_eq!(size_text(Some(512)), "512 B");
    assert_eq!(size_text(Some(1536)), "1.5 KiB");
    assert_eq!(size_text(Some(3 * 1024 * 1024)), "3.0 MiB");
}

#[test]
fn modified_time_is_shown_in_utc() {
    assert_eq!(modified_text(0), "1970-01-01 00:00");
    assert_eq!(modified_text(1_700_000_000), "2023-11-14 22:13");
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
    use locate64_gui::format::{remove_prompt, server_title, sign_in_button_text};
    assert_eq!(server_title("http://h", "ann", true), "http://h (ann)");
    assert_eq!(
        server_title("http://h", "ann", false),
        "http://h (ann) - signed out"
    );
    assert_eq!(remove_prompt("http://h"), "Remove http://h?");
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
    }
}

#[test]
fn a_server_databases_state_line_names_state_age_and_size() {
    use locate64_core::settings_window::ServerUpdateState;
    use locate64_gui::format::{database_form_title, server_database_detail};
    assert_eq!(
        server_database_detail(
            Some(ServerUpdateState::Idle),
            Some(1_700_000_000),
            Some(1234)
        ),
        "Idle, last updated 2023-11-14 22:13, 1,234 entries"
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
    use locate64_gui::format::{server_database_delete_prompt, transform_choice_labels};
    assert_eq!(
        transform_choice_labels(),
        ["None", "Accent folding", "Custom ID"]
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
    use locate64_gui::format::{user_delete_prompt, user_detail};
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
    assert_eq!(user_detail(true, false), "Admin");
    assert_eq!(user_detail(false, true), "disabled");
    assert_eq!(user_detail(true, true), "Admin, disabled");
    assert_eq!(user_detail(false, false), "");
    assert!(user_delete_prompt("bob").contains("bob"));
}
