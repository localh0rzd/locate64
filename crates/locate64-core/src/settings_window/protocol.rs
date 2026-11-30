//! The `locate64://` link handler registration (desktop-integration/09): the
//! host registers or unregisters it for the current user and reports the
//! result. Shown only where the host can do it (`Platform::protocol_registration`).
//!
//! Which control sends what: the toggle sends `ProtocolRegistrationRequested`;
//! the host answers the opening check (`CheckProtocolRegistration`) and each
//! change (`SetProtocolRegistration`) with `ProtocolRegistrationReported`.

use super::SettingsWindowCommand;
use crate::message::Message;

/// The link handler part of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ProtocolView {
    /// Whether this program is the registered handler; `None` until known.
    pub registered: Option<bool>,
    /// A check or change is running.
    pub busy: bool,
    /// The last change did not work (`settings-protocol-error-failed`).
    pub error: Option<Message>,
    /// Whether the toggle can be used now.
    pub toggle_enabled: bool,
}

#[derive(Default)]
pub(super) struct ProtocolSection {
    available: bool,
    registered: Option<bool>,
    busy: bool,
    failed: bool,
}

impl ProtocolSection {
    /// The section, and the check it starts with.
    pub(super) fn new(available: bool) -> (ProtocolSection, Option<SettingsWindowCommand>) {
        let section = ProtocolSection {
            available,
            busy: available,
            ..ProtocolSection::default()
        };
        (
            section,
            available.then_some(SettingsWindowCommand::CheckProtocolRegistration),
        )
    }

    pub(super) fn requested(&mut self, register: bool) -> Option<SettingsWindowCommand> {
        if !self.available || self.busy {
            return None;
        }
        self.busy = true;
        self.failed = false;
        Some(SettingsWindowCommand::SetProtocolRegistration { register })
    }

    pub(super) fn reported(&mut self, registered: bool, failed: bool) {
        if !self.available {
            return;
        }
        self.registered = Some(registered);
        self.busy = false;
        self.failed = failed;
    }

    pub(super) fn view(&self) -> Option<ProtocolView> {
        self.available.then(|| ProtocolView {
            registered: self.registered,
            busy: self.busy,
            error: self
                .failed
                .then(|| Message::plain("settings-protocol-error-failed")),
            toggle_enabled: !self.busy && self.registered.is_some(),
        })
    }
}
