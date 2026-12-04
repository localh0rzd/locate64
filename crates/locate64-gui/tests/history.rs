//! History file storage: one Query per line, newest last.

use locate64_gui::history::HistoryFile;

fn file() -> (tempfile::TempDir, HistoryFile) {
    let dir = tempfile::tempdir().unwrap();
    let history = HistoryFile::in_dir(dir.path());
    (dir, history)
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_missing_file_is_empty_history() {
    let (_dir, h) = file();
    assert_eq!(h.load(), Vec::<String>::new());
}

#[test]
fn history_is_stored_next_to_the_config_one_query_per_line_newest_last() {
    let (dir, h) = file();
    h.store(&list(&["b c", "a"])).unwrap();
    let text = std::fs::read_to_string(dir.path().join("history")).unwrap();
    assert_eq!(text, "a\nb c\n");
}

#[test]
fn loading_returns_the_most_recent_first() {
    let (_dir, h) = file();
    h.store(&list(&["c", "b", "a"])).unwrap();
    assert_eq!(h.load(), ["c", "b", "a"]);
}

#[test]
fn storing_replaces_the_file_with_exactly_the_given_list() {
    let (_dir, h) = file();
    h.store(&list(&["d", "c", "b", "a"])).unwrap();
    h.store(&list(&["d", "c"])).unwrap();
    assert_eq!(h.load(), ["d", "c"]);
}

#[test]
fn a_list_longer_than_the_default_limit_is_kept_whole() {
    // a raised limit must survive: the file is not cut to the startup limit
    let (_dir, h) = file();
    let many: Vec<String> = (0..250).rev().map(|i| format!("q{i}")).collect();
    h.store(&many).unwrap();
    let loaded = h.load();
    assert_eq!(loaded.len(), 250);
    assert_eq!(loaded[0], "q249");
    assert_eq!(loaded.last().unwrap(), "q0");
}

#[test]
fn storing_no_entries_leaves_no_history() {
    let (_dir, h) = file();
    h.store(&list(&["a"])).unwrap();
    h.store(&[]).unwrap();
    assert_eq!(h.load(), Vec::<String>::new());
}

#[test]
fn a_query_with_a_line_break_is_not_stored_and_blank_lines_are_ignored() {
    let (dir, h) = file();
    h.store(&list(&["one\ntwo", "carriage\rreturn"])).unwrap();
    assert_eq!(h.load(), Vec::<String>::new());
    h.store(&list(&["b", "x\ny", "a"])).unwrap();
    assert_eq!(h.load(), ["b", "a"]);
    std::fs::write(dir.path().join("history"), "a\n\n  \nb\n").unwrap();
    assert_eq!(h.load(), ["b", "a"]);
}

#[test]
fn an_unreadable_file_is_empty_history_and_store_replaces_it() {
    let (dir, h) = file();
    std::fs::write(dir.path().join("history"), [0xff, 0xfe, b'\n']).unwrap();
    assert_eq!(h.load(), Vec::<String>::new());
    h.store(&list(&["a"])).unwrap();
    assert_eq!(h.load(), ["a"]);
}

#[test]
fn storing_leaves_no_temporary_file_behind() {
    let (dir, h) = file();
    h.store(&list(&["a"])).unwrap();
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["history"]);
}

#[test]
fn storing_creates_the_config_directory_when_it_does_not_exist_yet() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("not").join("yet");
    let h = HistoryFile::in_dir(&config_dir);
    h.store(&list(&["a"])).unwrap();
    assert_eq!(h.load(), ["a"]);
}

#[test]
fn clearing_removes_every_query_and_a_missing_file_is_fine() {
    let (dir, h) = file();
    h.clear().unwrap();
    h.store(&list(&["a"])).unwrap();
    h.clear().unwrap();
    assert_eq!(h.load(), Vec::<String>::new());
    assert!(!dir.path().join("history").exists());
    h.store(&list(&["b"])).unwrap();
    assert_eq!(h.load(), ["b"]);
}

#[test]
fn clearing_history_tells_the_search_window_only_after_the_file_is_cleared() {
    use locate64_gui::history::clear_history;
    let (_dir, h) = file();
    h.store(&list(&["a"])).unwrap();
    let mut forgot = false;
    assert_eq!(clear_history(&h, || forgot = true), Ok(()));
    assert!(forgot);
    assert_eq!(h.load(), Vec::<String>::new());
    // nothing to clear is fine
    assert_eq!(clear_history(&h, || {}), Ok(()));
}

#[test]
fn a_failed_clear_reports_why_and_leaves_the_search_window_alone() {
    use locate64_gui::history::clear_history;
    let dir = tempfile::tempdir().unwrap();
    // a directory where the file should be: it cannot be removed as a file
    std::fs::create_dir(dir.path().join("history")).unwrap();
    let h = HistoryFile::in_dir(dir.path());
    let mut forgot = false;
    let err = clear_history(&h, || forgot = true).unwrap_err();
    assert!(!forgot);
    assert!(
        err.starts_with("The History could not be cleared: "),
        "{err}"
    );
}
