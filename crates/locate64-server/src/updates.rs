//! The Update runner: manual and scheduled Updates, at most one per
//! Database and a global limit on how many run at once.
use crate::api::AppState;
use crate::audit::{Actor, Outcome, Requester};
use crate::events::EventKind;
use crate::schedule::Schedule;
use crate::store::{PathProblem, StoredDatabase, Trigger, UpdateOutcome, UpdateRecord};
use crate::{TickHook, UpdateHook, UpdateSettings};
use locate64_core::{
    RootProgress, UpdateError, UpdateOptions, UpdatePhase, UpdateProgress, update_with,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How many unreadable paths an Update's history entry names; the count is
/// always complete.
const MAX_RECORDED_ERRORS: usize = 50;

/// How long a manual trigger waits for the previous Update of the Database
/// to write its record and let go, before it is refused with a 409 as if the
/// Update were still running. The wait is only the history write, so this
/// only bounds a stuck store.
const FINISHING_WAIT: Duration = Duration::from_secs(5);

/// What a Database is busy with. A Database has at most one at a time, so
/// an Update, a delete and a create of the same name exclude each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// An Update waiting for a free slot under the global limit.
    Queued,
    /// An Update scanning.
    Running,
    /// The Update is over (its Index is swapped in and old Chunks are
    /// dropped); its history entry is written, then its events are
    /// published, then the Database is free. A manual trigger waits for that
    /// instead of being refused; the scheduler skips the Database and a
    /// delete is refused as `update_in_progress`. It reports as `running`
    /// until the Database is free: a client that reacts to an event finds
    /// the history entry, and one that sees `running` just polls again.
    Finishing,
    /// An Admin is creating or deleting the Database.
    Busy,
}

impl Phase {
    /// Whether an Update of the Database is queued, running or finishing
    /// (not an Admin's create or delete).
    pub fn is_update_in_progress(self) -> bool {
        matches!(self, Phase::Queued | Phase::Running | Phase::Finishing)
    }

    pub fn name(self) -> &'static str {
        match self {
            Phase::Queued => "queued",
            Phase::Running | Phase::Finishing => "running",
            Phase::Busy => "busy",
        }
    }
}

type Active = Arc<Mutex<HashMap<String, Phase>>>;

/// A stop request for one Update, queued or running.
#[derive(Default)]
struct StopFlag {
    flag: AtomicBool,
    wake: tokio::sync::Notify,
}

impl StopFlag {
    fn request(&self) {
        self.flag.store(true, Ordering::SeqCst);
        // keeps a permit when nobody waits yet
        self.wake.notify_one();
    }

    fn is_requested(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// The flag core's Update polls.
    fn flag(&self) -> &AtomicBool {
        &self.flag
    }

    /// Resolves once a stop is requested.
    async fn wait_requested(&self) {
        while !self.is_requested() {
            self.wake.notified().await;
        }
    }
}

type Stops = Arc<Mutex<HashMap<String, Arc<StopFlag>>>>;

/// Holds a Database's [`Phase`]; dropping it (also when a task panics)
/// frees the Database.
pub struct Reservation {
    active: Active,
    stops: Stops,
    released: Arc<tokio::sync::Notify>,
    name: String,
}

impl Reservation {
    /// Marks the Update as over: only its record, its events and the release
    /// are left (see [`Phase::Finishing`]). A stop request
    /// from now on is `not_running`.
    pub fn finishing(&self) {
        self.stops.lock().unwrap().remove(&self.name);
        self.active
            .lock()
            .unwrap()
            .insert(self.name.clone(), Phase::Finishing);
    }

