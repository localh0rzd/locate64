//! The hidden desktop entry an AppImage writes so the desktop shows its name
//! and icon.
#![cfg(target_os = "linux")]

use locate64_gui::app_icon::APP_ID;
use locate64_gui::appimage_entry::install;
use std::path::{Path, PathBuf};

fn dirs(root: &Path) -> Vec<PathBuf> {
    vec![root.join("home"), root.join("system")]
}

fn entry(data_dir: &Path) -> PathBuf {
    data_dir.join("applications/locate64-gui.desktop")
}

#[test]
fn the_entry_names_the_app_and_an_icon_that_is_there() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = dirs(tmp.path());
    assert!(install(&dirs, Path::new("/apps/locate 64.AppImage")).unwrap());
    let text = std::fs::read_to_string(entry(&dirs[0])).unwrap();
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key} in {text}"))
    };
    assert_eq!(get("Name"), "locate64");
    assert_eq!(get("StartupWMClass"), APP_ID);
    assert_eq!(get("Exec"), "\"/apps/locate 64.AppImage\" %u");
    assert_eq!(get("TryExec"), "/apps/locate 64.AppImage");
    assert_eq!(get("NoDisplay"), "true");
    assert!(
        std::fs::read_to_string(get("Icon"))
            .unwrap()
            .contains("<svg")
    );
}

#[test]
fn a_moved_appimage_replaces_its_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = dirs(tmp.path());
    install(&dirs, Path::new("/old.AppImage")).unwrap();
    assert!(install(&dirs, Path::new("/new.AppImage")).unwrap());
    let text = std::fs::read_to_string(entry(&dirs[0])).unwrap();
    assert!(
        text.contains("/new.AppImage") && !text.contains("/old.AppImage"),
        "{text}"
    );
}

#[test]
fn an_installed_entry_is_left_alone_wherever_it_is() {
    for at in [0, 1] {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = dirs(tmp.path());
        let file = entry(&dirs[at]);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "[Desktop Entry]\nName=theirs\n").unwrap();
        assert!(!install(&dirs, Path::new("/x.AppImage")).unwrap());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "[Desktop Entry]\nName=theirs\n"
        );
        assert_eq!(entry(&dirs[0]).exists(), at == 0);
    }
}
