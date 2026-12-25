//! Transform choice, "Update now" and last Update results of the settings model.

use crate::common::*;
use locate64_core::settings_window::{
    DatabaseRowId, FieldId, PathError, Platform, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, UpdateFailure, UpdateResult,
};
use locate64_core::{Config, TransformPreset};

const DOC: &str = r#"# my locate64 config
[databases.media]
# fold accents
transform = "accent-folding" # for names

[[databases.media.roots]]
scan_path = "/data/media"

[databases.docs]

[[databases.docs.roots]]
scan_path = "/home/me/docs"
"#;

fn window() -> SettingsWindow {
    SettingsWindow::new(&portable_roots(DOC), Platform::default()).unwrap()
}

fn db(w: &SettingsWindow, name: &str) -> DatabaseRowId {
    w.view()
        .databases
        .iter()
        .find(|d| d.name == name)
        .unwrap()
        .id
}

fn view_of(w: &SettingsWindow, name: &str) -> locate64_core::settings_window::DatabaseView {
    w.view()
        .databases
        .into_iter()
        .find(|d| d.name == name)
        .unwrap()
}

/// Types into a field and leaves it.
fn typed(w: &mut SettingsWindow, field: FieldId, value: &str) {
    w.send(Ev::FieldEdited {
        field: field.clone(),
        value: value.into(),
    });
    w.send(Ev::FieldCommitted { field });
}

/// Types a custom Transform ID and leaves the field.
fn edit_id(w: &mut SettingsWindow, database: DatabaseRowId, id: &str) {
    let field = FieldId::TransformId(database);
    w.send(Ev::FieldEdited {
        field: field.clone(),
        value: id.into(),
    });
    w.send(Ev::FieldCommitted { field });
}

fn choose(w: &mut SettingsWindow, name: &str, choice: TransformPreset) {
    let database = db(w, name);
    w.send(Ev::TransformChosen { database, choice });
}

/// The one write the edits so far made, answered.
fn apply(w: &mut SettingsWindow) -> String {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { id, text, .. }] => {
            let (id, text) = (*id, text.clone());
            w.send(Ev::ConfigWritten { id });
            text
        }
        other => panic!("expected one write, got {other:?}"),
    }
}

const ACCENT_ID: &str = "und-t-und-latn-d0-ascii";

fn result(entries: u64, errors: &[(&str, &str)]) -> UpdateResult {
    result_with(entries, errors, None)
}

fn result_with(entries: u64, errors: &[(&str, &str)], transform_id: Option<&str>) -> UpdateResult {
    UpdateResult {
        index_version: None,
        transform_id: transform_id.map(Into::into),
        finished_at: 1_700_000_000,
        entries,
        duration_ms: 2500,
        omitted_errors: 0,
        errors: errors
            .iter()
            .map(|(p, m)| PathError {
                path: (*p).into(),
                message: (*m).into(),
            })
            .collect(),
    }
}

#[test]
fn the_transform_is_read_from_the_config_and_only_compiled_in_choices_are_offered() {
    let w = window();
    let media = view_of(&w, "media");
    assert_eq!(media.transform, TransformPreset::AccentFolding);
    assert_eq!(view_of(&w, "docs").transform, TransformPreset::None);
    // transliteration is not compiled in, so it is not offered
    assert_eq!(
        media.transform_choices,
        [
            TransformPreset::None,
            TransformPreset::AccentFolding,
            TransformPreset::Custom
        ]
    );
}

#[test]
fn choosing_a_transform_writes_it_and_keeps_comments() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::AccentFolding);
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let docs = config
        .databases()
        .iter()
        .find(|d| d.name() == "docs")
        .unwrap();
    assert_eq!(docs.transform_id(), Some("und-t-und-latn-d0-ascii"));
    assert!(text.contains("# my locate64 config"));
    assert!(text.contains("# fold accents"));
}

#[test]
fn choosing_none_removes_the_transform_key_and_keeps_the_rest() {
    let mut w = window();
    choose(&mut w, "media", TransformPreset::None);
    let text = apply(&mut w);
    assert!(!text.contains("transform"), "{text}");
    assert!(text.contains("# my locate64 config"));
    assert!(text.contains(&format!(
        "scan_path = \"{}\"",
        crate::common::root("/data/media")
    )));
}

#[test]
fn a_custom_id_compiled_in_is_accepted_and_written() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::Custom);
    let docs = db(&w, "docs");
    typed(&mut w, FieldId::TransformId(docs), "und-t-d0-hwidth");
    let view = view_of(&w, "docs");
    assert_eq!(view.transform_error, None);
    let text = apply(&mut w);
    assert!(text.contains("transform = \"und-t-d0-hwidth\""), "{text}");
}

