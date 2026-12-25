//! The Databases section as flat lines, and the model events its controls send.

use locate64_core::settings_window::{
    ExcludePreset, FieldId, Platform, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev,
};
use locate64_gui::settings_rows::{LineKind, lines};

const CONFIG: &str = r#"
[databases.docs]
one_filesystem = false

[[databases.docs.roots]]
scan_path = "/data/docs"
published_path = "/mnt/docs"
exclude = ["**/.git"]

[[databases.docs.roots]]
scan_path = "rel"
"#;

fn window() -> SettingsWindow {
    SettingsWindow::new(CONFIG, Platform::default()).unwrap()
}

#[test]
fn a_database_is_flattened_into_lines_in_display_order() {
    let view = window().view();
    let lines = lines(&view);
    let kinds: Vec<LineKind> = lines.iter().map(|(_, l)| l.kind).collect();
    assert_eq!(
        kinds,
        [
            LineKind::GlobalHeader,
            LineKind::GlobalTools,
            LineKind::DatabaseName,
            LineKind::ScanPath,
            LineKind::PublishedPath,
            LineKind::RootGlobal,
            LineKind::Exclude,
            LineKind::RootTools,
            LineKind::ScanPath,
            LineKind::PublishedPath,
            LineKind::RootGlobal,
            LineKind::RootTools,
            LineKind::Transform,
            LineKind::DatabaseTools,
            LineKind::UpdateTools,
        ]
    );
    let text = |i: usize| lines[i].1.text.as_str();
    assert_eq!(text(2), "docs");
    assert_eq!(text(3), "/data/docs");
    assert_eq!(text(4), "/mnt/docs");
    assert_eq!(text(6), "**/.git");
}

#[test]
fn published_path_lines_carry_the_default_marker_and_help() {
    let view = window().view();
    let lines = lines(&view);
    // the first Root has its own Published path, the second follows its Scan path
    assert!(!lines[4].1.published_is_default);
    assert!(lines[9].1.published_is_default);
    assert!(lines[4].1.note.starts_with("The path shown to users"));
}

#[test]
fn errors_show_on_the_line_they_belong_to() {
    let view = SettingsWindow::new(&crate::common::portable_roots(CONFIG), Platform::default())
        .unwrap()
        .view();
    let lines = lines(&view);
    assert_eq!(lines[3].1.error, "");
    assert_eq!(lines[8].1.error, "The Scan path must be absolute.");
}

#[test]
fn the_one_filesystem_line_has_the_checkbox_and_the_warning() {
    let view = window().view();
    let lines = lines(&view);
    let last = &lines[lines.len() - 2].1;
    assert_eq!(last.kind, LineKind::DatabaseTools);
    assert!(!last.one_filesystem);
    assert!(last.note.contains("/proc"));
}

#[test]
fn controls_turn_into_model_events() {
    let view = window().view();
    let lines = lines(&view);
    let at = |i: usize| lines[i].0;
    let db = view.databases[0].id;
    let root = view.databases[0].roots[0].id;

    assert_eq!(
        at(2).edited("x".into()),
        Some(Ev::FieldEdited {
            field: FieldId::DatabaseName(db),
            value: "x".into()
        })
    );
    assert_eq!(
        at(3).edited("/a".into()),
        Some(Ev::FieldEdited {
            field: FieldId::ScanPath(root),
            value: "/a".into()
        })
    );
    assert_eq!(
        at(4).edited("/b".into()),
        Some(Ev::FieldEdited {
            field: FieldId::PublishedPath(root),
            value: "/b".into()
        })
    );
    assert_eq!(
        at(6).edited("**/x".into()),
        Some(Ev::FieldEdited {
            field: FieldId::Exclude(root, 0),
            value: "**/x".into()
        })
    );
    // the "add exclusion" field: the model knows what it holds
    assert_eq!(
        at(7).edited("**/t".into()),
        Some(Ev::ExcludeTextEdited {
            root,
            text: "**/t".into()
        })
    );
    assert_eq!(at(7).committed(), None);
    assert_eq!(at(3).browse(), Some(Ev::PickFolderRequested { root }));
    assert_eq!(at(3).remove_root(), Some(Ev::RemoveRoot { root }));
    assert_eq!(
        at(6).exclude_removed(),
        Some(Ev::ExcludeRemoved { root, index: 0 })
    );
    assert_eq!(
        at(7).exclude_added("**/tmp".into()),
        Some(Ev::ExcludeAdded {
            root,
            glob: "**/tmp".into()
        })
    );
    assert_eq!(
        at(7).preset_added(ExcludePreset::Caches),
        Some(Ev::ExcludePresetAdded {
            root,
            preset: ExcludePreset::Caches
        })
    );
    assert_eq!(at(13).add_root(false), Some(Ev::AddRoot { database: db }));
    assert_eq!(
        at(13).add_root(true),
        Some(Ev::AddRootByPickingRequested { database: db })
    );
    assert_eq!(
        at(13).one_filesystem(true),
        Some(Ev::OneFilesystemSet {
            database: db,
            value: true
        })
    );
    assert_eq!(
        at(13).remove_database(),
        Some(Ev::RemoveDatabaseRequested { database: db })
    );
}