    pub fn running(&self) {
        self.active
            .lock()
            .unwrap()
            .insert(self.name.clone(), Phase::Running);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.stops.lock().unwrap().remove(&self.name);
        self.active.lock().unwrap().remove(&self.name);
        self.released.notify_waiters();
    }
}

pub enum StopError {
    UnknownDatabase,
    /// The Database has no Update queued or running.
    NotRunning,
    Store(crate::store::StoreError),
}

impl From<crate::store::StoreError> for StopError {
    fn from(e: crate::store::StoreError) -> Self {
        StopError::Store(e)
    }
}

pub enum TriggerError {
    UnknownDatabase,
    /// The Database is busy in the given phase.
    Reserved(Phase),
    Store(crate::store::StoreError),
}

impl From<crate::store::StoreError> for TriggerError {
    fn from(e: crate::store::StoreError) -> Self {
        TriggerError::Store(e)
    }
}

struct Planned {
    /// The schedule as stored, to notice when it changed.
    text: String,
    schedule: Schedule,
    next_due: u64,
    /// Whether the debug line saying it is not due has been logged for
    /// `next_due`, so a tick that changes nothing says nothing.
    not_due_logged: bool,
}

pub struct Updates {
    active: Active,
    stops: Stops,
    /// Woken whenever a Database is released.
    released: Arc<tokio::sync::Notify>,
    slots: Arc<tokio::sync::Semaphore>,
    planned: Mutex<HashMap<String, Planned>>,
    before_scan: Option<UpdateHook>,
    after_write: Option<UpdateHook>,
    after_record: Option<UpdateHook>,
    during_scan: Option<UpdateHook>,
    after_scheduler_tick: Option<TickHook>,
}

impl Updates {
    pub fn new(settings: &UpdateSettings) -> Updates {
        Updates {
            active: Arc::new(Mutex::new(HashMap::new())),
            stops: Arc::new(Mutex::new(HashMap::new())),
            released: Arc::new(tokio::sync::Notify::new()),
            slots: Arc::new(tokio::sync::Semaphore::new(
                settings
                    .max_concurrent
                    .clamp(1, tokio::sync::Semaphore::MAX_PERMITS),
            )),
            planned: Mutex::new(HashMap::new()),
            before_scan: settings.before_scan.clone(),
            after_write: settings.after_write.clone(),
            after_record: settings.after_record.clone(),
            during_scan: settings.during_scan.clone(),
            after_scheduler_tick: settings.after_scheduler_tick.clone(),
        }
    }

    /// Where the Database's Update is, when it has one in progress.
    pub fn phase(&self, database: &str) -> Option<Phase> {
        self.active.lock().unwrap().get(database).copied()
    }

    /// The Databases whose Update is running or finishing (not queued, not
    /// an Admin's create or delete).
    pub(crate) fn running(&self) -> Vec<String> {
        self.active
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p)| matches!(p, Phase::Running | Phase::Finishing))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Whether no Database is being updated, created or deleted.
    pub fn is_idle(&self) -> bool {
        self.active.lock().unwrap().is_empty()
    }

    /// Reserves the Database for `phase`; `None` when it is busy already.
    pub fn try_reserve(&self, name: &str, phase: Phase) -> Option<Reservation> {
        self.reserve(name, phase).ok()
    }

    /// Like [`Updates::try_reserve`], but a busy Database reports the phase
    /// that blocked the reservation, read under the same lock.
    pub(crate) fn reserve(&self, name: &str, phase: Phase) -> Result<Reservation, Phase> {
        let mut active = self.active.lock().unwrap();
        if let Some(blocking) = active.get(name) {
            return Err(*blocking);
        }
        active.insert(name.to_string(), phase);
        Ok(Reservation {
            active: self.active.clone(),
            stops: self.stops.clone(),
            released: self.released.clone(),
            name: name.to_string(),
        })
    }

    /// Makes the planned times match the stored schedules: a removed one is
    /// dropped, a new or changed one is first due one period after `now`.
    /// With `last_update_of` (at start), an `every` schedule that has not
    /// changed since the Database's last scheduled Update counts from that
    /// Update instead, so a restart does not postpone it.
    pub fn reconcile_schedules(
        &self,
        databases: &[StoredDatabase],
        now: u64,
        last_update_of: &dyn Fn(&str) -> Option<UpdateRecord>,
    ) {
        let mut planned = self.planned.lock().unwrap();
        planned.retain(|name, _| {
            databases
                .iter()
                .any(|d| &d.name == name && d.schedule.is_some())
        });
        for db in databases {
            let Some(text) = &db.schedule else { continue };
            if planned.get(&db.name).is_some_and(|p| &p.text == text) {
                continue;
            }
            let Ok(schedule) = Schedule::parse(text) else {
                continue;
            };
            let from_now = schedule.next_after(now);
            let resumed = match &schedule {
                Schedule::Every(period) => last_update_of(&db.name)
                    .filter(|u| u.schedule.as_ref() == Some(text))
                    .map(|u| u.started.saturating_add(*period)),
                Schedule::Cron(_) => None,
            };
            // the earlier of the two, so a clock that went back cannot push
            // the first run out
            let next_due = match (resumed, from_now) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if let Some(next_due) = next_due {
                planned.insert(
                    db.name.clone(),
                    Planned {
                        text: text.clone(),
                        schedule,
                        next_due,
                        not_due_logged: false,
                    },
                );
            }
        }
    }

