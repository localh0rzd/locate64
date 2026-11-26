//! The GUI host's side of Update control (update-control/05): runs local
//! Updates as `locate64 update` child processes, one at a time, watches the
//! runtime progress directory so Updates started elsewhere show up, and turns
//! all of it into model events. Processes, notifications and the clock sit
//! behind traits so this is testable without a scan, a window or a desktop.

use crate::server::{CancelSignal, Method, Request, StreamReply, Transport, endpoint, normal_url};
use locate64_core::search_window::{SearchWindowEvent, SourceId};
use locate64_core::settings_window::{
    SettingsWindowEvent, UpdateFailure, UpdateResult as SettingsUpdateResult,
};
use locate64_core::{
    ProgressReport, UPDATE_CANCELLED_EXIT, UpdateOutcome, UpdatePhase, UpdateProgress, open_index,
    request_stop, running_updates,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the progress directory is read while an Update runs or waits.
pub const BUSY_POLL: Duration = Duration::from_secs(1);
/// How often it is read otherwise, to notice timer- and CLI-started Updates.
pub const IDLE_POLL: Duration = Duration::from_secs(5);
/// Pause before a lost event stream is opened again.
const RECONNECT_PAUSE: Duration = Duration::from_secs(5);
const SERVER_TIMEOUT: Duration = Duration::from_secs(15);

/// What the host learned about one Database's Update.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateNews {
    /// The Server's base URL; `None` for a local Database.
    pub server: Option<String>,
    /// The Database's name.
    pub database: String,
    /// What happened.
    pub kind: NewsKind,
}

/// What happened to an Update.
#[derive(Clone, Debug, PartialEq)]
pub enum NewsKind {
    /// It waits for its turn.
    Queued,
    /// A snapshot of it running.
    Progress(ProgressReport),
    /// Only its phase is known.
    Phase(UpdatePhase),
    /// It ended.
    Finished {
        outcome: UpdateOutcome,
        /// Why it failed.
        problem: Option<String>,
        /// What a successful local Update produced.
        result: Option<SettingsUpdateResult>,
        now: SystemTime,
    },
}

impl NewsKind {
    /// An Update that failed.
    pub fn failed(problem: Option<String>, now: SystemTime) -> NewsKind {
        NewsKind::Finished {
            outcome: UpdateOutcome::Failed,
            problem,
            result: None,
            now,
        }
    }
}

/// What the host tells the windows: news of an Update, or of its Server.
#[derive(Clone, Debug, PartialEq)]
pub enum Announcement {
    Update(UpdateNews),
    /// Whether the signed-in User is the Server's Admin.
    Admin {
        server: String,
        admin: bool,
    },
    /// The Server could not replay missed events: the Updates the host
    /// believed running are unknown now, and the status must be read again.
    Resync {
        server: String,
        updating: Vec<String>,
        now: SystemTime,
    },
}

impl Announcement {
    /// The search-window events for it.
    pub fn search_events(&self) -> Vec<SearchWindowEvent> {
        match self {
            Announcement::Update(news) => search_event(news).into_iter().collect(),
            Announcement::Admin { server, admin } => vec![SearchWindowEvent::ServerAdminChanged {
                server: normal_url(server),
                admin: *admin,
            }],
            // The row goes idle; whether it ended well is unknown, and no
            // notification follows because the host announced no end.
            Announcement::Resync {
                server,
                updating,
                now,
            } => updating
                .iter()
                .map(|database| SearchWindowEvent::UpdateFinished {
                    source: crate::server::server_source_id(server, database),
                    outcome: UpdateOutcome::Cancelled,
                    now: *now,
                })
                .collect(),
        }
    }

    /// The Settings events for it.
    pub fn settings_events(&self) -> Vec<SettingsWindowEvent> {
        match self {
            Announcement::Update(news) => settings_event(news).into_iter().collect(),
            Announcement::Admin { .. } => Vec::new(),
            Announcement::Resync { server, now, .. } => {
                vec![SettingsWindowEvent::ServerUpdateProgressRequested {
                    server: server.clone(),
                    now: *now,
                }]
            }
        }
    }
}

/// How a `locate64 update` child ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildExit {
    /// The exit code; none when a signal ended it.
    pub code: Option<i32>,
}

/// A running `locate64 update`. There is deliberately no way to kill it:
/// closing the GUI leaves it running.
pub trait UpdateChild: Send {
    /// Its exit, once it has ended.
    fn try_wait(&mut self) -> io::Result<Option<ChildExit>>;
}