#[test]
fn a_control_on_the_wrong_line_sends_nothing() {
    let view = window().view();
    let lines = lines(&view);
    assert_eq!(lines[2].0.browse(), None);
    assert_eq!(lines[13].0.edited("x".into()), None);
    assert_eq!(lines[2].0.preset_added(ExcludePreset::Git), None);
}

#[test]
fn typing_stays_on_the_line_until_the_field_is_committed_and_then_is_written() {
    let mut w = window();
    let view = w.view();
    let (row, _) = lines(&view)[3].clone();
    w.send(row.edited("/other".into()).unwrap());
    assert_eq!(lines(&w.view())[3].1.text, "/other");
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. }))
    );
    w.send(row.committed().unwrap());
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. }))
    );
    // a line without a text field commits nothing
    assert_eq!(lines(&view)[13].0.committed(), None);
}

#[test]
fn a_field_changed_in_the_file_while_edited_carries_the_files_value_and_both_answers() {
    let mut w = window();
    let (row, _) = lines(&w.view())[3].clone();
    w.send(row.edited("/mine".into()).unwrap());
    w.send(Ev::ConfigReloaded {
        text: CONFIG.replace("/data/docs", "/theirs"),
    });
    let (_, line) = lines(&w.view())[3].clone();
    assert_eq!(line.text, "/mine");
    assert_eq!(line.conflict.as_deref(), Some("/theirs"));
    assert!(row.file_value_used().is_some());
    assert!(row.mine_kept().is_some());
    w.send(row.file_value_used().unwrap());
    let (_, line) = lines(&w.view())[3].clone();
    assert_eq!(
        (line.text.as_str(), line.conflict.as_deref()),
        ("/theirs", None)
    );
}

#[test]
fn the_global_block_comes_first_and_its_controls_turn_into_events() {
    let mut w = window();
    w.send(Ev::GlobalExcludeAdded {
        pattern: ".git/".into(),
    });
    w.drain_commands();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "[".into(),
    });
    let view = w.view();
    let lines = lines(&view);
    let kinds: Vec<LineKind> = lines.iter().take(3).map(|(_, l)| l.kind).collect();
    assert_eq!(
        kinds,
        [
            LineKind::GlobalHeader,
            LineKind::GlobalPattern,
            LineKind::GlobalTools
        ]
    );
    assert_eq!(lines[0].1.note, "Applies at the next Update.");
    assert_eq!(lines[1].1.text, ".git/");
    assert!(lines[2].1.error.contains("Invalid exclusion pattern \"[\""));
    assert_eq!(
        lines[1].0.global_removed(),
        Some(Ev::GlobalExcludeRemoved { index: 0 })
    );
    assert_eq!(
        lines[2].0.global_added("x".into()),
        Some(Ev::GlobalExcludeAdded {
            pattern: "x".into()
        })
    );
    assert_eq!(
        lines[2].0.global_preset(),
        Some(Ev::GlobalExcludePresetAdded)
    );
    assert_eq!(
        lines[2].0.global_update_all(),
        Some(Ev::GlobalExcludeUpdateAllRequested)
    );
    let root = view.databases[0].roots[0].id;
    assert!(lines[6].1.global_exclude);
    assert_eq!(lines[6].1.kind, LineKind::RootGlobal);
    assert_eq!(
        lines[6].0.root_global(false),
        Some(Ev::RootGlobalExcludeSet { root, value: false })
    );
}

