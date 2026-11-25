//! The Settings model's protocol commands, run over a fake platform.

use locate64_core::settings_window::{SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev};
use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::protocol::answer_settings_command;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Fake {
    registered: Cell<bool>,
    fail: bool,
    exe: RefCell<Option<PathBuf>>,
}

impl DesktopPlatform for Fake {
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn register_protocol(&self, exe: &Path) -> Result<(), PlatformError> {
        if self.fail {
            return Err(PlatformError::Failed);
        }
        *self.exe.borrow_mut() = Some(exe.to_path_buf());
        self.registered.set(true);
        Ok(())
    }
    fn unregister_protocol(&self) -> Result<(), PlatformError> {
        if self.fail {
            return Err(PlatformError::Failed);
        }
        self.registered.set(false);
        Ok(())
    }
    fn protocol_registered(&self) -> bool {
        self.registered.get()
    }
}

#[test]
fn a_check_reports_the_platforms_state() {
    let fake = Fake::default();
    fake.registered.set(true);
    assert_eq!(
        answer_settings_command(&fake, Path::new("/x/gui"), &Cmd::CheckProtocolRegistration),
        Some(Ev::ProtocolRegistrationReported {
            registered: true,
            failed: false
        })
    );
}

#[test]
fn registering_passes_this_program_and_reports_the_new_state() {
    let fake = Fake::default();
    let answer = answer_settings_command(
        &fake,
        Path::new("/x/gui"),
        &Cmd::SetProtocolRegistration { register: true },
    );
    assert_eq!(
        answer,
        Some(Ev::ProtocolRegistrationReported {
            registered: true,
            failed: false
        })
    );
    assert_eq!(fake.exe.borrow().as_deref(), Some(Path::new("/x/gui")));
}

#[test]
fn unregistering_reports_the_new_state() {
    let fake = Fake::default();
    fake.registered.set(true);
    let answer = answer_settings_command(
        &fake,
        Path::new("/x/gui"),
        &Cmd::SetProtocolRegistration { register: false },
    );
    assert_eq!(
        answer,
        Some(Ev::ProtocolRegistrationReported {
            registered: false,
            failed: false
        })
    );
}

#[test]
fn a_failed_change_reports_the_unchanged_state_as_failed() {
    let fake = Fake {
        fail: true,
        ..Fake::default()
    };
    let answer = answer_settings_command(
        &fake,
        Path::new("/x/gui"),
        &Cmd::SetProtocolRegistration { register: true },
    );
    assert_eq!(
        answer,
        Some(Ev::ProtocolRegistrationReported {
            registered: false,
            failed: true
        })
    );
}

#[test]
fn other_commands_are_not_answered() {
    assert_eq!(
        answer_settings_command(&Fake::default(), Path::new("/x"), &Cmd::ClearHistory),
        None
    );
}