/// Starts `locate64 update <database>`.
pub trait ProcessRunner: Send {
    fn spawn(&self, database: &str) -> io::Result<Box<dyn UpdateChild>>;
}

/// Shows an Update's end to the user.
pub trait Notifier: Send {
    fn notify(&self, server: Option<&str>, database: &str, outcome: UpdateOutcome);
}

/// Runs the real CLI next to the GUI.
pub struct ExeRunner {
    exe: PathBuf,
    config_path: PathBuf,
    data_dir: PathBuf,
}

impl ExeRunner {
    pub fn new(exe: PathBuf, config_path: PathBuf, data_dir: PathBuf) -> ExeRunner {
        ExeRunner {
            exe,
            config_path,
            data_dir,
        }
    }

    /// The `locate64` binary in the directory of `gui_exe`.
    pub fn cli_next_to(gui_exe: &Path) -> PathBuf {
        let name = if cfg!(windows) {
            "locate64.exe"
        } else {
            "locate64"
        };
        gui_exe.with_file_name(name)
    }
}

struct OsChild(std::process::Child);

impl UpdateChild for OsChild {
    fn try_wait(&mut self) -> io::Result<Option<ChildExit>> {
        Ok(self.0.try_wait()?.map(|s| ChildExit { code: s.code() }))
    }
}

impl ProcessRunner for ExeRunner {
    fn spawn(&self, database: &str) -> io::Result<Box<dyn UpdateChild>> {
        let mut command = std::process::Command::new(&self.exe);
        command
            .arg("--config")
            .arg(&self.config_path)
            .arg("--data-dir")
            .arg(&self.data_dir)
            .args(["update", "--trigger", "gui", database])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // Its own process group: a signal to the GUI's group (Ctrl+C in the
        // terminal that started it) does not reach the Update.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        #[cfg(windows)]
        {
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            std::os::windows::process::CommandExt::creation_flags(
                &mut command,
                CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS,
            );
        }
        let child = command.spawn()?;
        Ok(Box::new(OsChild(child)))
    }
}

struct Active {
    database: String,
    child: Box<dyn UpdateChild>,
    started: SystemTime,
    /// A stop was asked for before the child held its lock; retried each poll.
    stop_pending: bool,
}

struct Seen {
    stop_requested: bool,
    /// When the Update started, by its last snapshot.
    started: SystemTime,
}

/// Runs and watches the local Updates.
pub struct UpdateHost {
    runner: Box<dyn ProcessRunner>,
    runtime_dir: PathBuf,
    data_dir: PathBuf,
    clock: Box<dyn Fn() -> SystemTime + Send>,
    queue: VecDeque<String>,
    active: Option<Active>,
    /// Local Updates the progress directory showed, by Database.
    seen: BTreeMap<String, Seen>,
}

impl UpdateHost {
    pub fn new(
        runner: Box<dyn ProcessRunner>,
        runtime_dir: PathBuf,
        data_dir: PathBuf,
        clock: Box<dyn Fn() -> SystemTime + Send>,
    ) -> UpdateHost {
        UpdateHost {
            runner,
            runtime_dir,
            data_dir,
            clock,
            queue: VecDeque::new(),
            active: None,
            seen: BTreeMap::new(),
        }
    }

    fn local(&self, database: &str, kind: NewsKind) -> UpdateNews {
        UpdateNews {
            server: None,
            database: database.to_string(),
            kind,
        }
    }

    fn is_known(&self, database: &str) -> bool {
        self.active.as_ref().is_some_and(|a| a.database == database)
            || self.seen.contains_key(database)
            || self.queue.iter().any(|q| q == database)
    }

    /// Queues an Update of `database`; it starts at the next `poll` if
    /// nothing else runs. Returns `Queued` when it has to wait.
    pub fn start(&mut self, database: &str) -> Vec<UpdateNews> {
        if self.is_known(database) {
            return Vec::new();
        }
        let waits = self.active.is_some() || !self.queue.is_empty();
        self.queue.push_back(database.to_string());
        if waits {
            vec![self.local(database, NewsKind::Queued)]
        } else {
            Vec::new()
        }
    }