mod update_block {
    use super::*;
    use locate64_core::settings_window::{PathError, UpdateFailure, UpdateResult};
    use locate64_core::{ProgressReport, UpdatePhase, UpdateProgress};
    use locate64_gui::settings_rows::{confirmed_stop, stop_step};
    use locate64_gui::views::StopStep;
    use std::time::{Duration, UNIX_EPOCH};

    fn at(secs: u64) -> std::time::SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn report(started: u64, now: u64) -> ProgressReport {
        ProgressReport {
            progress: UpdateProgress {
                phase: UpdatePhase::Scanning,
                files: 1200,
                folders: 300,
                bytes: 3 * 1024 * 1024,
                errors: 2,
                recent_dir: "/data/docs/a".into(),
                started: at(started),
            },
            previous_entries: Some(3000),
            now: at(now),
        }
    }

    fn block(
        w: &SettingsWindow,
    ) -> (
        locate64_gui::settings_rows::RowRef,
        locate64_gui::settings_rows::Line,
    ) {
        lines(&w.view())
            .into_iter()
            .find(|(_, l)| l.kind == LineKind::UpdateTools)
            .unwrap()
    }

    #[test]
    fn an_idle_database_offers_update_now_only() {
        let w = window();
        let (_, l) = block(&w);
        let u = l.update.unwrap();
        assert!(u.can_start && !u.can_stop);
        assert!(u.fields.is_empty());
        assert_eq!(u.line, "");
    }

    #[test]
    fn update_now_and_stop_become_model_events() {
        let w = window();
        let db = w.view().databases[0].id;
        let (r, _) = block(&w);
        assert_eq!(
            r.update_now(),
            Some(Ev::UpdateNowRequested { database: db })
        );
        assert_eq!(
            r.update_stop(),
            Some(Ev::UpdateStopRequested { database: db })
        );
        assert_eq!(lines(&w.view())[0].0.update_now(), None);
    }

