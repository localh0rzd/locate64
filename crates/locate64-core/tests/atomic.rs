#![cfg(feature = "native")]
use locate64_core::{
    Replaced, WriteMode as Mode, replace_user_file, replace_user_file_if_unchanged,
};

fn entries(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn replaces_the_file_and_leaves_no_temp_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    replace_user_file(&path, b"one", Mode::KeepExisting).unwrap();
    replace_user_file(&path, b"two", Mode::KeepExisting).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
    assert_eq!(entries(dir.path()), ["c.toml"]);
}

#[cfg(unix)]
#[test]
fn keeps_the_permissions_of_the_file_it_replaces() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    std::fs::write(&path, "x").unwrap();
    for mode in [0o600, 0o640] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        replace_user_file(&path, b"y", Mode::KeepExisting).unwrap();
        let got = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(got, mode);
    }
}

#[cfg(unix)]
#[test]
fn private_files_are_0600_even_when_replacing_a_wider_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tok");
    std::fs::write(&path, "x").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    replace_user_file(&path, b"y", Mode::Private).unwrap();
    let got = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(got, 0o600);
}

#[cfg(unix)]
#[test]
fn writes_through_a_symlink_to_its_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("real.toml");
    let link = dir.path().join("config.toml");
    std::fs::write(&target, "old").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    replace_user_file(&link, b"new", Mode::KeepExisting).unwrap();
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
}

#[test]
fn a_write_based_on_the_text_on_disk_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    std::fs::write(&path, "one").unwrap();
    let done = replace_user_file_if_unchanged(&path, "one", b"two", Mode::KeepExisting).unwrap();
    assert_eq!(done, Replaced::Done);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
    assert_eq!(entries(dir.path()), ["c.toml"]);
}

#[test]
fn a_write_based_on_other_text_writes_nothing_and_reports_the_current_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    std::fs::write(&path, "edited by hand").unwrap();
    let done = replace_user_file_if_unchanged(&path, "one", b"two", Mode::KeepExisting).unwrap();
    assert_eq!(done, Replaced::Changed("edited by hand".into()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited by hand");
    assert_eq!(entries(dir.path()), ["c.toml"]);
}

#[test]
fn the_first_write_without_a_file_has_the_empty_base() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("c.toml");
    let done = replace_user_file_if_unchanged(&path, "", b"new", Mode::KeepExisting).unwrap();
    assert_eq!(done, Replaced::Done);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
}

#[test]
fn a_file_that_is_gone_under_a_base_that_is_not_empty_is_an_error_not_a_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    let err = replace_user_file_if_unchanged(&path, "one", b"two", Mode::KeepExisting).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    assert!(!path.exists());
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn a_file_that_appeared_since_a_write_based_on_no_file_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    std::fs::write(&path, "made meanwhile").unwrap();
    let done = replace_user_file_if_unchanged(&path, "", b"new", Mode::KeepExisting).unwrap();
    assert_eq!(done, Replaced::Changed("made meanwhile".into()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "made meanwhile");
}

#[test]
fn a_file_that_cannot_be_read_as_text_is_an_error_not_a_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.toml");
    std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    assert!(replace_user_file_if_unchanged(&path, "", b"new", Mode::KeepExisting).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe, 0x00]);
}
