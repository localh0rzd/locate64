//! The Schedule section: the OS timer behind `locate64 schedule`.
//!
//! The model never touches the OS: it validates what was typed, emits
//! [`SettingsWindowCommand`]s and renders the answers. The schedule is not
//! part of the config document, so it acts at once.
//!
//! Which control sends what: the time or hour field sends
//! `ScheduleTextEdited` on every keystroke and `ScheduleSetRequested` with
//! `Daily` or `EveryHours` when it is committed (Return or focus lost); the
//! mode chooser sends `ScheduleModeChosen`, which sets nothing yet but is
//! pending like typed text, with a text that fits the mode; "Remove the
//! timer" sends `ScheduleSetRequested { request: Off }`, enabled by
//! [`ScheduleView::remove_enabled`]; opening the section sends
//! `ScheduleStatusRequested`.
//!
//! A commit acts only on text typed since it was last committed, so leaving
//! the field unchanged does nothing; for Return the host sends
//! `ScheduleTextEdited` first, so that it acts whatever was there before. The
//! footer's Save also retries what failed. A commit while the host is busy is
//! sent after its answer.

use super::SettingsWindowCommand;
use super::field_commit::{Answered, FieldCommit};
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

/// What a mode proposes when there is no text for it.
const DEFAULT_TIME: &str = "03:00";
const DEFAULT_HOURS: &str = "6";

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
    /// The mode and text that are typed or on their way: the field shows them
    /// instead of the installed schedule.
    pub typed: Option<ScheduleRequest>,
    /// Whether "Remove the timer" (`Off`) can be used now: not when the timer
    /// is known to be missing.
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
    field: FieldCommit<ScheduleRequest>,
    /// The installed schedule, `Some(None)` for none; `None` when not known.
    installed: Option<Option<ScheduleSetting>>,
}

/// The schedule `request` asks for, `None` for no timer, or what is wrong.
fn setting_of(request: &ScheduleRequest) -> Result<Option<ScheduleSetting>, Message> {
    match request {
        ScheduleRequest::Off => Ok(None),
        ScheduleRequest::Daily { time } => parse_daily(time)
            .map(Some)
            .map_err(|_| Message::plain("settings-schedule-error-invalid-time")),
        ScheduleRequest::EveryHours { hours } => {
            let hours = hours.trim();
            let hours = hours.strip_suffix(['h', 'H']).unwrap_or(hours);
            parse_every(&format!("{hours}h"))
                .map(Some)
                .map_err(|e| match e {
                    ScheduleParseError::NotADivisorOf24 => Message {
                        id: "settings-schedule-error-interval-not-divisor",
                        args: vec![(
                            "allowed",
                            MessageArg::List(
                                EVERY_HOURS_CHOICES.iter().map(u32::to_string).collect(),
                            ),
                        )],
                    },
                    ScheduleParseError::BadFormat => {
                        Message::plain("settings-schedule-error-invalid-interval")
                    }
                })
        }
    }
}

fn blank(request: &ScheduleRequest) -> bool {
    match request {
        ScheduleRequest::Off => false,
        ScheduleRequest::Daily { time } => time.trim().is_empty(),
        ScheduleRequest::EveryHours { hours } => hours.trim().is_empty(),
    }
}

impl ScheduleSection {
    pub(super) fn new(backend: bool) -> ScheduleSection {
        ScheduleSection {
            backend,
            state: ScheduleState::Unknown,
            pending: Pending::Nothing,
            error: None,
            field: FieldCommit::default(),
            installed: None,
        }
    }

    fn busy(&self) -> bool {
        self.pending != Pending::Nothing
    }

    /// What the timer has, or is about to have; `None` when not known.
    fn target(&self) -> Option<Option<ScheduleSetting>> {
        match self.field.on_the_way() {
            Some(r) => setting_of(r).ok(),
            None => self.installed,
        }
    }

    /// Whether `request` differs from what the timer has, or is about to have.
    fn differs(&self, request: &ScheduleRequest) -> bool {
        let target = self.target();
        // an emptied field with no timer asks for what there is
        if blank(request) && target == Some(None) {
            return false;
        }
        match setting_of(request) {
            Ok(s) => target != Some(s),
            Err(_) => true,
        }
    }

