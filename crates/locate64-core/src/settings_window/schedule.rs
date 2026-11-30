//! The Schedule section: the OS timer behind `locate64 schedule`.
//!
//! The model never touches the OS: it validates what was typed, emits
//! [`SettingsWindowCommand`]s and renders the answers. The schedule is not
//! part of the config document, so it acts at once and not on Apply.
//!
//! Which control sends what: the schedule controls (mode, time, interval and
//! their "Set" button) send `ScheduleSetRequested` with `Daily` or
//! `EveryHours`; the "Remove the timer" button and the "off" mode both send
//! `ScheduleSetRequested { request: Off }`, enabled by
//! [`ScheduleView::remove_enabled`]; opening the section sends
//! `ScheduleStatusRequested`.

use super::SettingsWindowCommand;
use crate::message::{Message, MessageArg};

/// A schedule the OS timer can run Updates on. The one type of the CLI and
/// the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ScheduleSetting {
    /// Every day at this time.
    Daily {
        /// Hour, 0 to 23.
        hour: u32,
        /// Minute, 0 to 59.
        minute: u32,
    },
    /// Every N hours (N divides 24).
    EveryHours(u32),
}

/// The intervals `--every` and the model accept.
pub const EVERY_HOURS_CHOICES: [u32; 8] = [1, 2, 3, 4, 6, 8, 12, 24];

/// Why a schedule text was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum ScheduleParseError {
    /// Not of the form `HH:MM` / `Nh` (or the numbers are out of range).
    BadFormat,
    /// A number of hours that does not divide 24.
    NotADivisorOf24,
}

impl std::fmt::Display for ScheduleSetting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Daily { hour, minute } => write!(f, "daily {hour:02}:{minute:02}"),
            Self::EveryHours(n) => write!(f, "every {n}h"),
        }
    }
}

impl ScheduleSetting {
    /// Reads back the [`Display`](std::fmt::Display) form (`daily 03:00`,
    /// `every 6h`), as `locate64 schedule status` prints it.
    pub fn from_display(text: &str) -> Option<ScheduleSetting> {
        let text = text.trim();
        if let Some(time) = text.strip_prefix("daily ") {
            parse_daily(time).ok()
        } else if let Some(hours) = text.strip_prefix("every ") {
            parse_every(hours).ok()
        } else {
            None
        }
    }
}

/// `HH:MM`, two digits each (surrounding blanks are ignored).
pub fn parse_daily(text: &str) -> Result<ScheduleSetting, ScheduleParseError> {
    let bad = ScheduleParseError::BadFormat;
    let (h, m) = text.trim().split_once(':').ok_or(bad)?;
    let digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(h) || !digits(m) {
        return Err(bad);
    }
    let (hour, minute) = (h.parse().map_err(|_| bad)?, m.parse().map_err(|_| bad)?);
    if hour > 23 || minute > 59 {
        return Err(bad);
    }
    Ok(ScheduleSetting::Daily { hour, minute })
}

/// `Nh` where N divides 24 (surrounding blanks are ignored).
pub fn parse_every(text: &str) -> Result<ScheduleSetting, ScheduleParseError> {
    let bad = ScheduleParseError::BadFormat;
    let n = text.trim().strip_suffix('h').ok_or(bad)?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad);
    }
    match n.parse::<u32>() {
        Ok(0) | Err(_) => Err(bad),
        Ok(n) if EVERY_HOURS_CHOICES.contains(&n) => Ok(ScheduleSetting::EveryHours(n)),
        Ok(_) => Err(ScheduleParseError::NotADivisorOf24),
    }
}

/// What the user typed into the schedule controls.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ScheduleRequest {
    /// No schedule: remove the OS timer.
    Off,
    /// Daily at `HH:MM`.
    Daily {
        /// The time as typed.
        time: String,
    },
    /// Every N hours.
    EveryHours {
        /// The interval as typed, the number, with or without a trailing `h` (`6`, `6h`).
        hours: String,
    },
}

/// What the OS timer reports when installed, as `locate64 schedule status`
/// prints it. The host maps the CLI's `-` (unknown) to `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ScheduleStatus {
    /// The installed schedule (parse the CLI's `daily 03:00` with
    /// [`ScheduleSetting::from_display`]); pre-fill the controls with it.
    pub schedule: Option<ScheduleSetting>,
    /// The timer's state, e.g. `enabled, active`.
    pub timer: Option<String>,
    /// When it last ran.
    pub last_run: Option<String>,
    /// When it runs next.
    pub next_run: Option<String>,
    /// The last line of the Update log; `None` for the CLI's `(no log yet)`
    /// and `(log is empty)`, which the UI shows as "no result yet".
    pub last_result: Option<String>,
}

/// Why `locate64 schedule` did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ScheduleFailure {
    /// What went wrong, for the message.
    pub problem: String,
}

/// What is known about the OS timer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum ScheduleState {
    /// Not asked yet, or the last query failed.
    #[default]
    Unknown,
    /// A query is running.
    Checking,
    /// There is no OS timer.
    NotInstalled,
    /// The OS timer is installed.
    Installed(ScheduleStatus),
}