    /// Stops an Update: a queued one leaves the queue (reported as
    /// cancelled, so every window drops its "Queued"), a running one (whoever
    /// started it) gets the stop request.
    pub fn stop(&mut self, database: &str) -> Vec<UpdateNews> {
        if let Some(pos) = self.queue.iter().position(|q| q == database) {
            self.queue.remove(pos);
            let now = (self.clock)();
            return vec![self.local(
                database,
                NewsKind::Finished {
                    outcome: UpdateOutcome::Cancelled,
                    problem: None,
                    result: None,
                    now,
                },
            )];
        }
        if !self.try_stop(database)
            && let Some(active) = self.active.as_mut().filter(|a| a.database == database)
        {
            // Just spawned: it holds no lock yet, so the request would be lost.
            active.stop_pending = true;
        }
        Vec::new()
    }

    fn try_stop(&mut self, database: &str) -> bool {
        let asked = matches!(
            request_stop(&self.runtime_dir, &self.data_dir, database),
            Ok(true)
        );
        if asked && let Some(seen) = self.seen.get_mut(database) {
            seen.stop_requested = true;
        }
        asked
    }

    /// How long to wait before the next `poll`.
    pub fn poll_interval(&self) -> Duration {
        if self.active.is_some() || !self.queue.is_empty() || !self.seen.is_empty() {
            BUSY_POLL
        } else {
            IDLE_POLL
        }
    }

    /// Notices ended children, starts the next queued Update and reads the
    /// progress directory.
    pub fn poll(&mut self) -> Vec<UpdateNews> {
        let mut news = Vec::new();
        self.reap_child(&mut news);
        while self.active.is_none() {
            let Some(database) = self.queue.pop_front() else {
                break;
            };
            match self.runner.spawn(&database) {
                Ok(child) => {
                    self.active = Some(Active {
                        database,
                        child,
                        started: (self.clock)(),
                        stop_pending: false,
                    });
                }
                Err(e) => {
                    let now = (self.clock)();
                    news.push(self.local(
                        &database,
                        NewsKind::failed(Some(format!("cannot start locate64 update: {e}")), now),
                    ));
                }
            }
        }
        self.read_progress(&mut news);
        let pending = self
            .active
            .as_ref()
            .filter(|a| a.stop_pending)
            .map(|a| a.database.clone());
        if let Some(database) = pending
            && self.try_stop(&database)
            && let Some(active) = self.active.as_mut()
        {
            active.stop_pending = false;
        }
        news
    }

    fn reap_child(&mut self, news: &mut Vec<UpdateNews>) {
        let Some(active) = &mut self.active else {
            return;
        };
        let exit = match active.child.try_wait() {
            Ok(None) => return,
            Ok(Some(exit)) => Ok(exit),
            Err(e) => Err(e.to_string()),
        };
        let Active {
            database, started, ..
        } = self.active.take().expect("checked above");
        self.seen.remove(&database);
        let now = (self.clock)();
        let (outcome, problem) = match exit {
            Ok(ChildExit { code: Some(0) }) => (UpdateOutcome::Succeeded, None),
            Ok(ChildExit { code: Some(c) }) if c == i32::from(UPDATE_CANCELLED_EXIT) => {
                (UpdateOutcome::Cancelled, None)
            }
            Ok(ChildExit { code: Some(c) }) => (
                UpdateOutcome::Failed,
                Some(format!("locate64 update exited with code {c}")),
            ),
            Ok(ChildExit { code: None }) => (
                UpdateOutcome::Failed,
                Some("locate64 update was ended by a signal".to_string()),
            ),
            Err(e) => (UpdateOutcome::Failed, Some(e)),
        };
        let result =
            (outcome == UpdateOutcome::Succeeded).then(|| self.result_of(&database, started, now));
        news.push(self.local(
            &database,
            NewsKind::Finished {
                outcome,
                problem,
                result,
                now,
            },
        ));
    }

    fn result_of(
        &self,
        database: &str,
        started: SystemTime,
        now: SystemTime,
    ) -> SettingsUpdateResult {
        let index = open_index(&self.data_dir, database).ok();
        SettingsUpdateResult {
            finished_at: now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            entries: index.as_ref().map_or(0, |i| i.len() as u64),
            duration_ms: now
                .duration_since(started)
                .map_or(0, |d| d.as_millis() as u64),
            // TODO(update-control/06): per-path errors live in the CLI's
            // result line, which the host does not read.
            errors: Vec::new(),
            transform_id: index.and_then(|i| i.transform_id().map(str::to_string)),
        }
    }