    /// The Databases whose schedule is due at `now`; each is planned for its
    /// next time after `now`, so a clock that jumped far ahead fires once.
    fn take_due(&self, now: u64) -> Vec<String> {
        let mut planned = self.planned.lock().unwrap();
        let mut due = Vec::new();
        planned.retain(|name, p| {
            if p.next_due > now {
                if !std::mem::replace(&mut p.not_due_logged, true) {
                    let t = locate64_core::civil_from_unix(p.next_due as i64);
                    tracing::debug!(
                        "scheduler: `{name}` not due (schedule `{}`, next at {:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC)",
                        p.text,
                        t.year,
                        t.month,
                        t.day,
                        t.hour,
                        t.minute,
                        t.second
                    );
                }
                return true;
            }
            tracing::debug!(
                "scheduler: `{name}` is due (schedule `{}`)",
                p.text
            );
            due.push(name.clone());
            match p.schedule.next_after(now) {
                Some(next) => {
                    p.next_due = next;
                    p.not_due_logged = false;
                    true
                }
                None => false,
            }
        });
        due.sort();
        due
    }
}

impl AppState {
    /// Starts an Update of `name`, requested by `requester` (a User or
    /// the scheduler), in the background: it waits for a free
    /// slot, scans and swaps in the new Index, and records the outcome in the
    /// history. Refused when the Database has an Update in progress, or an
    /// Admin is creating or deleting it.
    pub fn trigger_update(
        self: &Arc<Self>,
        name: &str,
        trigger: Trigger,
        requester: Requester,
    ) -> Result<Phase, TriggerError> {
        if !self.store.database_exists(name)? {
            return Err(TriggerError::UnknownDatabase);
        }
        let reservation = self
            .updates
            .reserve(name, Phase::Queued)
            .map_err(TriggerError::Reserved)?;
        let stop = Arc::new(StopFlag::default());
        self.updates
            .stops
            .lock()
            .unwrap()
            .insert(name.to_string(), stop.clone());
        let app = self.clone();
        let name = name.to_string();
        crate::task::spawn(async move {
            run_update(app, name, trigger, requester, reservation, stop).await
        });
        Ok(Phase::Queued)
    }

    /// Like [`AppState::trigger_update`], but a Database whose previous
    /// Update is only being recorded is waited for, at most `FINISHING_WAIT`:
    /// by a manual trigger, so a client that has seen
    /// the history entry can trigger again at once, and by a due schedule, so
    /// it is not lost to the window.
    pub async fn trigger_update_when_free(
        self: &Arc<Self>,
        name: &str,
        trigger: Trigger,
        requester: Requester,
    ) -> Result<Phase, TriggerError> {
        let deadline = tokio::time::Instant::now() + FINISHING_WAIT;
        loop {
            let released = self.updates.released.clone();
            let mut wait = std::pin::pin!(released.notified());
            // registered before the check, so a release in between is seen
            wait.as_mut().enable();
            match self.trigger_update(name, trigger, requester.clone()) {
                Err(TriggerError::Reserved(Phase::Finishing)) => {
                    // past the deadline the trigger is refused as before
                    if tokio::time::timeout_at(deadline, wait).await.is_err() {
                        return Err(TriggerError::Reserved(Phase::Finishing));
                    }
                }
                other => return other,
            }
        }
    }

