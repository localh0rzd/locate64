//! `locate64://` registration in the settings model: the host registers or
//! unregisters the protocol handler and reports what it found.

use locate64_core::settings_window::{
    Platform, SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};

fn window(available: bool) -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            protocol_registration: available,
            ..Platform::default()
        },
    )
    .unwrap()
}

#[test]
fn a_host_without_registration_shows_no_section() {
    let mut w = window(false);
    assert!(w.view().protocol.is_none());
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_model_asks_whether_the_protocol_is_registered_and_shows_the_answer() {
    let mut w = window(true);
    assert_eq!(w.drain_commands(), [Cmd::CheckProtocolRegistration]);
    let v = w.view().protocol.unwrap();
    assert_eq!(v.registered, None);
    assert!(!v.toggle_enabled);

    w.send(Ev::ProtocolRegistrationReported {
        registered: true,
        failed: false,
    });
    let v = w.view().protocol.unwrap();
    assert_eq!(v.registered, Some(true));
    assert!(v.toggle_enabled && !v.busy && v.error.is_none());
}

#[test]
fn registering_emits_the_command_and_waits_for_the_answer() {
    let mut w = window(true);
    w.drain_commands();
    w.send(Ev::ProtocolRegistrationReported {
        registered: false,
        failed: false,
    });

    w.send(Ev::ProtocolRegistrationRequested { register: true });
    assert_eq!(
        w.drain_commands(),
        [Cmd::SetProtocolRegistration { register: true }]
    );
    let v = w.view().protocol.unwrap();
    assert!(v.busy && !v.toggle_enabled);

    // No second request while one runs.
    w.send(Ev::ProtocolRegistrationRequested { register: false });
    assert!(w.drain_commands().is_empty());

    w.send(Ev::ProtocolRegistrationReported {
        registered: true,
        failed: false,
    });
    let v = w.view().protocol.unwrap();
    assert_eq!(v.registered, Some(true));
    assert!(!v.busy);
}

#[test]
fn unregistering_emits_the_command() {
    let mut w = window(true);
    w.drain_commands();
    w.send(Ev::ProtocolRegistrationReported {
        registered: true,
        failed: false,
    });
    w.send(Ev::ProtocolRegistrationRequested { register: false });
    assert_eq!(
        w.drain_commands(),
        [Cmd::SetProtocolRegistration { register: false }]
    );
}

#[test]
fn a_failed_change_keeps_the_old_state_and_says_so_until_the_next_try() {
    let mut w = window(true);
    w.drain_commands();
    w.send(Ev::ProtocolRegistrationReported {
        registered: false,
        failed: false,
    });
    w.send(Ev::ProtocolRegistrationRequested { register: true });
    w.drain_commands();

    w.send(Ev::ProtocolRegistrationReported {
        registered: false,
        failed: true,
    });
    let v = w.view().protocol.unwrap();
    assert_eq!(v.registered, Some(false));
    assert_eq!(v.error.unwrap().id, "settings-protocol-error-failed");
    assert!(v.toggle_enabled && !v.busy);

    w.send(Ev::ProtocolRegistrationRequested { register: true });
    assert!(w.view().protocol.unwrap().error.is_none());
}

#[test]
fn requests_are_ignored_where_the_host_has_no_registration() {
    let mut w = window(false);
    w.send(Ev::ProtocolRegistrationRequested { register: true });
    assert!(w.drain_commands().is_empty());
}
