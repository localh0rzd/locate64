//! `locate64://` registration in the Windows registry, in a key of the test's
//! own under HKCU (never `Software\Classes`).
#![cfg(windows)]

use locate64_gui::protocol::windows_registry::{
    is_registered, read_value, register, remove_sandbox, unregister,
};
use std::path::Path;

/// A sandbox key that is removed when the test ends.
struct Sandbox(String);

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let base = format!(r"Software\locate64-test-{}-{name}", std::process::id());
        remove_sandbox(&base);
        Sandbox(base)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        remove_sandbox(&self.0);
    }
}

#[test]
fn registering_makes_the_program_the_handler_and_unregistering_removes_it() {
    let s = Sandbox::new("roundtrip");
    let exe = Path::new(r"C:\Program Files\locate64\locate64-gui.exe");
    assert!(!is_registered(&s.0, exe));
    register(&s.0, exe).unwrap();
    assert!(is_registered(&s.0, exe));
    assert!(!is_registered(
        &s.0,
        Path::new(r"C:\other\locate64-gui.exe")
    ));
    unregister(&s.0).unwrap();
    assert!(!is_registered(&s.0, exe));
}

#[test]
fn the_class_key_has_the_layout_windows_expects_of_a_url_protocol() {
    let s = Sandbox::new("layout");
    let exe = Path::new(r"C:\Program Files\locate64\locate64-gui.exe");
    register(&s.0, exe).unwrap();
    let class = format!(r"{}\locate64", s.0);
    assert_eq!(
        read_value(&class, None).as_deref(),
        Some("URL:locate64 Protocol")
    );
    assert_eq!(
        read_value(&class, Some("URL Protocol")).as_deref(),
        Some("")
    );
    assert_eq!(
        read_value(&format!(r"{class}\shell\open\command"), None).as_deref(),
        Some(r#""C:\Program Files\locate64\locate64-gui.exe" "%1""#)
    );
}

#[test]
fn registering_again_replaces_the_earlier_program() {
    let s = Sandbox::new("replace");
    let old = Path::new(r"C:\old\locate64-gui.exe");
    let new = Path::new(r"C:\new\locate64-gui.exe");
    register(&s.0, old).unwrap();
    register(&s.0, new).unwrap();
    assert!(is_registered(&s.0, new));
    assert!(!is_registered(&s.0, old));
}

#[test]
fn unregistering_when_nothing_is_registered_succeeds() {
    let s = Sandbox::new("none");
    unregister(&s.0).unwrap();
}

#[test]
fn a_program_path_with_a_quote_is_refused() {
    let s = Sandbox::new("quote");
    assert!(register(&s.0, Path::new("C:/a\"b/gui.exe")).is_err());
}
