//! The Databases section as flat lines, and the model events its controls send.

use locate64_core::settings_window::{
    ExcludePreset, FieldId, Platform, SettingsWindow, SettingsWindowEvent as Ev,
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
            LineKind::DatabaseName,
            LineKind::ScanPath,
            LineKind::PublishedPath,
            LineKind::Exclude,
            LineKind::RootTools,
            LineKind::ScanPath,
            LineKind::PublishedPath,
            LineKind::RootTools,
            LineKind::DatabaseTools,
        ]
    );
    let text = |i: usize| lines[i].1.text.as_str();
    assert_eq!(text(0), "docs");
    assert_eq!(text(1), "/data/docs");
    assert_eq!(text(2), "/mnt/docs");
    assert_eq!(text(3), "**/.git");
}

#[test]
fn published_path_lines_carry_the_default_marker_and_help() {
    let view = window().view();
    let lines = lines(&view);
    // the first Root has its own Published path, the second follows its Scan path
    assert!(!lines[2].1.published_is_default);
    assert!(lines[6].1.published_is_default);
    assert!(lines[2].1.note.starts_with("The path shown to users"));
}

#[test]
fn errors_show_on_the_line_they_belong_to() {
    let view = window().view();
    let lines = lines(&view);
    assert_eq!(lines[1].1.error, "");
    assert_eq!(lines[5].1.error, "The Scan path must be absolute.");
}

#[test]
fn the_one_filesystem_line_has_the_checkbox_and_the_warning() {
    let view = window().view();
    let lines = lines(&view);
    let last = &lines.last().unwrap().1;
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
        at(0).edited("x".into()),
        Some(Ev::FieldEdited {
            field: FieldId::DatabaseName(db),
            value: "x".into()
        })
    );
    assert_eq!(
        at(1).edited("/a".into()),
        Some(Ev::FieldEdited {
            field: FieldId::ScanPath(root),
            value: "/a".into()
        })
    );
    assert_eq!(
        at(2).edited("/b".into()),
        Some(Ev::FieldEdited {
            field: FieldId::PublishedPath(root),
            value: "/b".into()
        })
    );
    assert_eq!(
        at(3).edited("**/x".into()),
        Some(Ev::FieldEdited {
            field: FieldId::Exclude(root, 0),
            value: "**/x".into()
        })
    );
    assert_eq!(at(1).browse(), Some(Ev::PickFolderRequested { root }));
    assert_eq!(at(1).remove_root(), Some(Ev::RemoveRoot { root }));
    assert_eq!(
        at(3).exclude_removed(),
        Some(Ev::ExcludeRemoved { root, index: 0 })
    );
    assert_eq!(
        at(4).exclude_added("**/tmp".into()),
        Some(Ev::ExcludeAdded {
            root,
            glob: "**/tmp".into()
        })
    );
    assert_eq!(
        at(4).preset_added(ExcludePreset::Caches),
        Some(Ev::ExcludePresetAdded {
            root,
            preset: ExcludePreset::Caches
        })
    );
    assert_eq!(at(8).add_root(false), Some(Ev::AddRoot { database: db }));
    assert_eq!(
        at(8).add_root(true),
        Some(Ev::AddRootByPickingRequested { database: db })
    );
    assert_eq!(
        at(8).one_filesystem(true),
        Some(Ev::OneFilesystemSet {
            database: db,
            value: true
        })
    );
    assert_eq!(
        at(8).remove_database(),
        Some(Ev::RemoveDatabaseRequested { database: db })
    );
}

#[test]
fn a_control_on_the_wrong_line_sends_nothing() {
    let view = window().view();
    let lines = lines(&view);
    assert_eq!(lines[0].0.browse(), None);
    assert_eq!(lines[8].0.edited("x".into()), None);
    assert_eq!(lines[0].0.preset_added(ExcludePreset::Git), None);
}

#[test]
fn cancel_puts_the_edited_text_back_into_the_lines() {
    let mut w = window();
    let view = w.view();
    let field = lines(&view)[1].0.edited("/other".into()).unwrap();
    w.send(field);
    assert_eq!(lines(&w.view())[1].1.text, "/other");
    w.send(Ev::Cancel);
    assert_eq!(lines(&w.view())[1].1.text, "/data/docs");
}
