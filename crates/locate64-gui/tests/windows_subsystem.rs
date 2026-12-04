//! The Windows GUI is built for the Windows subsystem, so starting it from the
//! Start menu or a `locate64://` link opens no console window
//! (desktop-integration/12).

/// The Subsystem field of the PE optional header: 2 is Windows GUI, 3 console.
#[cfg(windows)]
fn subsystem_of(exe: &str) -> u16 {
    let bytes = std::fs::read(exe).expect("read the GUI executable");
    let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&bytes[pe..pe + 4], b"PE\0\0");
    // 4 bytes signature + 20 bytes COFF header, then the optional header, whose
    // Subsystem field sits 68 bytes in (the same for PE32 and PE32+).
    let at = pe + 24 + 68;
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

#[cfg(windows)]
#[test]
fn the_gui_executable_is_a_windows_subsystem_program() {
    assert_eq!(subsystem_of(env!("CARGO_BIN_EXE_locate64-gui")), 2);
}

/// A Windows-subsystem program still reaches a redirected stdout (what the
/// installer and scripts read): `--help` prints, opens no window, and exits 0.
#[cfg(windows)]
#[test]
fn help_reaches_a_piped_stdout() {
    use std::process::{Command, Stdio};
    let output = Command::new(env!("CARGO_BIN_EXE_locate64-gui"))
        .arg("--help")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run the GUI executable");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("--register-protocol"), "{text}");
}