    /// Asks the Database's queued or running Update to stop. A queued one
    /// never runs; a running one ends at the next check, leaving the
    /// previous Index in place.
    pub fn stop_update(&self, name: &str) -> Result<(), StopError> {
        if !self.store.database_exists(name)? {
            return Err(StopError::UnknownDatabase);
        }
        match self.updates.stops.lock().unwrap().get(name) {
            Some(stop) => {
                stop.request();
                Ok(())
            }
            None => Err(StopError::NotRunning),
        }
    }

    /// Plans the stored schedules from now on; called when Databases change,
    /// so a new schedule counts from the change and not from the next tick.
    pub fn reconcile_schedules(&self) {
        self.reconcile_schedules_with(&|_| None);
    }

    fn reconcile_schedules_with(&self, last_update_of: &dyn Fn(&str) -> Option<UpdateRecord>) {
        match self.store.database_definitions() {
            Ok(defs) => self
                .updates
                .reconcile_schedules(&defs, self.clock.now(), last_update_of),
            Err(e) => tracing::warn!("scheduler: cannot read the schedules: {}", e.0),
        }
    }

    /// Looks at the clock and starts the Updates that are due.
    pub fn run_due_updates(self: &Arc<Self>) {
        self.reconcile_schedules();
        let now = self.clock.now();
        for name in self.updates.take_due(now) {
            let requester = || Requester {
                actor: Actor::System("scheduler"),
                client_ip: None,
                via: None,
            };
            match self.trigger_update(&name, Trigger::Schedule, requester()) {
                // only the short window of a recorded Update is waited
                // through, off the tick so other Databases start on time
                Err(TriggerError::Reserved(Phase::Finishing)) => {
                    let app = self.clone();
                    crate::task::spawn(async move {
                        let result = app
                            .trigger_update_when_free(&name, Trigger::Schedule, requester())
                            .await;
                        app.log_scheduled_outcome(&name, result);
                    });
                }
                other => self.log_scheduled_outcome(&name, other),
            }
        }
    }

    fn log_scheduled_outcome(&self, name: &str, result: Result<Phase, TriggerError>) {
        match result {
            Ok(_) | Err(TriggerError::UnknownDatabase) => {}
            Err(TriggerError::Reserved(phase)) => {
                // the info line says it is in progress; the debug line adds
                // the reasons that line does not give
                match phase {
                    Phase::Queued | Phase::Running => {}
                    Phase::Finishing => tracing::debug!(
                        "scheduler: `{name}` not started: its previous update is being recorded"
                    ),
                    Phase::Busy => tracing::debug!(
                        "scheduler: `{name}` not started: an Admin is creating or deleting it"
                    ),
                }
                tracing::info!("scheduled update of `{name}` skipped: one is already in progress")
            }
            Err(TriggerError::Store(e)) => {
                tracing::warn!("scheduled update of `{name}` not started: {}", e.0)
            }
        }
    }
}