    fn read_progress(&mut self, news: &mut Vec<UpdateNews>) {
        let now = (self.clock)();
        let running = running_updates(&self.runtime_dir, &self.data_dir);
        let names: HashSet<String> = running.iter().map(|r| r.database.clone()).collect();
        for r in running {
            let progress_started = r.progress.started;
            news.push(self.local(
                &r.database,
                NewsKind::Progress(ProgressReport {
                    progress: r.progress,
                    previous_entries: r.previous_entries,
                    now,
                }),
            ));
            let seen = self.seen.entry(r.database).or_insert(Seen {
                stop_requested: false,
                started: progress_started,
            });
            seen.started = progress_started;
        }
        // Ended without a child of ours to tell how: a stop we asked for
        // means cancelled; otherwise it counts as done only if the Index is
        // newer than the Update's start, else its outcome is unknown.
        let ours = self.active.as_ref().map(|a| a.database.clone());
        let gone: Vec<String> = self
            .seen
            .keys()
            .filter(|d| !names.contains(*d) && ours.as_ref() != Some(*d))
            .cloned()
            .collect();
        for database in gone {
            let Some(seen) = self.seen.remove(&database) else {
                continue;
            };
            let kind = if seen.stop_requested {
                NewsKind::Finished {
                    outcome: UpdateOutcome::Cancelled,
                    problem: None,
                    result: None,
                    now,
                }
            } else if self.index_newer_than(&database, seen.started) {
                NewsKind::Finished {
                    outcome: UpdateOutcome::Succeeded,
                    problem: None,
                    result: Some(self.result_of(&database, seen.started, now)),
                    now,
                }
            } else {
                NewsKind::failed(Some("the Update ended; its outcome is unknown".into()), now)
            };
            news.push(self.local(&database, kind));
        }
    }

    fn index_newer_than(&self, database: &str, started: SystemTime) -> bool {
        std::fs::metadata(locate64_core::index_path(&self.data_dir, database))
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified > started)
    }

    /// Now, by the host's clock.
    pub fn now(&self) -> SystemTime {
        (self.clock)()
    }
}

// ---------------------------------------------------------------- notices

/// Shows one notification per Update end, however many window models ask.
pub struct Notices {
    notifier: Box<dyn Notifier>,
    /// Ends the host announced and the ones already shown, per Server and Database.
    counts: HashMap<(Option<String>, String), (u64, u64)>,
}

impl Notices {
    pub fn new(notifier: Box<dyn Notifier>) -> Notices {
        Notices {
            notifier,
            counts: HashMap::new(),
        }
    }

    fn key(server: Option<&str>, database: &str) -> (Option<String>, String) {
        (server.map(normal_url), database.to_string())
    }

    /// A Resync left the end of this Database's Update unknown: no model's
    /// notify for it is shown.
    pub fn silence(&mut self, server: Option<&str>, database: &str) {
        let counts = self.counts.entry(Self::key(server, database)).or_default();
        counts.1 = counts.0;
    }

    /// Records the end of an Update (call for every `Finished` news). Two
    /// ends of one Database observed before either model asks collapse into
    /// one notification: the count is a high-water mark, not a queue.
    pub fn observe(&mut self, news: &UpdateNews) {
        if matches!(news.kind, NewsKind::Finished { .. }) {
            self.counts
                .entry(Self::key(news.server.as_deref(), &news.database))
                .or_default()
                .0 += 1;
        }
    }

    /// A model asked to notify: shows it unless that end was shown already.
    pub fn show(&mut self, server: Option<&str>, database: &str, outcome: UpdateOutcome) {
        let (seen, shown) = self.counts.entry(Self::key(server, database)).or_default();
        if *shown >= *seen {
            return;
        }
        *shown = *seen;
        self.notifier.notify(server, database, outcome);
    }
}

/// Desktop notifications of the running system.
pub struct DesktopNotifier;