    /// The field holds text that is not set.
    pub(super) fn is_pending(&self) -> bool {
        self.field.typed().is_some_and(|r| self.differs(r))
    }

    /// A change of the timer is under way or waiting to be.
    pub(super) fn changing(&self) -> bool {
        self.field.on_the_way().is_some()
    }

    /// The field holds text that was not committed.
    pub(super) fn is_typed(&self) -> bool {
        self.field.typed().is_some()
    }

    /// A change is committed and not yet asked of the host.
    pub(super) fn has_queued(&self) -> bool {
        self.field.queued().is_some()
    }

    pub(super) fn drop_queued(&mut self) {
        self.field.take_queued();
    }

    /// The field was typed in.
    pub(super) fn edited(&mut self, request: ScheduleRequest) {
        if self.backend && request != ScheduleRequest::Off {
            self.field.edit(request);
        }
    }

    /// The mode was chosen: the field now holds a text of that mode, to be
    /// committed, and what was said about the old one goes.
    pub(super) fn mode_chosen(&mut self, request: ScheduleRequest) {
        if !self.backend || request == ScheduleRequest::Off {
            return;
        }
        self.error = None;
        // the mode it had: nothing was changed
        if self.field.typed() == Some(&request) {
            return;
        }
        let request = if setting_of(&request).is_ok() {
            request
        } else {
            self.proposed(&request)
        };
        self.field.edit(request);
    }

    /// The text to go on with in the mode of `chosen`, whose own does not fit
    /// it: that of the timer, or a usual one. With no timer the first mode is
    /// as empty as it was shown at first.
    fn proposed(&self, chosen: &ScheduleRequest) -> ScheduleRequest {
        let target = self.target();
        match chosen {
            ScheduleRequest::Daily { .. } => ScheduleRequest::Daily {
                time: match target {
                    Some(Some(ScheduleSetting::Daily { hour, minute })) => {
                        format!("{hour:02}:{minute:02}")
                    }
                    Some(None) => String::new(),
                    _ => DEFAULT_TIME.into(),
                },
            },
            ScheduleRequest::EveryHours { .. } => ScheduleRequest::EveryHours {
                hours: match target {
                    Some(Some(ScheduleSetting::EveryHours(n))) => n.to_string(),
                    _ => DEFAULT_HOURS.into(),
                },
            },
            ScheduleRequest::Off => ScheduleRequest::Off,
        }
    }

    /// The field was committed, or (`Off`) the timer is to be removed.
    pub(super) fn set(&mut self, request: ScheduleRequest) -> Option<SettingsWindowCommand> {
        if !self.backend || (request != ScheduleRequest::Off && !self.field.needs_commit(&request))
        {
            return None;
        }
        self.commit(request)
    }

    /// The footer's Save: commits the typed text, again if it failed.
    pub(super) fn save(&mut self) -> Option<SettingsWindowCommand> {
        let request = self.field.typed()?.clone();
        self.commit(request)
    }

    /// Drops the typed text.
    pub(super) fn discard(&mut self) {
        self.field.drop_typed();
        self.error = None;
    }

    fn commit(&mut self, request: ScheduleRequest) -> Option<SettingsWindowCommand> {
        if request == ScheduleRequest::Off {
            if self.installed == Some(None) && !self.changing() {
                return None;
            }
        } else if !self.differs(&request) {
            self.discard();
            return None;
        }
        if let Err(error) = setting_of(&request) {
            self.error = Some(error);
            self.field.refuse(request);
            return None;
        }
        self.field.drop_typed();
        self.error = None;
        if self.busy() {
            self.field.queue(request);
            None
        } else {
            self.send(request)
        }
    }

    /// Asks the host for a valid request.
    fn send(&mut self, request: ScheduleRequest) -> Option<SettingsWindowCommand> {
        let command = match setting_of(&request).ok()? {
            Some(schedule) => SettingsWindowCommand::InstallSchedule { schedule },
            None => SettingsWindowCommand::RemoveSchedule,
        };
        self.error = None;
        self.pending = Pending::Change;
        self.field.start(request);
        Some(command)
    }

