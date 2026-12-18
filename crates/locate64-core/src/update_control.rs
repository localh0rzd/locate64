//! The shared Update-progress view model of one Database: what the sidebar
//! row and the Settings Databases section show and which controls they
//! offer (ADR-0002: no behaviour in the UI). Time comes in with the events
//! (the event clock), so the model never reads a clock itself.

use crate::message::{Message, MessageArg};
use crate::update_progress::{UpdatePhase, UpdateProgress};
use std::time::{Duration, SystemTime};

/// An Update running longer than this needs a confirmation to stop.
const CONFIRM_STOP_AFTER: Duration = Duration::from_secs(60);
/// A hand-started Update that ran longer than this notifies on success or cancel.
const NOTIFY_AFTER: Duration = Duration::from_secs(30);
/// The percent never claims the scan is done before it is.
const MAX_PERCENT: u64 = 99;

/// What the user of this client may do with a Database's Updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAccess {
    /// A local Database: anyone using the GUI may start and stop.
    Local,
    /// A Server Database, seen by its Admin: controls and full progress.
    ServerAdmin,
    /// A Server Database, seen by any other User: the phase only.
    ServerUser,
}

/// How an Update ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UpdateOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

/// One labelled line of the detailed Update progress.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct UpdateField {
    /// The field's name.
    pub label: Message,
    /// Its value.
    pub value: Message,
}

/// A snapshot of a running Update with what the model needs to read it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProgressReport {
    /// The snapshot.
    pub progress: UpdateProgress,
    /// Entries of the Index before this Update, if there was one.
    pub previous_entries: Option<u64>,
    /// Now, by the event clock.
    #[serde(with = "crate::update_progress::unix_secs")]
    pub now: SystemTime,
}

/// What a sidebar row shows and offers.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct UpdateRowView {
    /// The compact line; none while idle.
    pub line: Option<Message>,
    /// "Update now" is offered.
    pub can_start: bool,
    /// "Stop" is offered.
    pub can_stop: bool,
    /// Stop must be confirmed first.
    pub stop_needs_confirmation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    Idle,
    Queued,
    Running(Box<Running>),
    /// Only the phase, or only that it runs, is known (a Server Database
    /// seen through polls, or by a non-Admin).
    PhaseOnly(Option<UpdatePhase>),
    Stopping,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Running {
    progress: UpdateProgress,
    previous_entries: Option<u64>,
    /// The event clock at this snapshot.
    now: SystemTime,
}

#[derive(Clone, Copy)]
struct Estimate {
    percent: u64,
    time_left: Option<Duration>,
}

impl Running {
    fn elapsed(&self) -> Duration {
        self.now
            .duration_since(self.progress.started)
            .unwrap_or_default()
    }

    /// Entries against the previous Index, only while scanning.
    fn estimate(&self) -> Option<Estimate> {
        let previous = self.previous_entries.filter(|&p| p > 0)?;
        if self.progress.phase != UpdatePhase::Scanning {
            return None;
        }
        let done = self.progress.files + self.progress.folders;
        let percent = (u128::from(done) * 100 / u128::from(previous)).min(u128::from(MAX_PERCENT));
        let elapsed = self.elapsed();
        let time_left = (done > 0 && done < previous && !elapsed.is_zero()).then(|| {
            let total = elapsed.as_secs_f64() * previous as f64 / done as f64;
            Duration::from_secs_f64((total - elapsed.as_secs_f64()).max(0.0))
        });
        Some(Estimate {
            percent: percent as u64,
            time_left,
        })
    }
}

/// The Update progress of one Database and what may be done with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateControl {
    access: UpdateAccess,
    stage: Stage,
    /// The current Update was started by hand from this client.
    by_hand: bool,
    /// When the current Update started: as its snapshots said, or when it
    /// was first seen running.
    started: Option<SystemTime>,
    /// The latest event clock seen.
    clock: Option<SystemTime>,
}

impl UpdateControl {
    /// An idle Database.
    pub fn new(access: UpdateAccess) -> UpdateControl {
        UpdateControl {
            access,
            stage: Stage::Idle,
            by_hand: false,
            started: None,
            clock: None,
        }
    }

    /// An Update is queued, running or stopping.
    pub fn is_active(&self) -> bool {
        self.stage != Stage::Idle
    }

    /// Changes what the user may do (the Admin signed in or out).
    pub fn set_access(&mut self, access: UpdateAccess) {
        self.access = access;
    }