    #[test]
    fn a_running_update_shows_every_detail_field_with_approximations() {
        let mut w = window();
        let db = w.view().databases[0].id;
        w.send(Ev::UpdateNowRequested { database: db });
        w.send(Ev::UpdateProgress {
            database: "docs".into(),
            report: report(0, 20),
        });
        let (_, l) = block(&w);
        let u = l.update.unwrap();
        assert!(u.can_stop && !u.can_start);
        assert_eq!(u.line, "\u{2248}50 % \u{b7} 1.5 k entries");
        let fields: Vec<(&str, &str)> = u
            .fields
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("Phase", "Scanning"),
                ("Files", "1,200"),
                ("Folders", "300"),
                ("Total size", "3.0 MiB"),
                ("Recently scanned", "/data/docs/a"),
                ("Errors so far", "2"),
                ("Time elapsed", "20 s"),
                ("Progress", "\u{2248}50 %"),
                ("Time left", "\u{2248}20 s"),
            ]
        );
    }

    #[test]
    fn stop_asks_only_after_a_minute() {
        let mut w = window();
        let db = w.view().databases[0].id;
        w.send(Ev::UpdateNowRequested { database: db });
        w.send(Ev::UpdateProgress {
            database: "docs".into(),
            report: report(0, 60),
        });
        let (r, l) = block(&w);
        assert_eq!(
            stop_step(r, &l),
            StopStep::Now(Ev::UpdateStopRequested { database: db })
        );
        w.send(Ev::UpdateProgress {
            database: "docs".into(),
            report: report(0, 61),
        });
        let (r, l) = block(&w);
        assert_eq!(
            stop_step(r, &l),
            StopStep::Confirm {
                target: db,
                name: "docs".into()
            }
        );
    }

    #[test]
    fn the_last_result_lists_per_path_errors_and_a_failure_shows() {
        let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
        let mut w = window();
        w.send(Ev::LastUpdateReported {
            database: "docs".into(),
            result: UpdateResult {
                finished_at: 1_700_000_000,
                entries: 1234,
                duration_ms: 3200,
                omitted_errors: 0,
                errors: vec![PathError {
                    path: "/data/docs/x".into(),
                    message: "denied".into(),
                }],
                transform_id: None,
                index_version: None,
            },
        });
        let u = block(&w).1.update.unwrap();
        assert_eq!(
            u.last,
            "Last Update: 11/14/2023 10:13 PM, 1,234 entries in 3.2 s, 1 error"
        );
        assert_eq!(u.last_errors, "/data/docs/x: denied");
        let db = w.view().databases[0].id;
        w.send(Ev::UpdateNowRequested { database: db });
        w.send(Ev::UpdateFinished {
            database: "docs".into(),
            result: Err(UpdateFailure::Cancelled),
            now: at(5),
        });
        let u = block(&w).1.update.unwrap();
        assert_eq!(
            u.failure,
            "The Update was cancelled; the previous Index is kept."
        );
    }

    #[test]
    fn a_stale_confirmation_never_stops_a_newer_update() {
        let mut w = window();
        let db = w.view().databases[0].id;
        let asked = |w: &SettingsWindow| confirmed_stop(&lines(&w.view()), db);
        w.send(Ev::UpdateNowRequested { database: db });
        w.send(Ev::UpdateProgress {
            database: "docs".into(),
            report: report(0, 61),
        });
        assert_eq!(asked(&w), Some(Ev::UpdateStopRequested { database: db }));
        // it ends; the answer comes late
        w.send(Ev::UpdateFinished {
            database: "docs".into(),
            result: Err(UpdateFailure::Cancelled),
            now: at(70),
        });
        assert_eq!(asked(&w), None);
        // a newer, young Update is not stopped by it
        w.send(Ev::UpdateNowRequested { database: db });
        w.send(Ev::UpdateProgress {
            database: "docs".into(),
            report: report(100, 105),
        });
        assert_eq!(asked(&w), None);
    }

    #[test]
    fn omitted_errors_count_in_the_total_and_in_the_more_line() {
        let mut w = window();
        w.send(Ev::LastUpdateReported {
            database: "docs".into(),
            result: UpdateResult {
                finished_at: 1_700_000_000,
                entries: 10,
                duration_ms: 1000,
                errors: (0..200)
                    .map(|i| PathError {
                        path: format!("/p/{i}"),
                        message: "denied".into(),
                    })
                    .collect(),
                omitted_errors: 4_800,
                transform_id: None,
                index_version: None,
            },
        });
        let u = block(&w).1.update.unwrap();
        assert!(u.last.ends_with(", 5000 errors"), "{}", u.last);
        assert_eq!(u.last_errors.lines().count(), 6);
        assert!(u.last_errors.ends_with("\u{2026} and 4995 more"));
    }

    #[test]
    fn show_all_is_offered_wherever_a_list_is_stored() {
        use locate64_core::ErrorListHeader;
        use locate64_gui::error_list_view::{Stored, StoredLists, offer_error_lists};
        // the lines and the link of the Update block, `stored` naming the lists
        let offered = |w: &SettingsWindow, stored: &[(&str, u64)]| {
            let view = w.view();
            let mut shown = lines(&view);
            let stored = StoredLists {
                epoch: 0,
                databases: stored
                    .iter()
                    .map(|(n, c)| {
                        let list = Some(ErrorListHeader {
                            index_version: 1,
                            error_count: *c,
                        });
                        (n.to_string(), Stored { index: None, list })
                    })
                    .collect(),
            };
            offer_error_lists(&mut shown, &view, &stored, 0, &mut Default::default());
            let update = shown.into_iter().find_map(|(_, l)| l.update).unwrap();
            (update.last_errors, update.show_errors)
        };
        let nothing = (String::new(), false);
        let mut w = window();
        assert_eq!(offered(&w, &[]), nothing);
        assert_eq!(offered(&w, &[("another", 3)]), nothing);
        // this run saw no Update: the stored list says how many there were
        assert_eq!(
            offered(&w, &[("docs", 171_701)]),
            ("171,701 errors".to_string(), true)
        );
        w.send(Ev::LastUpdateReported {
            database: "docs".into(),
            result: UpdateResult {
                finished_at: 1_700_000_000,
                entries: 10,
                duration_ms: 1000,
                errors: vec![PathError {
                    path: "/p".into(),
                    message: "denied".into(),
                }],
                omitted_errors: 0,
                transform_id: None,
                index_version: None,
            },
        });
        // the listed errors stay as they are
        let listed = "/p: denied".to_string();
        assert_eq!(offered(&w, &[("docs", 1)]), (listed.clone(), true));
        assert_eq!(offered(&w, &[]), (listed, false));
    }
}