impl Notifier for DesktopNotifier {
    fn notify(&self, server: Option<&str>, database: &str, outcome: UpdateOutcome) {
        // TODO(update-control/06): localised text with the other Update messages.
        let what = match outcome {
            UpdateOutcome::Succeeded => "finished",
            UpdateOutcome::Failed => "failed",
            UpdateOutcome::Cancelled => "was cancelled",
        };
        let place = server.map_or(String::new(), |s| format!(" on {s}"));
        let text = format!("Update of {database}{place} {what}");
        #[cfg(target_os = "linux")]
        {
            let _ = std::process::Command::new("notify-send")
                .args(["locate64", &text])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
        // TODO(update-control/06): macOS and Windows notifications.
        #[cfg(not(target_os = "linux"))]
        eprintln!("locate64-gui: {text}");
    }
}

// ----------------------------------------------------------- model events

/// The search-window event for `news`, given the Source of its Database.
pub fn search_event(news: &UpdateNews) -> Option<SearchWindowEvent> {
    let source = match &news.server {
        None => SourceId::new(news.database.as_str()),
        Some(url) => crate::server::server_source_id(url, &news.database),
    };
    Some(match &news.kind {
        NewsKind::Queued => SearchWindowEvent::UpdateQueued { source },
        NewsKind::Progress(report) => SearchWindowEvent::UpdateProgressReported {
            source,
            report: report.clone(),
        },
        NewsKind::Phase(phase) => SearchWindowEvent::UpdatePhaseReported {
            source,
            phase: *phase,
        },
        NewsKind::Finished { outcome, now, .. } => SearchWindowEvent::UpdateFinished {
            source,
            outcome: *outcome,
            now: *now,
        },
    })
}

/// The Settings event for `news`; the window ignores what it does not show.
pub fn settings_event(news: &UpdateNews) -> Option<SettingsWindowEvent> {
    let database = news.database.clone();
    match (&news.server, &news.kind) {
        (None, NewsKind::Progress(report)) => Some(SettingsWindowEvent::UpdateProgress {
            database,
            report: report.clone(),
        }),
        (
            None,
            NewsKind::Finished {
                outcome,
                problem,
                result,
                now,
            },
        ) => {
            let result = match outcome {
                UpdateOutcome::Succeeded => result.clone().ok_or(UpdateFailure::Failed {
                    problem: String::new(),
                }),
                UpdateOutcome::Cancelled => Err(UpdateFailure::Cancelled),
                UpdateOutcome::Failed => Err(UpdateFailure::Failed {
                    problem: problem.clone().unwrap_or_default(),
                }),
            };
            Some(SettingsWindowEvent::UpdateFinished {
                database,
                result,
                now: *now,
            })
        }
        (Some(server), NewsKind::Progress(report)) => {
            Some(SettingsWindowEvent::ServerUpdateDetailReceived {
                server: server.clone(),
                database,
                report: report.clone(),
            })
        }
        (Some(server), NewsKind::Finished { outcome, now, .. }) => {
            Some(SettingsWindowEvent::ServerUpdateFinished {
                server: server.clone(),
                database,
                outcome: *outcome,
                now: *now,
            })
        }
        _ => None,
    }
}

// ------------------------------------------------------------- the Server

/// A signed-in Server the host can control and watch.
#[derive(Clone)]
pub struct ServerLink {
    pub url: String,
    pub token: String,
}

/// Asks a Server to start (`POST`) or stop (`DELETE`) a Database's Update.
/// `Ok` also covers "already running" / "not running" (409): the events
/// that follow tell the truth.
pub fn server_update_call(
    transport: &dyn Transport,
    link: &ServerLink,
    database: &str,
    start: bool,
) -> Result<(), String> {
    let method = if start { Method::Post } else { Method::Delete };
    let path = format!("/api/v1/admin/databases/{database}/update");
    let request =
        Request::new(method, endpoint(&link.url, &path), SERVER_TIMEOUT).bearer(&link.token);
    match transport.send(&request)?.status {
        200..=299 | 409 => Ok(()),
        403 => Err("only the Admin may do that".to_string()),
        status => Err(format!("the Server answered {status}")),
    }
}

/// The news in one SSE data line of event `name`.
pub fn server_news(server: &str, name: &str, data: &str, now: SystemTime) -> Option<UpdateNews> {
    let json: Value = serde_json::from_str(data).ok()?;
    let database = json["database"].as_str()?.to_string();
    let phase_of = |v: &Value| match v.as_str()? {
        "scanning" => Some(UpdatePhase::Scanning),
        "building" => Some(UpdatePhase::Building),
        "writing" => Some(UpdatePhase::Writing),
        _ => None,
    };
    let finished = |outcome, problem: Option<String>| NewsKind::Finished {
        outcome,
        problem,
        result: None,
        now,
    };
    let kind = match name {
        "update_started" => NewsKind::Phase(UpdatePhase::Scanning),
        "update_progress" => NewsKind::Phase(phase_of(&json["phase"])?),
        "update_detail" => NewsKind::Progress(ProgressReport {
            progress: UpdateProgress {
                phase: phase_of(&json["phase"])?,
                files: json["files"].as_u64()?,
                folders: json["folders"].as_u64()?,
                bytes: json["bytes"].as_u64()?,
                errors: json["errors"].as_u64()?,
                recent_dir: json["recent_dir"].as_str()?.to_string(),
                started: UNIX_EPOCH + Duration::from_secs(json["started"].as_u64()?),
            },
            previous_entries: json["previous_entries"].as_u64(),
            now,
        }),
        "update_finished" => finished(UpdateOutcome::Succeeded, None),
        "update_failed" => finished(
            UpdateOutcome::Failed,
            json["error"].as_str().map(str::to_string),
        ),
        "update_cancelled" => finished(UpdateOutcome::Cancelled, None),
        _ => return None,
    };
    Some(UpdateNews {
        server: Some(server.to_string()),
        database,
        kind,
    })
}

/// Follows a Server's event stream, reconnecting after `pause` until
/// `cancel` fires (with `Last-Event-ID`, so missed events are replayed), and
/// hands everything the windows need to `sink`. Blocks.
pub fn watch_server_events(
    transport: &dyn Transport,
    link: &ServerLink,
    cancel: &CancelSignal,
    clock: &dyn Fn() -> SystemTime,
    pause: Duration,
    sink: &mut dyn FnMut(Announcement),
) {
    let mut last_id: Option<String> = None;
    // Databases the stream said are updating, as far as the host knows.
    let mut updating: HashSet<String> = HashSet::new();
    while !cancel.is_cancelled() {
        if let Ok(response) = transport.send(
            &Request::new(
                Method::Get,
                endpoint(&link.url, "/api/v1/user"),
                SERVER_TIMEOUT,
            )
            .bearer(&link.token),
        ) && response.status == 200
        {
            sink(Announcement::Admin {
                server: link.url.clone(),
                admin: response.body["is_admin"].as_bool().unwrap_or(false),
            });
        }
        let mut request = Request::new(
            Method::Get,
            endpoint(&link.url, "/api/v1/events"),
            SERVER_TIMEOUT,
        )
        .bearer(&link.token);
        if let Some(id) = &last_id {
            request = request.header("Last-Event-ID", id);
        }
        let mut event = String::new();
        let reply = transport.send_streaming(&request, cancel, &mut |line| {
            if let Some(id) = line.strip_prefix("id:") {
                last_id = Some(id.trim().to_string());
            } else if let Some(name) = line.strip_prefix("event:") {
                event = name.trim().to_string();
                if event == "resync" {
                    let mut settled: Vec<String> = updating.drain().collect();
                    settled.sort();
                    sink(Announcement::Resync {
                        server: link.url.clone(),
                        updating: settled,
                        now: clock(),
                    });
                }
            } else if let Some(data) = line.strip_prefix("data:")
                && let Some(news) = server_news(&link.url, &event, data.trim(), clock())
            {
                match &news.kind {
                    NewsKind::Finished { .. } => {
                        updating.remove(&news.database);
                    }
                    _ => {
                        updating.insert(news.database.clone());
                    }
                }
                sink(Announcement::Update(news));
            }
            true
        });
        if matches!(reply, Ok(StreamReply::Cancelled)) {
            return;
        }
        // A closed or refused stream: try again after a pause.
        if cancel.wait_timeout(pause) {
            return;
        }
    }
}

// ------------------------------------------------------------ the service

/// Where news goes: the windows' models, on the UI thread.
pub type NewsSink = Box<dyn Fn(Vec<Announcement>) + Send + Sync>;

/// Everything the GUI process shares about Updates.
pub struct UpdateService {
    host: Mutex<UpdateHost>,
    notices: Mutex<Notices>,
    transport: Arc<dyn Transport>,
    servers: Vec<ServerLink>,
    /// Each Server Source's Server and Database name.
    server_sources: HashMap<SourceId, (String, String)>,
    sink: NewsSink,
    cancel: CancelSignal,
}

static SERVICE: OnceLock<Arc<UpdateService>> = OnceLock::new();

/// Makes `service` the one the windows' hosts use.
pub fn install(service: Arc<UpdateService>) {
    let _ = SERVICE.set(service);
}

/// The installed service, if any.
pub fn service() -> Option<Arc<UpdateService>> {
    SERVICE.get().cloned()
}

impl UpdateService {
    pub fn new(
        host: UpdateHost,
        notifier: Box<dyn Notifier>,
        transport: Arc<dyn Transport>,
        servers: Vec<ServerLink>,
        server_sources: HashMap<SourceId, (String, String)>,
        sink: NewsSink,
    ) -> UpdateService {
        UpdateService {
            host: Mutex::new(host),
            notices: Mutex::new(Notices::new(notifier)),
            transport,
            servers,
            server_sources,
            sink,
            cancel: CancelSignal::default(),
        }
    }

