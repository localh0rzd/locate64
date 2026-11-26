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
            LineKind::DatabaseTools,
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
    let view = window().view();
    let lines = lines(&view);
    assert_eq!(lines[3].1.error, "");
    assert_eq!(lines[8].1.error, "The Scan path must be absolute.");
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
    assert_eq!(at(12).add_root(false), Some(Ev::AddRoot { database: db }));
    assert_eq!(
        at(12).add_root(true),
        Some(Ev::AddRootByPickingRequested { database: db })
    );
    assert_eq!(
        at(12).one_filesystem(true),
        Some(Ev::OneFilesystemSet {
            database: db,
            value: true
        })
    );
    assert_eq!(
        at(12).remove_database(),
        Some(Ev::RemoveDatabaseRequested { database: db })
    );
}

#[test]
fn a_control_on_the_wrong_line_sends_nothing() {
    let view = window().view();
    let lines = lines(&view);
    assert_eq!(lines[2].0.browse(), None);
    assert_eq!(lines[12].0.edited("x".into()), None);
    assert_eq!(lines[2].0.preset_added(ExcludePreset::Git), None);
}

#[test]
fn cancel_puts_the_edited_text_back_into_the_lines() {
    let mut w = window();
    let view = w.view();
    let field = lines(&view)[3].0.edited("/other".into()).unwrap();
    w.send(field);
    assert_eq!(lines(&w.view())[3].1.text, "/other");
    w.send(Ev::Cancel);
    assert_eq!(lines(&w.view())[3].1.text, "/data/docs");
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