    fn controls(&self) -> bool {
        self.access != UpdateAccess::ServerUser
    }

    /// "Update now" is offered.
    pub fn can_start(&self) -> bool {
        self.controls() && self.stage == Stage::Idle
    }

    /// "Stop" is offered: for a queued or running Update.
    pub fn can_stop(&self) -> bool {
        self.controls()
            && matches!(
                self.stage,
                Stage::Queued | Stage::Running(_) | Stage::PhaseOnly(_)
            )
    }

    /// Stopping must be confirmed: the Update has run for over a minute.
    pub fn stop_needs_confirmation(&self) -> bool {
        match &self.stage {
            Stage::Running(r) if self.controls() => r.elapsed() > CONFIRM_STOP_AFTER,
            Stage::PhaseOnly(_) if self.controls() => {
                let (Some(start), Some(now)) = (self.started, self.clock) else {
                    return false;
                };
                now.duration_since(start).unwrap_or_default() > CONFIRM_STOP_AFTER
            }
            _ => false,
        }
    }

    /// The user asked for an Update. True if the host must start it; the row
    /// shows "Queued" until its first snapshot.
    pub fn request_start(&mut self) -> bool {
        if !self.can_start() {
            return false;
        }
        self.stage = Stage::Queued;
        self.by_hand = true;
        self.started = None;
        true
    }

    /// The user asked to stop. True if the host must stop (or dequeue) it.
    /// A queued Update is gone at once; a running one is stopping until it ends.
    pub fn request_stop(&mut self) -> bool {
        if !self.can_stop() {
            return false;
        }
        if self.stage == Stage::Queued {
            self.stage = Stage::Idle;
            self.by_hand = false;
        } else {
            self.stage = Stage::Stopping;
        }
        true
    }

    /// Another client or the Server queued an Update of this Database.
    pub fn queued(&mut self) {
        if self.stage == Stage::Idle {
            self.stage = Stage::Queued;
            self.by_hand = false;
            self.started = None;
        }
    }

    /// The request to start was refused (or failed): back to idle, as if it
    /// was never made.
    pub fn start_rejected(&mut self) {
        if self.stage == Stage::Queued && self.by_hand {
            self.stage = Stage::Idle;
            self.by_hand = false;
        }
    }

    /// A progress snapshot with the event clock.
    pub fn progress(&mut self, report: ProgressReport) {
        if self.stage == Stage::Stopping {
            return;
        }
        if matches!(self.stage, Stage::Idle) {
            self.by_hand = false;
        }
        self.clock = Some(report.now);
        self.started = Some(report.progress.started);
        self.stage = Stage::Running(Box::new(Running {
            progress: report.progress,
            previous_entries: report.previous_entries,
            now: report.now,
        }));
    }

    /// A snapshot read on request (the Databases list), which may be older
    /// than one the event stream has brought: taken only when it is newer.
    pub fn seed(&mut self, report: ProgressReport) {
        match &self.stage {
            Stage::Running(r) if r.now >= report.now => {}
            _ => self.progress(report),
        }
    }

    /// The Update is known to run, with its phase if that is known; `now` is
    /// the event clock if there is one. Never drops what a snapshot said: a
    /// running row only takes the newer phase.
    pub fn phase_only(&mut self, phase: Option<UpdatePhase>, now: Option<SystemTime>) {
        if let Some(n) = now {
            self.clock = Some(n);
            if self.started.is_none() {
                self.started = Some(n);
            }
        }
        match &mut self.stage {
            Stage::Stopping => {}
            Stage::Running(r) => {
                if let Some(p) = phase {
                    r.progress.phase = p;
                }
                if let Some(n) = now {
                    r.now = n;
                }
            }
            Stage::PhaseOnly(p) => {
                if phase.is_some() {
                    *p = phase;
                }
            }
            Stage::Idle => {
                self.by_hand = false;
                self.started = now;
                self.stage = Stage::PhaseOnly(phase);
            }
            Stage::Queued => self.stage = Stage::PhaseOnly(phase),
        }
    }

    /// The Update is seen to be over (a status poll). Keeps who started it
    /// and when, for the notice `finished` decides on.
    pub fn settle(&mut self) {
        self.stage = Stage::Idle;
    }

