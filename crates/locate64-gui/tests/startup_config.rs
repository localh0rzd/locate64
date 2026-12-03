//! How the config file at startup is classified.

use locate64_gui::startup_config::{StartupConfig, startup_config};

fn with_file(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).unwrap();
    (dir, path)
}

#[test]
fn a_valid_file_loads() {
    // a drive makes the POSIX-style root absolute on Windows too
    let drive = if cfg!(windows) { "C:" } else { "" };
    let (_dir, path) = with_file(&format!(
        "[databases.docs]\nroots = [{{ scan_path = \"{drive}/srv\", published_path = \"{drive}/srv\" }}]\n"
    ));
    match startup_config(&path) {
        StartupConfig::Loaded(config) => assert_eq!(config.databases().len(), 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_file_is_a_first_run() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        startup_config(&dir.path().join("config.toml")),
        StartupConfig::Missing
    ));
}

#[test]
fn toml_that_fails_validation_still_opens_in_settings() {
    let (_dir, path) = with_file("exclude = [\"[\"]\n");
    match startup_config(&path) {
        StartupConfig::Invalid(message) => {
            assert!(message.contains("exclusion"), "{message}");
            assert!(message.contains("restarting"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn text_that_is_not_toml_cannot_open_in_settings() {
    let (_dir, path) = with_file("this is = = not toml\n");
    match startup_config(&path) {
        StartupConfig::Unparseable(message) => assert!(message.contains("restarting"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_that_cannot_be_read_cannot_open_in_settings() {
    // a directory where the file should be
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        startup_config(dir.path()),
        StartupConfig::Unparseable(_)
    ));
}

#[test]
fn well_formed_toml_of_the_wrong_shape_still_opens_in_settings() {
    let (_dir, path) = with_file("databases = 5\n");
    assert!(matches!(startup_config(&path), StartupConfig::Invalid(_)));
}
