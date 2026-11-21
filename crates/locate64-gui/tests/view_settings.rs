//! Stored view settings: one file per Database next to the config.

use locate64_core::search_window::{Column, SourceId, ViewMode, ViewSettings};
use locate64_core::{Direction, Order, SortKey};
use locate64_gui::view_settings::ViewSettingsStore;

fn custom() -> ViewSettings {
    ViewSettings {
        view: ViewMode::Thumbnails,
        optional_columns: vec![Column::Ext, Column::Created],
        sort: Order::By(SortKey::Modified, Direction::Descending),
        preview_open: true,
        preview_width: 500,
        thumbnail_size: 96,
    }
}

fn store() -> (tempfile::TempDir, ViewSettingsStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = ViewSettingsStore::in_dir(dir.path());
    (dir, s)
}

#[test]
fn nothing_stored_loads_as_none() {
    let (_d, s) = store();
    assert_eq!(s.load(&SourceId::new("media")), None);
}

#[test]
fn each_database_has_its_own_file_next_to_the_config() {
    let (dir, s) = store();
    s.store(&SourceId::new("media"), &custom()).unwrap();
    s.store(
        &SourceId::new("docs@http://srv.test"),
        &ViewSettings::default(),
    )
    .unwrap();
    assert_eq!(s.load(&SourceId::new("media")), Some(custom()));
    assert_eq!(
        s.load(&SourceId::new("docs@http://srv.test")),
        Some(ViewSettings::default())
    );
    assert_eq!(s.load(&SourceId::new("other")), None);
    let files: Vec<_> = std::fs::read_dir(dir.path().join("view-settings"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(
        files
            .iter()
            .all(|f| !f.contains('/') && !f.ends_with(".tmp"))
    );
}

#[test]
fn storing_again_replaces_the_file() {
    let (_d, s) = store();
    let id = SourceId::new("media");
    s.store(&id, &custom()).unwrap();
    s.store(&id, &ViewSettings::default()).unwrap();
    assert_eq!(s.load(&id), Some(ViewSettings::default()));
}

#[test]
fn an_unreadable_file_loads_as_none() {
    let (dir, s) = store();
    let id = SourceId::new("media");
    s.store(&id, &custom()).unwrap();
    let file = std::fs::read_dir(dir.path().join("view-settings"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(file, "{ not json").unwrap();
    assert_eq!(s.load(&id), None);
}

#[test]
fn database_names_cannot_escape_the_directory() {
    let (dir, s) = store();
    s.store(&SourceId::new("../../evil"), &custom()).unwrap();
    assert!(!dir.path().parent().unwrap().join("evil").exists());
    assert_eq!(s.load(&SourceId::new("../../evil")), Some(custom()));
}