    /// The Update ended. True if the user is to be notified: always for a
    /// failure, for a success or cancel only when started by hand from this
    /// client and run for over 30 s.
    pub fn finished(&mut self, outcome: UpdateOutcome, now: SystemTime) -> bool {
        let ran = self
            .started
            .map(|s| now.duration_since(s).unwrap_or_default());
        let notify = match outcome {
            UpdateOutcome::Failed => true,
            _ => self.by_hand && ran.is_some_and(|d| d > NOTIFY_AFTER),
        };
        self.stage = Stage::Idle;
        self.by_hand = false;
        self.started = None;
        self.clock = None;
        notify
    }

    /// What a sidebar row shows and offers.
    pub fn row_view(&self) -> UpdateRowView {
        UpdateRowView {
            line: self.compact_line(),
            can_start: self.can_start(),
            can_stop: self.can_stop(),
            stop_needs_confirmation: self.stop_needs_confirmation(),
        }
    }

    /// The one-line summary of the sidebar row; none while idle.
    pub fn compact_line(&self) -> Option<Message> {
        match &self.stage {
            Stage::Idle => None,
            Stage::Queued => Some(Message::plain("update-queued")),
            Stage::Stopping => Some(Message::plain("update-stopping")),
            Stage::PhaseOnly(p) => Some(phase_of(*p)),
            Stage::Running(r) => Some(match r.estimate() {
                Some(e) => Message {
                    id: "update-compact-estimate",
                    args: vec![
                        ("percent", MessageArg::Number(e.percent)),
                        (
                            "entries",
                            MessageArg::Number(r.progress.files + r.progress.folders),
                        ),
                    ],
                },
                None => phase_message(r.progress.phase),
            }),
        }
    }

    /// The detailed fields of Settings; empty while idle.
    pub fn details(&self) -> Vec<UpdateField> {
        let phase = |value: Message| UpdateField {
            label: Message::plain("update-field-phase"),
            value,
        };
        let r = match &self.stage {
            Stage::Idle => return Vec::new(),
            Stage::Queued => return vec![phase(Message::plain("update-queued"))],
            Stage::Stopping => return vec![phase(Message::plain("update-stopping"))],
            Stage::PhaseOnly(p) => return vec![phase(phase_of(*p))],
            Stage::Running(r) => r,
        };
        let p = &r.progress;
        let field = |label: &'static str, value: Message| UpdateField {
            label: Message::plain(label),
            value,
        };
        let one = |id: &'static str, key: &'static str, v: MessageArg| Message {
            id,
            args: vec![(key, v)],
        };
        let count = |n: u64| one("update-value-count", "value", MessageArg::Number(n));
        let text = |id: &'static str, s: String| one(id, "value", MessageArg::Text(s));
        let seconds = |id: &'static str, d: Duration| {
            one(
                id,
                "seconds",
                MessageArg::Number(d.as_secs_f64().round() as u64),
            )
        };
        let mut fields = vec![
            phase(phase_message(p.phase)),
            field("update-field-files", count(p.files)),
            field("update-field-folders", count(p.folders)),
            field(
                "update-field-size",
                one("update-value-size", "bytes", MessageArg::Number(p.bytes)),
            ),
            field(
                "update-field-recent",
                text("update-value-text", p.recent_dir.clone()),
            ),
            field("update-field-errors", count(p.errors)),
            field(
                "update-field-elapsed",
                seconds("update-value-duration", r.elapsed()),
            ),
        ];
        if let Some(e) = r.estimate() {
            fields.push(field(
                "update-field-percent",
                one(
                    "update-value-approx-percent",
                    "value",
                    MessageArg::Number(e.percent),
                ),
            ));
            if let Some(left) = e.time_left {
                fields.push(field(
                    "update-field-time-left",
                    seconds("update-value-approx-duration", left),
                ));
            }
        }
        fields
    }
}

fn phase_message(phase: UpdatePhase) -> Message {
    Message::plain(match phase {
        UpdatePhase::Scanning => "update-phase-scanning",
        UpdatePhase::Building => "update-phase-building",
        UpdatePhase::Writing => "update-phase-writing",
    })
}

/// The phase, or that the Update runs when the phase is not known.
fn phase_of(phase: Option<UpdatePhase>) -> Message {
    match phase {
        Some(p) => phase_message(p),
        None => Message::plain("update-running"),
    }
}

impl Default for UpdateControl {
    fn default() -> UpdateControl {
        UpdateControl::new(UpdateAccess::Local)
    }
}
