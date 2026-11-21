//! Transform choice, "Update now" and last Update results of the settings model.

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
    SettingsWindow::new(DOC, Platform::default()).unwrap()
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

fn choose(w: &mut SettingsWindow, name: &str, choice: TransformPreset) {
    let database = db(w, name);
    w.send(Ev::TransformChosen { database, choice });
}

fn apply(w: &mut SettingsWindow) -> String {
    assert!(w.view().apply_enabled);
    w.send(Ev::Apply);
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { id, text }] => {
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
        transform_id: transform_id.map(Into::into),
        finished_at: 1_700_000_000,
        entries,
        duration_ms: 2500,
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
    assert!(text.contains("scan_path = \"/data/media\""));
}

#[test]
fn a_custom_id_compiled_in_is_accepted_and_written() {
    let mut w = window();
    choose(&mut w, "docs", TransformPreset::Custom);
    let docs = db(&w, "docs");
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(docs),
        value: "und-t-d0-hwidth".into(),
    });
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
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(docs),
        value: "no-such-transform".into(),
    });
    let view = view_of(&w, "docs");
    assert_eq!(
        view.transform_error.map(|m| m.id),
        Some("settings-error-transform-invalid")
    );
    assert_eq!(view.error, None);
    assert!(!w.view().apply_enabled);
    // an empty custom ID is not a Transform either
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(docs),
        value: String::new(),
    });
    assert!(view_of(&w, "docs").transform_error.is_some());
}

#[test]
fn an_edited_transform_shows_the_full_update_notice_and_switching_back_removes_it() {
    let mut w = window();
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
        result: Ok(result_with(5, &[], Some(ACCENT_ID))),
    });
    assert_eq!(view_of(&w, "media").transform_notice, None);
    // an equivalent custom ID is the same Transform
    choose(&mut w, "media", TransformPreset::Custom);
    let media = db(&w, "media");
    w.send(Ev::FieldEdited {
        field: FieldId::TransformId(media),
        value: ACCENT_ID.into(),
    });
    let text = apply(&mut w);
    assert!(text.contains(ACCENT_ID));
    assert_eq!(view_of(&w, "media").transform_notice, None);
}

#[test]
fn a_failed_apply_does_not_leave_a_stale_notice() {
    let mut w = window();
    w.send(Ev::LastUpdateReported {
        database: "docs".into(),
        result: result_with(5, &[], None),
    });
    choose(&mut w, "docs", TransformPreset::AccentFolding);
    w.send(Ev::Apply);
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
    assert!(!w.view().apply_enabled);
    assert!(view_of(&w, "docs").update_now_enabled);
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
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(docs),
        value: "papers".into(),
    });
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
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(added),
        value: "media".into(),
    });
    w.send(Ev::AddRoot { database: added });
    let root = w.view().databases.last().unwrap().roots[0].id;
    w.send(Ev::FieldEdited {
        field: FieldId::ScanPath(root),
        value: "/data/other".into(),
    });
    apply(&mut w);
    assert_eq!(view_of(&w, "media").update.last, None);
}

#[test]
fn update_now_emits_a_start_command_only_for_an_applied_unchanged_database() {
    let mut w = window();
    let docs = db(&w, "docs");
    assert!(view_of(&w, "docs").update_now_enabled);
    choose(&mut w, "docs", TransformPreset::AccentFolding);
    // the Update reads the config file, so unapplied edits must be applied first
    assert!(!view_of(&w, "docs").update_now_enabled);
    w.send(Ev::UpdateNowRequested { database: docs });
    assert_eq!(w.drain_commands(), []);
    apply(&mut w);
    assert!(view_of(&w, "docs").update_now_enabled);
    w.send(Ev::UpdateNowRequested { database: docs });
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartUpdate {
            database: "docs".into()
        }]
    );
}

#[test]
fn a_running_update_shows_progress_and_blocks_a_second_start() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    let view = view_of(&w, "docs");
    assert_eq!(view.update.progress, Some(0));
    assert!(!view.update_now_enabled);
    w.send(Ev::UpdateProgress {
        database: "docs".into(),
        entries_scanned: 1234,
    });
    assert_eq!(view_of(&w, "docs").update.progress, Some(1234));
    w.send(Ev::UpdateNowRequested { database: docs });
    assert_eq!(w.drain_commands(), []);
    // progress of a Database that is not updating is ignored
    w.send(Ev::UpdateProgress {
        database: "media".into(),
        entries_scanned: 5,
    });
    assert_eq!(view_of(&w, "media").update.progress, None);
}

#[test]
fn a_finished_update_shows_time_entries_duration_and_per_path_errors() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::UpdateNowRequested { database: docs });
    w.drain_commands();
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        result: Ok(result(
            42,
            &[
                ("/home/me/docs/secret", "permission denied"),
                ("/home/me/docs/gone", "no such file"),
            ],
        )),
    });
    let view = view_of(&w, "docs");
    assert_eq!(view.update.progress, None);
    assert!(view.update_now_enabled);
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
        result: Err(UpdateFailure::Locked),
    });
    let view = view_of(&w, "media");
    assert_eq!(view.update.last.unwrap().entries, 7);
    assert_eq!(
        view.update.failure.map(|m| m.id),
        Some("settings-databases-update-locked")
    );
    assert!(view.update_now_enabled);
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
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(docs),
        value: "papers".into(),
    });
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWritten { id });
    assert_eq!(view_of(&w, "papers").update.progress, Some(0));
    w.send(Ev::UpdateFinished {
        database: "docs".into(),
        result: Ok(result(9, &[])),
    });
    let view = view_of(&w, "papers");
    assert_eq!(view.update.progress, None);
    assert_eq!(view.update.last.unwrap().entries, 9);
    assert!(view.update_now_enabled);
}

#[test]
fn a_failed_apply_keeps_the_update_state_of_renamed_and_removed_databases() {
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
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    assert_eq!(view_of(&w, "papers").update.last.unwrap().entries, 3);
    // the removal is still pending; cancelling brings the Database back
    w.send(Ev::Cancel);
    assert_eq!(view_of(&w, "docs").update.last.unwrap().entries, 3);
    assert_eq!(view_of(&w, "media").update.last.unwrap().entries, 4);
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
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(added),
        value: "ghost".into(),
    });
    w.send(Ev::AddRoot { database: added });
    let root = w.view().databases.last().unwrap().roots[0].id;
    w.send(Ev::FieldEdited {
        field: FieldId::ScanPath(root),
        value: "/data/ghost".into(),
    });
    apply(&mut w);
    assert_eq!(view_of(&w, "ghost").update.last, None);
}