#[test]
fn an_unknown_custom_id_is_rejected_on_the_transform_field() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::Custom);
    let docs = db(&w, "docs");
    edit_id(&mut w, docs, "no-such-transform");
    let view = view_of(&w, "docs");
    assert_eq!(
        view.transform_error.map(|m| m.id),
        Some("settings-error-transform-invalid")
    );
    assert_eq!(view.error, None);
    assert_eq!(
        view.transform_custom_id, "no-such-transform",
        "kept for another try"
    );
    assert!(w.drain_commands().is_empty());
    // an empty custom ID is not a Transform either
    edit_id(&mut w, docs, "");
    assert!(view_of(&w, "docs").transform_error.is_some());
}

#[test]
fn an_edited_transform_shows_the_full_update_notice_and_switching_back_removes_it() {
    let mut w = window();
    w.send(Ev::LastUpdateReported {
        database: "docs".into(),
        result: result_with(5, &[], None),
    });
    assert_eq!(view_of(&w, "docs").transform_notice, None);
    choose(&mut w, "docs", TransformPreset::AccentFolding);
    assert_eq!(
        view_of(&w, "docs").transform_notice.map(|m| m.id),
        Some("settings-databases-transform-needs-update")
    );
    choose(&mut w, "docs", TransformPreset::None);
    assert_eq!(view_of(&w, "docs").transform_notice, None);
}

#[test]
fn the_notice_follows_the_transform_the_index_was_built_with() {
    let mut w = window();
    // nothing known about the Index yet: no notice
    assert_eq!(view_of(&w, "media").transform_notice, None);
    // the Index of media has no Transform, the config has accent folding
    w.send(Ev::LastUpdateReported {
        database: "media".into(),
        result: result_with(5, &[], None),
    });
    assert!(view_of(&w, "media").transform_notice.is_some());
    // an Update built with the config's Transform clears it
    let media = db(&w, "media");
    w.send(Ev::UpdateNowRequested { database: media });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        database: "media".into(),
        now: std::time::UNIX_EPOCH,
        result: Ok(result_with(5, &[], Some(ACCENT_ID))),
    });
    assert_eq!(view_of(&w, "media").transform_notice, None);
    // an equivalent custom ID is the same Transform
    choose(&mut w, "media", TransformPreset::Custom);
    let media = db(&w, "media");
    edit_id(&mut w, media, ACCENT_ID);
    let text = apply(&mut w);
    assert!(text.contains(ACCENT_ID));
    assert_eq!(view_of(&w, "media").transform_notice, None);
}

#[test]
fn a_failed_write_does_not_leave_a_stale_notice() {
    let mut w = window();
    w.send(Ev::LastUpdateReported {
        database: "docs".into(),
        result: result_with(5, &[], None),
    });
    choose(&mut w, "docs", TransformPreset::AccentFolding);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    // the config on disk still has no Transform and so does the Index; only
    // the pending edit explains the notice
    choose(&mut w, "docs", TransformPreset::None);
    assert_eq!(view_of(&w, "docs").transform_notice, None);
}

#[test]
fn going_back_from_a_typed_custom_id_is_not_an_edit() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::Custom);
    let docs = db(&w, "docs");
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(docs),
        value: "x".into(),
    });
    choose(&mut w, "docs", TransformPreset::None);
    assert!(w.drain_commands().is_empty());
    assert!(view_of(&w, "docs").update.row.can_start);
}

#[test]
fn choosing_custom_shows_the_error_at_once_while_the_id_is_empty() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::Custom);
    assert_eq!(
        view_of(&w, "docs").transform_error.map(|m| m.id),
        Some("settings-error-transform-invalid")
    );
}

#[test]
fn update_state_follows_a_rename_and_goes_with_a_removed_database() {
    let mut w = window();
    w.send(Ev::LastUpdateReported {
        database: "docs".into(),
        result: result(3, &[]),
    });
    w.send(Ev::LastUpdateReported {
        database: "media".into(),
        result: result(4, &[]),
    });
    let docs = db(&w, "docs");
    typed(&mut w, FieldId::DatabaseName(docs), "papers");
    apply(&mut w);
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    apply(&mut w);
    assert_eq!(view_of(&w, "papers").update.last.unwrap().entries, 3);
    // a new Database of the removed one's name starts clean
    w.send(Ev::AddDatabase);
    let added = w.view().databases.last().unwrap().id;
    typed(&mut w, FieldId::DatabaseName(added), "media");
    w.send(Ev::AddRoot { database: added });
    let root = w.view().databases.last().unwrap().roots[0].id;
    typed(
        &mut w,
        FieldId::ScanPath(root),
        &crate::common::root("/data/other"),
    );
    apply(&mut w);
    assert_eq!(view_of(&w, "media").update.last, None);
}