    fn deliver(&self, news: Vec<Announcement>) {
        if news.is_empty() {
            return;
        }
        {
            let mut notices = self.notices.lock().unwrap();
            for n in &news {
                match n {
                    Announcement::Update(n) => notices.observe(n),
                    Announcement::Resync {
                        server, updating, ..
                    } => {
                        for database in updating {
                            notices.silence(Some(server), database);
                        }
                    }
                    Announcement::Admin { .. } => {}
                }
            }
        }
        (self.sink)(news);
    }

    fn deliver_news(&self, news: Vec<UpdateNews>) {
        self.deliver(news.into_iter().map(Announcement::Update).collect());
    }

    fn link(&self, server: &str) -> Option<&ServerLink> {
        let wanted = normal_url(server);
        self.servers.iter().find(|l| normal_url(&l.url) == wanted)
    }

    /// Starts the Update of a local Database.
    pub fn start_local(&self, database: &str) {
        let news = self.host.lock().unwrap().start(database);
        self.deliver_news(news);
        self.tick();
    }

    /// Stops (or dequeues) the Update of a local Database.
    pub fn stop_local(&self, database: &str) {
        let news = self.host.lock().unwrap().stop(database);
        self.deliver_news(news);
    }

    /// Starts the Update of a Source's Database. Blocks for a Server's call.
    pub fn start_source(&self, source: &SourceId) {
        self.source_call(source, true);
    }