async fn run_update(
    app: Arc<AppState>,
    name: String,
    trigger: Trigger,
    requester: Requester,
    reservation: Reservation,
    stop: Arc<StopFlag>,
) {
    // The semaphore is never closed. Both are released on every exit,
    // including a panic.
    // `None`: stopped while queued, so it never runs
    let permit = tokio::select! {
        permit = app.updates.slots.clone().acquire_owned() => permit.ok(),
        () = stop.wait_requested() => None,
    };
    let removed_from_queue = permit.is_none();
    if !removed_from_queue {
        reservation.running();
    }
    let started = app.clock.now();
    let timer = Instant::now();
    let schedule = app
        .store
        .database_definition(&name)
        .ok()
        .flatten()
        .and_then(|d| d.schedule);
    let result = if removed_from_queue {
        Err(ScanStop::Cancelled)
    } else {
        tracing::info!("update of `{name}` started ({})", trigger.name());
        app.audit_record(
            app.record_by(&requester, "update.start", &name)
                .detail(format!("trigger: {}", trigger.name())),
        );
        app.events.publish(
            EventKind::UpdateStarted,
            &name,
            serde_json::json!({"trigger": trigger.name()}),
        );
        app.events.publish(
            EventKind::UpdateProgress,
            &name,
            serde_json::json!({"phase": "scanning"}),
        );
        let worker = {
            let app = app.clone();
            let name = name.clone();
            let stop = stop.clone();
            crate::task::spawn_blocking(move || scan(&app, &name, stop.flag()))
        };
        worker
            .await
            .unwrap_or_else(|_| Err(ScanStop::Failed("the Update stopped unexpectedly".into())))
    };
    let (outcome, version) = match result {
        Ok((outcome, version)) => (outcome, Some(version)),
        Err(ScanStop::Failed(why)) => (UpdateOutcome::Failed { why }, None),
        Err(ScanStop::Cancelled) => (UpdateOutcome::Cancelled, None),
    };
    let record = UpdateRecord {
        database: name.clone(),
        started,
        finished: app.clock.now(),
        duration_ms: u64::try_from(timer.elapsed().as_millis()).unwrap_or(u64::MAX),
        trigger,
        schedule,
        outcome,
        index_version: version,
    };
    match &record.outcome {
        UpdateOutcome::Succeeded {
            entries,
            error_count,
            excluded_dirs,
            ..
        } => {
            let text = format!(
                "{entries} entries, {error_count} unreadable paths, {excluded_dirs} excluded directories, {} ms",
                record.duration_ms
            );
            tracing::info!("update of `{name}` finished: {text}");
            app.audit_record(
                app.record_by(&requester, "update.finish", &name)
                    .detail(text),
            );
        }
        UpdateOutcome::Failed { why } => {
            tracing::warn!("update of `{name}` failed: {why}");
            app.audit_record(
                app.record_by(&requester, "update.fail", &name)
                    .outcome(Outcome::Failure)
                    .detail(why.clone()),
            );
        }
        UpdateOutcome::Cancelled => {
            tracing::info!("update of `{name}` cancelled");
            app.audit_record(app.record_by(&requester, "update.cancel", &name));
        }
    }
    if let Some(version) = version {
        // drops the Chunk lists of old versions and their Chunks; the
        // Update is not over for its caller before this is done
        app.exports.after_update(&name, version).await;
    }
    // From here only the record, the events and the release are left. The
    // record comes before the events, so a client that reacts to an event
    // finds the history entry, and the Database reads as `running` until it
    // is free again.
    reservation.finishing();
    if let Err(e) = app.store.record_update(&record) {
        tracing::warn!("cannot record the update of `{name}`: {}", e.0);
    }
    // Everything is published while the Database is still reserved, so the
    // events of two Updates of one Database never interleave. Events carry no
    // counts and no messages: those could reach a User who sees only part of
    // the Database.
    match version {
        Some(version) => {
            app.events.publish(
                EventKind::UpdateFinished,
                &name,
                serde_json::json!({"duration_ms": record.duration_ms}),
            );
            app.events.publish(
                EventKind::IndexUpdated,
                &name,
                serde_json::json!({"index_version": version}),
            );
        }
        None => {
            let kind = match record.outcome {
                UpdateOutcome::Cancelled => EventKind::UpdateCancelled,
                _ => EventKind::UpdateFailed,
            };
            app.events.publish(kind, &name, serde_json::json!({}));
        }
    }
    if let Some(hook) = app.updates.after_record.clone() {
        let name = name.clone();
        let _ = crate::task::spawn_blocking(move || hook(&name)).await;
    }
    drop(reservation);
}

/// Why an Update did not produce a new Index.
enum ScanStop {
    Failed(String),
    Cancelled,
}

impl From<String> for ScanStop {
    fn from(why: String) -> Self {
        ScanStop::Failed(why)
    }
}

/// What the Admin sees of a running Update, as an `update_detail` body.
fn detail_json(p: &UpdateProgress, previous_entries: Option<u64>) -> serde_json::Value {
    serde_json::json!({
        "phase": p.phase,
        "files": p.files,
        "folders": p.folders,
        "bytes": p.bytes,
        "errors": p.errors,
        "recent_dir": p.recent_dir,
        "started": p
            .started
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        "previous_entries": previous_entries,
    })
}