#[test]
fn update_now_emits_a_start_command_only_for_an_applied_unchanged_database() {
    let mut w = window();
    let docs = db(&w, "docs");
    assert!(view_of(&w, "docs").update.row.can_start);
    choose(&mut w, "docs", TransformPreset::AccentFolding);
    // the Update reads the config file, so it waits for the write
    assert!(!view_of(&w, "docs").update.row.can_start);
    w.send(Ev::UpdateNowRequested { database: docs });
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { id, .. }] = cmds.as_slice() else {
        panic!("{cmds:?}")
    };
    w.send(Ev::ConfigWritten { id: *id });
    assert!(view_of(&w, "docs").update.row.can_start);
    w.send(Ev::UpdateNowRequested { database: docs });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartUpdate {
            database: "docs".into()
        }]
    );
}

fn progress(database: &str, files: u64, now: u64) -> Ev {
    Ev::UpdateProgress {
        database: database.into(),
        report: scan_report(files, Some(2000), now),
    }
}

#[test]
fn a_running_update_shows_progress_and_blocks_a_second_start() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    let view = view_of(&w, "docs");
    assert_eq!(view.update.row.line.map(|m| m.id), Some("update-queued"));
    assert!(!view.update.row.can_start);
    w.send(progress("docs", 1234, 5));
    let row = view_of(&w, "docs").update.row;
    assert_eq!(row.line.unwrap().id, "update-compact-estimate");
    assert!(row.can_stop && !row.can_start);
    w.send(Ev::UpdateNowRequested { database: docs });
    assert_eq!(w.drain_commands(), []);
    // progress of an Update started elsewhere (the OS timer) is shown too
    w.send(progress("media", 5, 5));
    let media = view_of(&w, "media");
    assert!(media.update.row.line.is_some() && !media.update.row.can_start);
    // progress of an unknown Database is ignored
    w.send(progress("nosuch", 5, 5));
    assert!(w.view().databases.iter().all(|d| d.name != "nosuch"));
}

#[test]
fn a_finished_update_shows_time_entries_duration_and_per_path_errors() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        now: std::time::UNIX_EPOCH,
        result: Ok(result(
            42,
            &[
                ("/home/me/docs/secret", "permission denied"),
                ("/home/me/docs/gone", "no such file"),
            ],
        )),
    });
    let view = view_of(&w, "docs");
    assert_eq!(view.update.row.line, None);
    assert!(view.update.row.can_start);
    let last = view.update.last.unwrap();
    assert_eq!(last.finished_at, 1_700_000_000);
    assert_eq!(last.entries, 42);
    assert_eq!(last.duration_ms, 2500);
    assert_eq!(last.error_count(), 2);
    assert_eq!(last.errors[0].path, "/home/me/docs/secret");
    assert_eq!(last.errors[0].message, "permission denied");
    assert_eq!(view.update.failure, None);
}

#[test]
fn the_last_result_known_at_startup_is_shown_and_a_failed_update_keeps_it() {
    let mut w = window();
    w.send(Ev::LastUpdateReported {
        database: "media".into(),
        result: result(7, &[]),
    });
    assert_eq!(view_of(&w, "media").update.last.unwrap().entries, 7);
    let media = db(&w, "media");
    w.send(Ev::UpdateNowRequested { database: media });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        database: "media".into(),
        now: std::time::UNIX_EPOCH,
        result: Err(UpdateFailure::Locked),
    });
    let view = view_of(&w, "media");
    assert_eq!(view.update.last.unwrap().entries, 7);
    assert_eq!(
        view.update.failure.map(|m| m.id),
        Some("settings-databases-update-locked")
    );
    assert!(view.update.row.can_start);
    // the next start clears the failure
    w.send(Ev::UpdateNowRequested { database: media });
    assert_eq!(view_of(&w, "media").update.failure, None);
}

#[test]
fn a_failed_update_carries_its_problem_as_a_message_argument() {
    use locate64_core::settings_window::MessageArg;
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        now: std::time::UNIX_EPOCH,
        result: Err(UpdateFailure::Failed {
            problem: "disk full".into(),
        }),
    });
    let m = view_of(&w, "docs").update.failure.unwrap();
    assert_eq!(m.id, "settings-databases-update-failed");
    assert_eq!(m.args, [("problem", MessageArg::Text("disk full".into()))]);
}

#[test]
fn an_update_started_before_a_rename_finishes_under_its_old_name() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    typed(&mut w, FieldId::DatabaseName(docs), "papers");
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWritten { id });
    assert_eq!(
        view_of(&w, "papers").update.row.line.map(|m| m.id),
        Some("update-queued")
    );
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        now: std::time::UNIX_EPOCH,
        result: Ok(result(9, &[])),
    });
    let view = view_of(&w, "papers");
    assert_eq!(view.update.row.line, None);
    assert_eq!(view.update.last.unwrap().entries, 9);
    assert!(view.update.row.can_start);
}