/// The Schedule section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ScheduleView {
    /// Whether the host has an OS-timer backend.
    pub available: bool,
    /// Why the section is disabled.
    pub unavailable_reason: Option<Message>,
    /// The OS timer's state.
    pub state: ScheduleState,
    /// A register, unregister or query is running.
    pub busy: bool,
    /// What is wrong with the typed schedule, or why a command failed.
    pub error: Option<Message>,
    /// Whether a schedule can be set now.
    pub set_enabled: bool,
    /// Whether "Remove the timer" (`Off`) can be used now: not while busy
    /// and not when the timer is known to be missing.
    pub remove_enabled: bool,
}

/// What the host has been asked and not yet answered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Nothing,
    /// A `QuerySchedule`.
    Query,
    /// An `InstallSchedule` or `RemoveSchedule`.
    Change,
}

pub(super) struct ScheduleSection {
    backend: bool,
    state: ScheduleState,
    pending: Pending,
    error: Option<Message>,
}

impl ScheduleSection {
    pub(super) fn new(backend: bool) -> ScheduleSection {
        ScheduleSection {
            backend,
            state: ScheduleState::Unknown,
            pending: Pending::Nothing,
            error: None,
        }
    }

    fn busy(&self) -> bool {
        self.pending != Pending::Nothing
    }

    /// The user asked to set or remove the schedule.
    pub(super) fn set(&mut self, request: ScheduleRequest) -> Option<SettingsWindowCommand> {
        if !self.backend {
            return None;
        }
        self.set_checked(request)
    }

    /// The section opened: ask the host for the timer's status.
    pub(super) fn request_status(&mut self) -> Option<SettingsWindowCommand> {
        if !self.backend || self.busy() {
            return None;
        }
        Some(self.query())
    }

    /// The host answered a status query.
    pub(super) fn status_reported(
        &mut self,
        result: Result<Option<ScheduleStatus>, ScheduleFailure>,
    ) {
        // only the answer to our own query counts
        if !self.backend || self.pending != Pending::Query {
            return;
        }
        self.pending = Pending::Nothing;
        match result {
            Ok(None) => {
                self.state = ScheduleState::NotInstalled;
                self.error = None;
            }
            Ok(Some(status)) => {
                self.state = ScheduleState::Installed(status);
                self.error = None;
            }
            Err(f) => {
                self.state = ScheduleState::Unknown;
                self.error = Some(failure_message(&f));
            }
        }
    }

    /// The host answered an install or remove.
    pub(super) fn changed(
        &mut self,
        result: Result<(), ScheduleFailure>,
    ) -> Option<SettingsWindowCommand> {
        if !self.backend || self.pending != Pending::Change {
            return None;
        }
        match result {
            // stay busy until the fresh status is in
            Ok(()) => Some(self.query()),
            Err(f) => {
                self.pending = Pending::Nothing;
                self.error = Some(failure_message(&f));
                None
            }
        }
    }

    fn query(&mut self) -> SettingsWindowCommand {
        self.pending = Pending::Query;
        self.state = ScheduleState::Checking;
        self.error = None;
        SettingsWindowCommand::QuerySchedule
    }

    fn set_checked(&mut self, request: ScheduleRequest) -> Option<SettingsWindowCommand> {
        if self.busy() {
            return None;
        }
        let command = match request {
            ScheduleRequest::Off => {
                if self.state == ScheduleState::NotInstalled {
                    return None;
                }
                SettingsWindowCommand::RemoveSchedule
            }
            ScheduleRequest::Daily { time } => match parse_daily(&time) {
                Ok(schedule) => SettingsWindowCommand::InstallSchedule { schedule },
                Err(_) => {
                    self.error = Some(Message::plain("settings-schedule-error-invalid-time"));
                    return None;
                }
            },
            ScheduleRequest::EveryHours { hours } => {
                let hours = hours.trim();
                let hours = hours.strip_suffix(['h', 'H']).unwrap_or(hours);
                match parse_every(&format!("{hours}h")) {
                    Ok(schedule) => SettingsWindowCommand::InstallSchedule { schedule },
                    Err(ScheduleParseError::NotADivisorOf24) => {
                        self.error = Some(Message {
                            id: "settings-schedule-error-interval-not-divisor",
                            args: vec![(
                                "allowed",
                                MessageArg::List(
                                    EVERY_HOURS_CHOICES.iter().map(u32::to_string).collect(),
                                ),
                            )],
                        });
                        return None;
                    }
                    Err(ScheduleParseError::BadFormat) => {
                        self.error =
                            Some(Message::plain("settings-schedule-error-invalid-interval"));
                        return None;
                    }
                }
            }
        };
        self.error = None;
        self.pending = Pending::Change;
        Some(command)
    }

    pub(super) fn view(&self) -> ScheduleView {
        let idle = self.backend && !self.busy();
        ScheduleView {
            available: self.backend,
            unavailable_reason: (!self.backend)
                .then_some(Message::plain("settings-schedule-unavailable")),
            state: self.state.clone(),
            busy: self.busy(),
            error: self.error.clone(),
            set_enabled: idle,
            remove_enabled: idle && self.state != ScheduleState::NotInstalled,
        }
    }
}

fn failure_message(f: &ScheduleFailure) -> Message {
    Message {
        id: "settings-schedule-error-failed",
        args: vec![("problem", MessageArg::Text(f.problem.clone()))],
    }
}
