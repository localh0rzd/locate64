//! `locate64://` registration on Linux: a `.desktop` file for the scheme and
//! the default-handler entry, written under a sandboxed per-user profile.
#![cfg(target_os = "linux")]

use locate64_gui::protocol::freedesktop::Profile;
use std::path::Path;
use std::process::Command;

fn sandbox() -> (tempfile::TempDir, Profile) {
    let dir = tempfile::tempdir().unwrap();
    // data/, config/ and the hermetic xdg-mime environment all under the temp dir.
    let profile = Profile::sandboxed(dir.path());
    (dir, profile)
}

fn desktop_file(p: &Profile) -> std::path::PathBuf {
    p.data_home.join("applications/locate64-gui-url.desktop")
}

#[test]
fn registering_writes_a_desktop_file_for_the_scheme_in_the_profile() {
    let (_dir, profile) = sandbox();
    profile
        .register(Path::new("/opt/locate 64/locate64-gui"))
        .unwrap();

    let text = std::fs::read_to_string(desktop_file(&profile)).unwrap();
    assert!(
        text.contains("MimeType=x-scheme-handler/locate64;"),
        "{text}"
    );
    assert!(
        text.contains("Exec=\"/opt/locate 64/locate64-gui\" %u"),
        "{text}"
    );
    assert!(text.contains("NoDisplay=true"), "{text}");
    assert!(profile.is_registered());
}

#[test]
fn registering_makes_the_desktop_file_the_default_handler_of_the_scheme() {
    let (_dir, profile) = sandbox();
    profile
        .register(Path::new("/usr/bin/locate64-gui"))
        .unwrap();

    let list = std::fs::read_to_string(profile.config_home.join("mimeapps.list")).unwrap();
    assert!(
        list.contains("x-scheme-handler/locate64=locate64-gui-url.desktop"),
        "{list}"
    );
    // xdg-mime, where installed, agrees.
    let mut query = Command::new("xdg-mime");
    query.args(["query", "default", "x-scheme-handler/locate64"]);
    profile.apply_env(&mut query);
    if let Ok(out) = query.output() {
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "locate64-gui-url.desktop"
        );
    }
}

#[test]
fn registering_twice_keeps_one_entry_and_the_latest_program() {
    let (_dir, profile) = sandbox();
    profile.register(Path::new("/old/locate64-gui")).unwrap();
    profile.register(Path::new("/new/locate64-gui")).unwrap();

    let list = std::fs::read_to_string(profile.config_home.join("mimeapps.list")).unwrap();
    assert_eq!(
        list.matches("x-scheme-handler/locate64=").count(),
        1,
        "{list}"
    );
    let text = std::fs::read_to_string(desktop_file(&profile)).unwrap();
    assert!(
        text.contains("/new/locate64-gui") && !text.contains("/old/"),
        "{text}"
    );
}

#[test]
fn unregistering_removes_the_entry_and_leaves_other_defaults() {
    let (_dir, profile) = sandbox();
    std::fs::create_dir_all(&profile.config_home).unwrap();
    std::fs::write(
        profile.config_home.join("mimeapps.list"),
        "[Default Applications]\ntext/plain=editor.desktop\n",
    )
    .unwrap();
    profile
        .register(Path::new("/usr/bin/locate64-gui"))
        .unwrap();

    profile.unregister().unwrap();

    assert!(!desktop_file(&profile).exists());
    assert!(!profile.is_registered());
    let list = std::fs::read_to_string(profile.config_home.join("mimeapps.list")).unwrap();
    assert!(!list.contains("locate64"), "{list}");
    assert!(list.contains("text/plain=editor.desktop"), "{list}");
}

#[test]
fn unregistering_when_nothing_is_registered_succeeds() {
    let (_dir, profile) = sandbox();
    profile.unregister().unwrap();
    assert!(!profile.is_registered());
}

#[test]
fn another_programs_claim_on_the_scheme_is_not_removed() {
    let (_dir, profile) = sandbox();
    std::fs::create_dir_all(&profile.config_home).unwrap();
    std::fs::write(
        profile.config_home.join("mimeapps.list"),
        "[Default Applications]\nx-scheme-handler/locate64=other.desktop\n",
    )
    .unwrap();
    profile.unregister().unwrap();
    let list = std::fs::read_to_string(profile.config_home.join("mimeapps.list")).unwrap();
    assert!(
        list.contains("x-scheme-handler/locate64=other.desktop"),
        "{list}"
    );
}

#[test]
fn a_program_path_that_cannot_be_written_into_exec_is_refused() {
    let (_dir, profile) = sandbox();
    assert!(profile.register(Path::new("/bin/a\nb")).is_err());
    assert!(!desktop_file(&profile).exists());
}

#[test]
fn a_percent_sign_in_the_program_path_is_doubled_in_exec() {
    let (_dir, profile) = sandbox();
    profile
        .register(Path::new("/opt/100%/locate64-gui"))
        .unwrap();
    let text = std::fs::read_to_string(desktop_file(&profile)).unwrap();
    assert!(
        text.contains("Exec=\"/opt/100%%/locate64-gui\" %u"),
        "{text}"
    );
}

#[test]
fn the_xdg_mime_run_sees_only_the_sandbox() {
    let (dir, profile) = sandbox();
    let env: std::collections::HashMap<_, _> = profile
        .xdg_mime_env
        .iter()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.clone()))
        .collect();
    for var in [
        "XDG_CURRENT_DESKTOP",
        "KDE_FULL_SESSION",
        "KDE_SESSION_VERSION",
        "DESKTOP_SESSION",
    ] {
        assert_eq!(env.get(var), Some(&None), "{var} is cleared");
    }
    for var in ["HOME", "XDG_CACHE_HOME"] {
        let value = env[var].clone().unwrap();
        assert!(Path::new(&value).starts_with(dir.path()), "{var}={value:?}");
    }
}

#[test]
fn unregistering_removes_only_our_item_from_semicolon_lists_in_any_section() {
    let (_dir, profile) = sandbox();
    std::fs::create_dir_all(&profile.config_home).unwrap();
    std::fs::write(
        profile.config_home.join("mimeapps.list"),
        "[Added Associations]\n\
         x-scheme-handler/locate64=other.desktop;locate64-gui-url.desktop;\n\
         text/plain=a.desktop;\n\
         [Added Associations 2]\n\
         x-scheme-handler/locate64=locate64-gui-url.desktop;\n",
    )
    .unwrap();
    profile.unregister().unwrap();
    let list = std::fs::read_to_string(profile.config_home.join("mimeapps.list")).unwrap();
    assert!(
        list.contains("x-scheme-handler/locate64=other.desktop;\n"),
        "{list}"
    );
    assert!(!list.contains("locate64-gui-url"), "{list}");
    assert_eq!(
        list.matches("x-scheme-handler/locate64").count(),
        1,
        "{list}"
    );
    assert!(list.contains("text/plain=a.desktop;"), "{list}");
}