    /// Stops the Update of a Source's Database. Blocks for a Server's call.
    pub fn stop_source(&self, source: &SourceId) {
        self.source_call(source, false);
    }

    fn source_call(&self, source: &SourceId, start: bool) {
        let Some((server, database)) = self.server_sources.get(source) else {
            if start {
                self.start_local(source.as_str());
            } else {
                self.stop_local(source.as_str());
            }
            return;
        };
        let Some(link) = self.link(server) else {
            return;
        };
        if let Err(problem) = server_update_call(self.transport.as_ref(), link, database, start)
            && start
        {
            let now = self.host.lock().unwrap().now();
            self.deliver_news(vec![UpdateNews {
                server: Some(server.clone()),
                database: database.clone(),
                kind: NewsKind::failed(Some(problem), now),
            }]);
        }
    }

    /// A model asked for a notification about `source`'s Update.
    pub fn notify_source(&self, source: &SourceId, server: Option<&str>, outcome: UpdateOutcome) {
        let database = self
            .server_sources
            .get(source)
            .map_or(source.as_str(), |(_, d)| d.as_str());
        self.notify(server, database, outcome);
    }

    /// A model asked for a notification.
    pub fn notify(&self, server: Option<&str>, database: &str, outcome: UpdateOutcome) {
        self.notices.lock().unwrap().show(server, database, outcome);
    }

    /// One look at the processes and the progress directory; returns how long
    /// to wait before the next.
    pub fn tick(&self) -> Duration {
        let (news, wait) = {
            let mut host = self.host.lock().unwrap();
            let news = host.poll();
            (news, host.poll_interval())
        };
        self.deliver_news(news);
        wait
    }

    /// Starts the threads that poll and follow the Servers' event streams.
    /// Production only.
    pub fn spawn_watchers(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            while !me.cancel.is_cancelled() {
                let wait = me.tick();
                if me.cancel.wait_timeout(wait) {
                    break;
                }
            }
        });
        for link in self.servers.clone() {
            let me = self.clone();
            std::thread::spawn(move || {
                let mut sink = |n: Announcement| me.deliver(vec![n]);
                let clock = || me.host.lock().unwrap().now();
                watch_server_events(
                    me.transport.as_ref(),
                    &link,
                    &me.cancel,
                    &clock,
                    RECONNECT_PAUSE,
                    &mut sink,
                );
            });
        }
    }
}
