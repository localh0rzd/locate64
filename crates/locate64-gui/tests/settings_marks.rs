//! The "Saved" and "Saving" marks of the Settings window: which one a control draws, and for how
//! long.

use locate64_core::settings_window::{
    DatabaseRowId, FieldId, Platform, RootRowId, SaveMark, SavedKey, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};
use locate64_gui::settings_marks::{Drawn, SHOWN, SaveMarks, local_line_keys};
use locate64_gui::settings_rows::{LineKind, lines};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

fn view(marks: &[(SavedKey, SaveMark)]) -> BTreeMap<String, SaveMark> {
    marks.iter().map(|(k, m)| (k.id(), *m)).collect()
}

const DARK: Drawn = Drawn {
    saving: false,
    saved: false,
};
const SAVED: Drawn = Drawn {
    saving: false,
    saved: true,
};

#[test]
fn a_new_save_shows_for_two_seconds() {
    let mut marks = SaveMarks::default();
    let start = Instant::now();
    marks.observe(
        &view(&[(SavedKey::Theme, SaveMark::Saved { seq: 1 })]),
        start,
    );
    assert_eq!(marks.draw(&[SavedKey::Theme]), SAVED);
    assert_eq!(marks.next_expiry(), Some(start + SHOWN));
    assert_eq!(SHOWN, Duration::from_secs(2));
    marks.observe(
        &view(&[(SavedKey::Theme, SaveMark::Saved { seq: 1 })]),
        start + SHOWN,
    );
    assert_eq!(marks.draw(&[SavedKey::Theme]), DARK);
    assert_eq!(marks.next_expiry(), None);
}

#[test]
fn a_control_drawn_again_does_not_flash_again() {
    let mut marks = SaveMarks::default();
    let start = Instant::now();
    let held = view(&[(SavedKey::Theme, SaveMark::Saved { seq: 1 })]);
    // saved while another page was open: nothing asked for it
    marks.observe(&held, start);
    marks.observe(&held, start + Duration::from_secs(5));
    assert_eq!(marks.draw(&[SavedKey::Theme]), DARK);
}

#[test]
fn a_save_older_than_one_seen_is_not_new() {
    let mut marks = SaveMarks::default();
    let start = Instant::now();
    marks.observe(
        &view(&[(SavedKey::Theme, SaveMark::Saved { seq: 5 })]),
        start,
    );
    marks.observe(
        &view(&[(SavedKey::Language, SaveMark::Saved { seq: 3 })]),
        start,
    );
    assert_eq!(marks.draw(&[SavedKey::Language]), DARK);
}

#[test]
fn saves_that_arrive_together_all_show() {
    let mut marks = SaveMarks::default();
    marks.observe(
        &view(&[
            (SavedKey::Theme, SaveMark::Saved { seq: 2 }),
            (SavedKey::Language, SaveMark::Saved { seq: 1 }),
        ]),
        Instant::now(),
    );
    assert_eq!(marks.draw(&[SavedKey::Theme]), SAVED);
    assert_eq!(marks.draw(&[SavedKey::Language]), SAVED);
}

#[test]
fn saving_shows_until_the_answer_and_a_line_of_several_controls_shows_any_of_them() {
    let mut marks = SaveMarks::default();
    let start = Instant::now();
    marks.observe(&view(&[(SavedKey::Schedule, SaveMark::Saving)]), start);
    let line = [SavedKey::Theme, SavedKey::Schedule];
    assert_eq!(
        marks.draw(&line),
        Drawn {
            saving: true,
            saved: false
        }
    );
    marks.observe(
        &view(&[(SavedKey::Schedule, SaveMark::Saved { seq: 1 })]),
        start,
    );
    assert_eq!(marks.draw(&line), SAVED);
}

#[test]
fn a_mark_the_model_drops_goes_at_once() {
    let mut marks = SaveMarks::default();
    let start = Instant::now();
    marks.observe(
        &view(&[(SavedKey::Theme, SaveMark::Saved { seq: 1 })]),
        start,
    );
    marks.observe(&view(&[]), start);
    assert_eq!(marks.draw(&[SavedKey::Theme]), DARK);
}

/// The lines of the local Databases section that draw "Saved" after `edit`.
fn marked_after(edit: impl FnOnce(&mut SettingsWindow, DatabaseRowId, RootRowId)) -> Vec<LineKind> {
    let doc = "[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\n";
    let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
    let database = w.view().databases[0].id;
    let root = w.view().databases[0].roots[0].id;
    edit(&mut w, database, root);
    // the host writes what the model asks for
    for command in w.drain_commands() {
        if let Cmd::WriteConfig { id, .. } = command {
            w.send(Ev::ConfigWritten { id });
        }
    }
    let view = w.view();
    let mut marks = SaveMarks::default();
    marks.observe(&view.marks, Instant::now());
    lines(&view)
        .iter()
        .filter(|(r, l)| marks.draw(&local_line_keys(*r, l)).saved)
        .map(|(_, l)| l.kind)
        .collect()
}

#[test]
fn a_saved_change_marks_the_line_it_is_on() {
    let typed = |field: fn(DatabaseRowId, RootRowId) -> FieldId, value: &str| {
        let value = value.to_string();
        move |w: &mut SettingsWindow, d: DatabaseRowId, r: RootRowId| {
            let field = field(d, r);
            w.send(Ev::FieldEdited {
                field: field.clone(),
                value,
            });
            w.send(Ev::FieldCommitted { field });
        }
    };
    assert_eq!(
        marked_after(typed(|d, _| FieldId::DatabaseName(d), "music")),
        [LineKind::DatabaseName]
    );
    assert_eq!(
        marked_after(|w, database, _| w.send(Ev::OneFilesystemSet {
            database,
            value: false
        })),
        [LineKind::DatabaseTools]
    );
    assert_eq!(
        marked_after(|w, _, root| w.send(Ev::ExcludeAdded {
            root,
            glob: "build/".into()
        })),
        [LineKind::Exclude]
    );
    assert_eq!(
        marked_after(|w, _, root| w.send(Ev::RootGlobalExcludeSet { root, value: false })),
        [LineKind::RootGlobal]
    );
    assert_eq!(
        marked_after(|w, _, _| w.send(Ev::GlobalExcludeAdded {
            pattern: "*.bak".into()
        })),
        [LineKind::GlobalHeader]
    );
}
