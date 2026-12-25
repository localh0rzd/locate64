//! The Error list of an Update: the file beside the Index.
#![cfg(feature = "native")]
use locate64_core::{
    Config, ErrorList, ErrorListError, Index, PathError, RuleSet, UpdateError, UpdateOptions,
    UpdateReport, error_list_path, index_files, read_error_list, update, update_with,
};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

struct Setup {
    tree: TempDir,
    data: TempDir,
    config: Config,
}

fn setup() -> Setup {
    let tree = TempDir::new().unwrap();
    let scan = tree.path().display().to_string().replace('\\', "/");
    let config = Config::parse(&format!(
        "[databases.test]\n[[databases.test.roots]]\nscan_path = '{scan}'\n"
    ))
    .unwrap();
    Setup {
        tree,
        data: TempDir::new().unwrap(),
        config,
    }
}

impl Setup {
    fn update(&self) -> UpdateReport {
        update(self.config.database("test").unwrap(), self.data.path()).unwrap()
    }
}

/// The stored Error list, if there is a readable one.
fn stored_list(s: &Setup) -> Option<ErrorList> {
    let bytes = std::fs::read(error_list_path(s.data.path(), "test")).ok()?;
    read_error_list(&bytes).ok()
}

/// A directory whose name is not UTF-8: an Update reports it as an error.
/// False where the filesystem rejects such names.
#[cfg(target_os = "linux")]
fn add_bad_name(s: &Setup, name: &[u8]) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let bad = s.tree.path().join(std::ffi::OsStr::from_bytes(name));
    std::fs::create_dir(bad).is_ok()
}

#[cfg(target_os = "linux")]
#[test]
fn an_update_stores_its_errors_with_the_index_version() {
    let s = setup();
    if !add_bad_name(&s, b"a: b\n\\c\r-\xff") || !add_bad_name(&s, b"z-\xfe") {
        return;
    }
    let report = s.update();

    let list = stored_list(&s).unwrap();
    assert_eq!(list.index_version, report.index_version());
    assert_eq!(list.errors.len(), 2);
    let root = s.tree.path().display();
    assert_eq!(list.errors[0].path, format!("{root}/a: b\n\\c\r-\u{fffd}"));
    assert_eq!(list.errors[0].message, "name is not valid UTF-8; skipped");
    assert_eq!(list.errors[1].path, format!("{root}/z-\u{fffd}"));
}

/// An Error list file holding `text`.
fn file_of(text: &str) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(text.as_bytes(), ruzstd::encoding::CompressionLevel::Fastest)
}

#[test]
fn a_colon_and_space_in_a_message_stays_in_the_message() {
    let list = read_error_list(&file_of(
        "locate64-errors 1 7 1\n  /a: b: cannot read:\\sdenied\n",
    ))
    .unwrap();
    assert_eq!(list.index_version, 7);
    assert_eq!(
        list.errors,
        [PathError {
            path: "/a: b".into(),
            message: "cannot read: denied".into()
        }]
    );
}

#[test]
fn an_unknown_format_version_is_rejected() {
    assert_eq!(
        read_error_list(&file_of("locate64-errors 2 7 1\n  /a: denied\n")),
        Err(ErrorListError::UnknownVersion("2".into()))
    );
}

#[test]
fn a_damaged_file_is_rejected() {
    let cut = file_of("locate64-errors 1 7 2\n  /a: denied\n");
    let stored = file_of("locate64-errors 1 7 1\n  /a: denied\n");
    for bytes in [
        &b"not zstd"[..],
        &cut,
        &stored[..stored.len() - 3],
        &file_of("something else\n"),
    ] {
        assert_eq!(read_error_list(bytes), Err(ErrorListError::Damaged));
    }
}

/// A Database whose last Update stored an Error list. `None` where the
/// filesystem rejects names that are not UTF-8.
#[cfg(target_os = "linux")]
fn with_a_stored_list() -> Option<(Setup, Vec<u8>)> {
    let s = setup();
    if !add_bad_name(&s, b"bad-\xff") {
        return None;
    }
    s.update();
    let stored = std::fs::read(error_list_path(s.data.path(), "test")).unwrap();
    Some((s, stored))
}

#[cfg(target_os = "linux")]
#[test]
fn an_update_without_errors_removes_the_list_and_temp_debris() {
    let Some((s, _)) = with_a_stored_list() else {
        return;
    };
    let debris = s.data.path().join("test.errors.zst.tmp.1.2");
    std::fs::write(&debris, b"half").unwrap();
    let bad = s.tree.path().read_dir().unwrap().next().unwrap().unwrap();
    std::fs::remove_dir(bad.path()).unwrap();

    s.update();
    assert!(!error_list_path(s.data.path(), "test").exists());
    assert_eq!(stored_list(&s), None);
    assert!(!debris.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_or_cancelled_update_keeps_the_previous_list() {
    let Some((s, stored)) = with_a_stored_list() else {
        return;
    };
    let path = error_list_path(s.data.path(), "test");
    let db = s.config.database("test").unwrap();

    let flag = AtomicBool::new(true);
    let options = UpdateOptions::default().cancel(&flag);
    let cancelled = update_with(db, s.data.path(), &options);
    assert!(matches!(cancelled, Err(UpdateError::Cancelled)));
    assert_eq!(std::fs::read(&path).unwrap(), stored);

    std::fs::remove_dir_all(s.tree.path()).unwrap();
    assert!(update(db, s.data.path()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), stored);
}

#[cfg(target_os = "linux")]
#[test]
fn the_list_is_one_of_the_databases_files_and_no_part_of_an_export() {
    let Some((s, _)) = with_a_stored_list() else {
        return;
    };
    let index = Index::open(s.data.path().join("test.l64")).unwrap();
    let export = index.export(&RuleSet::new().allow("/").unwrap()).unwrap();
    let message = b"not valid UTF-8";
    assert!(!export.main().windows(message.len()).any(|w| w == message));

    // deleting a Database deletes these
    for file in index_files(s.data.path(), "test") {
        let _ = std::fs::remove_file(file);
    }
    assert_eq!(stored_list(&s), None);
}

#[cfg(target_os = "linux")]
#[test]
fn a_list_that_cannot_be_stored_is_reported_by_the_update() {
    let s = setup();
    if !add_bad_name(&s, b"bad-\xff") {
        return;
    }
    assert!(s.update().error_list_failure().is_none());
    let path = error_list_path(s.data.path(), "test");
    std::fs::remove_file(&path).unwrap();
    // a non-empty directory where the list goes
    std::fs::create_dir_all(path.join("x")).unwrap();

    let report = s.update();
    assert!(report.error_list_failure().is_some());
    assert_eq!(stored_list(&s), None);
}
