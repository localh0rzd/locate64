//! The first-run offer of a GUI that has no installer (Linux): what to ask,
//! and which commands consent leads to.

use locate64_core::first_run::{Consent, FirstRunCommand, FirstRunState, commands, offer};
use locate64_core::settings_window::ScheduleSetting;

const NOTHING_DONE: FirstRunState = FirstRunState {
    answered: false,
    protocol_registered: false,
    schedule_installed: false,
};

#[test]
fn a_fresh_profile_is_offered_both() {
    let o = offer(&NOTHING_DONE).unwrap();
    assert!(o.protocol && o.schedule);
}

#[test]
fn nothing_is_offered_once_the_user_has_answered() {
    let state = FirstRunState {
        answered: true,
        ..NOTHING_DONE
    };
    assert_eq!(offer(&state), None);
}

#[test]
fn only_what_is_missing_is_offered() {
    let state = FirstRunState {
        protocol_registered: true,
        ..NOTHING_DONE
    };
    let o = offer(&state).unwrap();
    assert!(!o.protocol && o.schedule);

    let state = FirstRunState {
        schedule_installed: true,
        ..NOTHING_DONE
    };
    let o = offer(&state).unwrap();
    assert!(o.protocol && !o.schedule);
}

#[test]
fn nothing_is_offered_when_everything_is_set_up() {
    let state = FirstRunState {
        answered: false,
        protocol_registered: true,
        schedule_installed: true,
    };
    assert_eq!(offer(&state), None);
}

#[test]
fn declining_emits_no_command() {
    let o = offer(&NOTHING_DONE).unwrap();
    let declined = Consent {
        protocol: false,
        schedule: false,
    };
    assert_eq!(commands(&o, declined), []);
}

#[test]
fn consent_emits_exactly_the_consented_commands() {
    let o = offer(&NOTHING_DONE).unwrap();
    let both = commands(
        &o,
        Consent {
            protocol: true,
            schedule: true,
        },
    );
    assert_eq!(
        both,
        [
            FirstRunCommand::RegisterProtocol,
            FirstRunCommand::InstallSchedule(ScheduleSetting::Daily { hour: 3, minute: 0 }),
        ]
    );
    let only_schedule = commands(
        &o,
        Consent {
            protocol: false,
            schedule: true,
        },
    );
    assert_eq!(
        only_schedule,
        [FirstRunCommand::InstallSchedule(ScheduleSetting::Daily {
            hour: 3,
            minute: 0
        })]
    );
}

#[test]
fn consent_to_something_not_offered_emits_nothing() {
    let state = FirstRunState {
        protocol_registered: true,
        ..NOTHING_DONE
    };
    let o = offer(&state).unwrap();
    let c = Consent {
        protocol: true,
        schedule: false,
    };
    assert_eq!(commands(&o, c), []);
}