    /// Sends what was queued, unless the timer has it by now.
    fn send_queued(&mut self) -> Option<SettingsWindowCommand> {
        let request = self.field.take_queued()?;
        if !self.differs(&request) {
            return None;
        }
        self.send(request)
    }

    /// Whether the typed text was committed and is not a schedule: its error
    /// stays.
    fn typed_is_refused(&self) -> bool {
        self.field
            .typed()
            .is_some_and(|r| !self.field.needs_commit(r) && setting_of(r).is_err())
    }

    /// The section opened: ask the host for the timer's status.
    pub(super) fn request_status(&mut self) -> Option<SettingsWindowCommand> {
        if !self.backend || self.busy() {
            return None;
        }
        self.state = ScheduleState::Checking;
        if !self.typed_is_refused() {
            self.error = None;
        }
        Some(self.query())
    }

    /// The host answered a status query.
    pub(super) fn status_reported(
        &mut self,
        result: Result<Option<ScheduleStatus>, ScheduleFailure>,
    ) -> Option<SettingsWindowCommand> {
        // only the answer to our own query counts
        if !self.backend || self.pending != Pending::Query {
            return None;
        }
        self.pending = Pending::Nothing;
        let refused = self.typed_is_refused();
        match result {
            Ok(status) => {
                self.installed = match &status {
                    None => Some(None),
                    Some(s) => s.schedule.map(Some),
                };
                self.state = match status {
                    None => ScheduleState::NotInstalled,
                    Some(status) => ScheduleState::Installed(status),
                };
                if let Some(installed) = self.installed {
                    self.field
                        .settle(|typed| setting_of(typed) == Ok(installed));
                }
                if !refused {
                    self.error = None;
                }
            }
            Err(f) => {
                self.installed = None;
                self.state = ScheduleState::Unknown;
                if !refused {
                    self.error = Some(failure_message(&f));
                }
            }
        }
        self.send_queued()
    }

    /// The host answered an install or remove; the flag says that it failed
    /// and nothing replaces what failed.
    pub(super) fn changed(
        &mut self,
        result: Result<(), ScheduleFailure>,
    ) -> (Option<SettingsWindowCommand>, bool) {
        if !self.backend || self.pending != Pending::Change {
            return (None, false);
        }
        let Some(sent) = self.field.sent().cloned() else {
            return (None, false);
        };
        let Some(answered) = self.field.answered(result.is_ok()) else {
            return (None, false);
        };
        self.pending = Pending::Nothing;
        if result.is_ok() {
            self.installed = setting_of(&sent).ok();
        }
        // a later commit replaces this change, also when the timer has it
        let replaced = matches!(answered, Answered::Next(_));
        let next = match answered {
            Answered::Next(request) if self.differs(&request) => self.send(request),
            _ => None,
        };
        match result {
            // stay busy until the fresh status is in; the last one stays shown
            Ok(()) => (next.or_else(|| Some(self.query())), false),
            Err(f) => {
                let failed = !replaced;
                if failed {
                    if sent != ScheduleRequest::Off {
                        self.field.restore(sent);
                    }
                    // that of a text that is not a schedule says more
                    if !self.typed_is_refused() {
                        self.error = Some(failure_message(&f));
                    }
                }
                (next, failed)
            }
        }
    }

    fn query(&mut self) -> SettingsWindowCommand {
        self.pending = Pending::Query;
        SettingsWindowCommand::QuerySchedule
    }

    pub(super) fn view(&self) -> ScheduleView {
        ScheduleView {
            available: self.backend,
            unavailable_reason: (!self.backend)
                .then_some(Message::plain("settings-schedule-unavailable")),
            state: self.state.clone(),
            busy: self.busy(),
            error: self.error.clone(),
            typed: self
                .field
                .shown()
                .filter(|r| **r != ScheduleRequest::Off)
                .cloned(),
            remove_enabled: self.backend && self.installed != Some(None),
        }
    }
}

fn failure_message(f: &ScheduleFailure) -> Message {
    Message {
        id: "settings-schedule-error-failed",
        args: vec![("problem", MessageArg::Text(f.problem.clone()))],
    }
}