/// The blocking part: the core Update. The previous Index stays in place
/// whenever it fails.
fn scan(app: &AppState, name: &str, cancel: &AtomicBool) -> Result<(UpdateOutcome, u64), ScanStop> {
    if let Some(hook) = &app.updates.before_scan {
        hook(name);
    }
    if app.is_shutting_down() {
        return Err(ScanStop::Failed("the Server is shutting down".into()));
    }
    let def = match app.store.database_definition(name) {
        Ok(Some(def)) => def,
        Ok(None) => {
            return Err(ScanStop::Failed("the Database no longer exists".into()));
        }
        Err(e) => return Err(e.0.into()),
    };
    let global = app.store.global_exclude().map_err(|e| e.0)?;
    let def = crate::definitions::database_def(&def, &global)?;
    let previous_entries = locate64_core::open_index(app.data_dir(), name)
        .ok()
        .map(|i| i.len() as u64);
    // The phase-only event goes to everyone who sees the Database; the
    // counts and paths only to unrestricted subscribers (see `events`).
    // `scanning` was announced when the Update started.
    let last_phase = Mutex::new(UpdatePhase::Scanning);
    let hooked = AtomicBool::new(false);
    let sink = |p: &UpdateProgress| {
        if let Some(hook) = &app.updates.during_scan
            && p.phase == UpdatePhase::Scanning
            && !hooked.swap(true, Ordering::SeqCst)
        {
            hook(name);
        }
        let changed = std::mem::replace(&mut *last_phase.lock().unwrap(), p.phase) != p.phase;
        if changed {
            app.events.publish(
                EventKind::UpdateProgress,
                name,
                serde_json::json!({"phase": p.phase}),
            );
        }
        app.events
            .publish_detail(name, detail_json(p, previous_entries));
    };
    // Roots are scanned on rayon's threads, which carry no subscriber of
    // their own: the events go to the one of this thread.
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let root_sink = |p: RootProgress<'_>| {
        tracing::dispatcher::with_default(&dispatch, || match p {
            RootProgress::Started { published_path } => {
                tracing::debug!("update of `{name}`: Root {published_path} started")
            }
            RootProgress::Finished {
                published_path,
                entries,
                elapsed,
            } => tracing::debug!(
                "update of `{name}`: Root {published_path} finished: {entries} Entries, {} ms",
                elapsed.as_millis()
            ),
        })
    };
    let written = update_with(
        &def,
        app.data_dir(),
        &UpdateOptions::default()
            .progress(&sink)
            .roots(&root_sink)
            .cancel(cancel),
    );
    // too late to stop: a later stop request is `not_running`
    app.updates.stops.lock().unwrap().remove(name);
    if let Some(hook) = &app.updates.after_write {
        hook(name);
    }
    if let Some(e) = written.as_ref().ok().and_then(|r| r.error_list_failure()) {
        tracing::warn!("update of `{name}`: cannot replace the error list: {e}");
    }
    match written {
        Ok(report) => Ok((
            UpdateOutcome::Succeeded {
                entries: report.entries() as u64,
                error_count: report.errors().count() as u64,
                excluded_dirs: report.excluded_dirs() as u64,
                errors: report
                    .errors()
                    .paths()
                    .iter()
                    .take(MAX_RECORDED_ERRORS)
                    .map(|e| PathProblem {
                        path: e.path.clone(),
                        message: e.message.clone(),
                    })
                    .collect(),
            },
            report.index_version(),
        )),
        Err(UpdateError::Cancelled) => Err(ScanStop::Cancelled),
        Err(e) => Err(ScanStop::Failed(e.to_string())),
    }
}

/// Runs the scheduler: every `tick` it starts the Updates whose schedule is
/// due by the Server's clock.
pub fn spawn_scheduler(app: Arc<AppState>, tick: Duration) -> tokio::task::JoinHandle<()> {
    // An `every` schedule resumes from the last recorded Update; others are
    // planned from the start time.
    app.reconcile_schedules_with(&|name| app.store.last_scheduled_update(name).ok().flatten());
    crate::task::spawn(async move {
        let mut interval = tokio::time::interval(tick.max(Duration::from_millis(1)));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            app.run_due_updates();
            if let Some(hook) = &app.updates.after_scheduler_tick {
                hook();
            }
        }
    })
}