#[test]
fn the_transform_line_offers_the_choices_and_sends_the_chosen_preset() {
    use locate64_core::TransformPreset;
    let mut w = window();
    let db = w.view().databases[0].id;
    let shown = lines(&w.view());
    let (row, line) = shown
        .iter()
        .find(|(_, l)| l.kind == LineKind::Transform)
        .unwrap();
    assert_eq!(line.choices, ["None", "Accent folding", "Custom ID"]);
    assert_eq!(line.choice, 0);
    assert!(!line.custom_id_shown);
    assert_eq!(line.note, "");
    assert_eq!(
        row.transform_chosen(line, 1),
        Some(Ev::TransformChosen {
            database: db,
            choice: TransformPreset::AccentFolding
        })
    );
    assert_eq!(row.transform_chosen(line, 3), None);

    w.send(Ev::TransformChosen {
        database: db,
        choice: TransformPreset::AccentFolding,
    });
    let shown = lines(&w.view());
    let (_, line) = shown
        .iter()
        .find(|(_, l)| l.kind == LineKind::Transform)
        .unwrap();
    assert_eq!(line.choice, 1);
    // the choice is written at once; the notice comes with an Index built
    // with another Transform (the core tests cover that)
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. }))
    );
}

#[test]
fn a_custom_transform_id_is_edited_on_the_transform_line() {
    use locate64_core::TransformPreset;
    let mut w = window();
    let db = w.view().databases[0].id;
    w.send(Ev::TransformChosen {
        database: db,
        choice: TransformPreset::Custom,
    });
    let shown = lines(&w.view());
    let (row, line) = shown
        .iter()
        .find(|(_, l)| l.kind == LineKind::Transform)
        .unwrap();
    assert_eq!(line.choice, 2);
    assert!(line.custom_id_shown);
    assert_eq!(
        row.edited("no-such-id".into()),
        Some(Ev::FieldEdited {
            field: FieldId::TransformId(db),
            value: "no-such-id".into()
        })
    );
}

#[test]
fn the_transform_choices_are_the_ones_the_model_offers() {
    use locate64_core::TransformPreset;
    let mut view = window().view();
    // a build that offers other Transforms than this one
    view.databases[0].transform_choices = vec![TransformPreset::Custom, TransformPreset::None];
    let db = view.databases[0].id;
    let shown = lines(&view);
    let (row, line) = shown
        .iter()
        .find(|(_, l)| l.kind == LineKind::Transform)
        .unwrap();
    assert_eq!(line.choices, ["Custom ID", "None"]);
    assert_eq!(line.choice, 1);
    assert_eq!(
        row.transform_chosen(line, 0),
        Some(Ev::TransformChosen {
            database: db,
            choice: TransformPreset::Custom
        })
    );
    assert_eq!(row.transform_chosen(line, 2), None);
}

#[test]
fn a_file_value_that_went_away_is_still_a_conflict() {
    let mut w = window();
    // line 4 is the Published path of the first Root
    let (row, _) = lines(&w.view())[4].clone();
    w.send(row.edited("/mine".into()).unwrap());
    w.send(Ev::ConfigReloaded {
        text: CONFIG.replace("published_path = \"/mnt/docs\"\n", ""),
    });
    let (_, line) = lines(&w.view())[4].clone();
    assert_eq!(line.text, "/mine");
    assert_eq!(line.conflict.as_deref(), Some(""));
}

#[test]
fn the_add_exclusion_line_shows_what_the_model_holds() {
    let mut w = window();
    let root = w.view().databases[0].roots[0].id;
    w.send(Ev::ExcludeTextEdited {
        root,
        text: "**/t".into(),
    });
    assert_eq!(lines(&w.view())[7].1.text, "**/t");
}
