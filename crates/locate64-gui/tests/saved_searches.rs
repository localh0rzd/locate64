//! The local Saved searches file, and the account wire format.

use locate64_core::search_window::{SavedSearch, SavedSearchStore, ViewMode, ViewSettings};
use locate64_gui::saved_searches::LocalSavedSearches;

fn search(name: &str, query: &str) -> SavedSearch {
    SavedSearch {
        name: name.into(),
        store: SavedSearchStore::Local,
        query: query.into(),
        settings: ViewSettings::default(),
        id: None,
    }
}

fn file() -> (tempfile::TempDir, LocalSavedSearches) {
    let dir = tempfile::tempdir().unwrap();
    let f = LocalSavedSearches::in_dir(dir.path());
    (dir, f)
}

#[test]
fn a_missing_file_has_no_saved_searches() {
    let (_d, f) = file();
    assert_eq!(f.load(), (Vec::<SavedSearch>::new(), 0));
}

#[test]
fn saved_searches_are_stored_next_to_the_config_in_order() {
    let (dir, f) = file();
    f.upsert(&search("photos", "ext:jpg")).unwrap();
    f.upsert(&search("big", "size:>1G")).unwrap();
    assert!(dir.path().join("saved-searches.json").is_file());
    assert_eq!(
        f.load(),
        (
            vec![search("photos", "ext:jpg"), search("big", "size:>1G")],
            0
        )
    );
    assert!(!dir.path().join("saved-searches.tmp").exists());
}

#[test]
fn saving_under_an_existing_name_replaces_it_in_place() {
    let (_d, f) = file();
    f.upsert(&search("a", "one")).unwrap();
    f.upsert(&search("b", "two")).unwrap();
    let mut changed = search("a", "three");
    changed.settings.view = ViewMode::List;
    f.upsert(&changed).unwrap();
    assert_eq!(f.load(), (vec![changed, search("b", "two")], 0));
}

#[test]
fn an_unreadable_file_loads_empty_with_one_skipped_so_the_model_can_say_so() {
    let (dir, f) = file();
    std::fs::write(dir.path().join("saved-searches.json"), "garbage").unwrap();
    assert_eq!(f.load(), (Vec::<SavedSearch>::new(), 1));
}

#[test]
fn an_unreadable_file_is_kept_when_saving_fails_rather_than_overwritten() {
    let (dir, f) = file();
    std::fs::write(dir.path().join("saved-searches.json"), "garbage").unwrap();
    assert!(f.upsert(&search("a", "x")).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("saved-searches.json")).unwrap(),
        "garbage"
    );
}

#[test]
fn a_malformed_entry_makes_the_save_fail_and_the_file_stays() {
    let (dir, f) = file();
    let text = r#"[{"name": "ok", "query": "x"}, {"query": "no name"}]"#;
    std::fs::write(dir.path().join("saved-searches.json"), text).unwrap();
    let (found, skipped) = f.load();
    assert_eq!(
        (found.len(), skipped),
        (1, 1),
        "the readable entry still loads"
    );
    assert!(f.upsert(&search("new", "y")).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("saved-searches.json")).unwrap(),
        text
    );
}