#[test]
fn a_failed_write_keeps_the_update_state_of_renamed_and_removed_databases() {
    let mut w = window();
    for (name, n) in [("docs", 3), ("media", 4)] {
        w.send(Ev::LastUpdateReported {
            database: name.into(),
            result: result(n, &[]),
        });
    }
    let docs = db(&w, "docs");
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(docs),
        value: "papers".into(),
    });
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    // the rename is still being typed: only the removal is written
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    // the removed Database is back with what its Index said
    assert_eq!(view_of(&w, "media").update.last.unwrap().entries, 4);
    assert_eq!(view_of(&w, "papers").update.last.unwrap().entries, 3);
}

#[test]
fn a_result_for_an_unknown_database_is_ignored() {
    let mut w = window();
    w.send(Ev::LastUpdateReported {
        database: "ghost".into(),
        result: result(1, &[]),
    });
    // a Database of that name added later starts clean
    w.send(Ev::AddDatabase);
    let added = w.view().databases.last().unwrap().id;
    typed(&mut w, FieldId::DatabaseName(added), "ghost");
    w.send(Ev::AddRoot { database: added });
    let root = w.view().databases.last().unwrap().roots[0].id;
    typed(
        &mut w,
        FieldId::ScanPath(root),
        &crate::common::root("/data/ghost"),
    );
    apply(&mut w);
    assert_eq!(view_of(&w, "ghost").update.last, None);
}

#[test]
fn the_running_update_lists_its_detailed_fields_and_estimate() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.send(progress("docs", 500, 10));
    let ids: Vec<&str> = view_of(&w, "docs")
        .update
        .details
        .iter()
        .map(|f| f.label.id)
        .collect();
    assert!(ids.contains(&"update-field-files"));
    assert!(ids.contains(&"update-field-percent"));
}

#[test]
fn stop_on_a_queued_update_dequeues_and_on_a_running_one_stops_after_confirmation_time() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(Ev::UpdateStopRequested { database: docs });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StopUpdate {
            database: "docs".into()
        }]
    );
    assert_eq!(view_of(&w, "docs").update.row.line, None);
    assert!(view_of(&w, "docs").update.row.can_start);
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(progress("docs", 5, 61));
    assert!(view_of(&w, "docs").update.row.stop_needs_confirmation);
    w.send(Ev::UpdateStopRequested { database: docs });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StopUpdate {
            database: "docs".into()
        }]
    );
    assert_eq!(
        view_of(&w, "docs").update.row.line.unwrap().id,
        "update-stopping"
    );
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        result: Err(UpdateFailure::Cancelled),
        now: at(62),
    });
    let view = view_of(&w, "docs");
    assert_eq!(
        view.update.failure.map(|m| m.id),
        Some("settings-databases-update-cancelled")
    );
    assert!(view.update.row.can_start);
    // a hand-started Update that ran over 30 s and was cancelled notifies
    assert_eq!(
        w.drain_commands(),
        [Cmd::NotifyUpdate {
            server: None,
            database: "docs".into(),
            outcome: locate64_core::UpdateOutcome::Cancelled
        }]
    );
}

#[test]
fn a_failure_notifies_and_a_short_success_does_not() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(progress("docs", 5, 2));
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        result: Ok(result(5, &[])),
        now: at(3),
    });
    assert_eq!(w.drain_commands(), []);
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        result: Err(UpdateFailure::Failed {
            problem: "disk full".into(),
        }),
        now: at(4),
    });
    assert_eq!(
        w.drain_commands(),
        [Cmd::NotifyUpdate {
            server: None,
            database: "docs".into(),
            outcome: locate64_core::UpdateOutcome::Failed
        }]
    );
}

#[test]
fn an_outside_change_to_a_preset_forgets_the_typed_custom_id_and_its_conflict() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::Custom);
    let docs = db(&w, "docs");
    typed(&mut w, FieldId::TransformId(docs), "und-t-d0-hwidth");
    let text = apply(&mut w);
    w.send(Ev::ConfigWritten { id: 0 });
    w.drain_commands();
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(docs),
        value: "und-t-d0-fwidth".into(),
    });
    // the file now gives docs a preset
    w.send(Ev::ConfigReloaded {
        text: text.replace(
            "transform = \"und-t-d0-hwidth\"",
            "transform = \"accent-folding\"",
        ),
    });
    let view = view_of(&w, "docs");
    assert_eq!(view.transform, TransformPreset::AccentFolding);
    assert_eq!(view.transform_custom_id_conflict, None);
    // nothing typed is left to write over the file
    w.send(Ev::FieldCommitted {
        field: FieldId::TransformId(docs),
    });
    assert!(w.drain_commands().is_empty());
}
