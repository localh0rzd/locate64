//! The first-run offer of a GUI that has no installer: register the
//! `locate64://` scheme and a nightly Update schedule. This is the decision
//! only; the host asks the user, runs the commands and remembers the answer.

use crate::settings_window::ScheduleSetting;

/// What the host knows about the profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstRunState {
    /// The user already answered the offer (either way).
    pub answered: bool,
    /// This program is the registered `locate64://` handler.
    pub protocol_registered: bool,
    /// An Update timer is installed.
    pub schedule_installed: bool,
}

/// The items worth asking about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstRunOffer {
    pub protocol: bool,
    pub schedule: bool,
}

/// What the user agreed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Consent {
    pub protocol: bool,
    pub schedule: bool,
}

/// A change the host makes, only after consent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstRunCommand {
    /// `locate64-gui --register-protocol`.
    RegisterProtocol,
    /// `locate64 schedule install ...`.
    InstallSchedule(ScheduleSetting),
}

/// The nightly Update the offer proposes.
pub const OFFERED_SCHEDULE: ScheduleSetting = ScheduleSetting::Daily { hour: 3, minute: 0 };

/// What to ask, or `None` when there is nothing to ask.
pub fn offer(state: &FirstRunState) -> Option<FirstRunOffer> {
    if state.answered {
        return None;
    }
    let offer = FirstRunOffer {
        protocol: !state.protocol_registered,
        schedule: !state.schedule_installed,
    };
    (offer.protocol || offer.schedule).then_some(offer)
}

/// The commands for `consent`: only items that were offered and agreed to.
pub fn commands(offer: &FirstRunOffer, consent: Consent) -> Vec<FirstRunCommand> {
    let mut out = Vec::new();
    if offer.protocol && consent.protocol {
        out.push(FirstRunCommand::RegisterProtocol);
    }
    if offer.schedule && consent.schedule {
        out.push(FirstRunCommand::InstallSchedule(OFFERED_SCHEDULE));
    }
    out
}
