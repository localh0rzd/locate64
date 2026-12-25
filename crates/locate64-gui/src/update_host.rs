//! The GUI host's side of Update control (update-control/05): runs local
//! Updates as `locate64 update` child processes, one at a time, watches the
//! runtime progress directory so Updates started elsewhere show up, and turns
//! all of it into model events. Processes, notifications and the clock sit
//! behind traits so this is testable without a scan, a window or a desktop.

use crate::clock::{Clock, SystemClock};
use crate::format::message_text;
use crate::server::{CancelSignal, Method, Request, StreamReply, Transport, endpoint};
use locate64_core::search_window::{SearchWindowEvent, SourceHealth, SourceId};
use locate64_core::settings_window::{
    PathError, ServerConfigPart, SettingsWindowEvent, UpdateFailure,
    UpdateResult as SettingsUpdateResult,
};
use locate64_core::{
    ProgressReport, UPDATE_CANCELLED_EXIT, UpdateOutcome, UpdatePhase, UpdateProgress, open_index,
    request_stop, running_updates,
};
use locate64_core::{normal_url, server_source_id};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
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
    /// The Server's event stream is alive: sent on its first line and again
    /// on each keepalive comment, so a Server that failed a search while the
    /// stream stayed open is reachable again at the next keepalive.
    Answered {
        server: String,
    },
    /// The Server finished an Update and a new Index version of `database` is
    /// in force: its Hits are old, and a Synced index of it is to be synced.
    IndexUpdated {
        server: String,
        database: String,
    },
    /// A local Database's stored Index is not the one the searcher opened:
    /// another process wrote it (`locate64 update`, the nightly timer). The
    /// searcher has opened it again; the Hits are old.
    LocalIndexChanged {
        database: String,
    },
    /// The Server's configuration changed (SSE `config_changed`): `part` is
    /// to be read again, whoever changed it.
    ConfigChanged {
        server: String,
        part: ServerConfigPart,
        database: Option<String>,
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
    /// The local Database whose stored Index a succeeded Update just
    /// replaced: a searcher holding the old one must open it again.
    pub fn replaced_local_index(&self) -> Option<&str> {
        match self {
            Announcement::Update(UpdateNews {
                server: None,
                database,
                kind:
                    NewsKind::Finished {
                        outcome: UpdateOutcome::Succeeded,
                        ..
                    },
            }) => Some(database),
            _ => None,
        }
    }

    /// The search-window events for it.
    pub fn search_events(&self) -> Vec<SearchWindowEvent> {
        match self {
            Announcement::Update(news) => search_event(news).into_iter().collect(),
            Announcement::Admin { server, admin } => vec![SearchWindowEvent::ServerAdminChanged {
                server: normal_url(server),
                admin: *admin,
            }],
            Announcement::ConfigChanged {
                server,
                part: ServerConfigPart::SavedSearches,
                ..
            } => vec![SearchWindowEvent::ServerSavedSearchesChanged {
                server: normal_url(server),
            }],
            Announcement::Answered { .. } | Announcement::ConfigChanged { .. } => Vec::new(),
            Announcement::IndexUpdated { server, database } => {
                vec![SearchWindowEvent::IndexUpdated {
                    source: server_source_id(server, database),
                }]
            }
            Announcement::LocalIndexChanged { database } => {
                vec![SearchWindowEvent::IndexUpdated {
                    source: SourceId::new(database),
                }]
            }
            // The row goes idle; whether it ended well is unknown, and no
            // notification follows because the host announced no end.
            Announcement::Resync {
                server,
                updating,
                now,
            } => updating
                .iter()
                .map(|database| SearchWindowEvent::UpdateFinished {
                    source: server_source_id(server, database),
                    outcome: UpdateOutcome::Cancelled,
                    now: *now,
                })
                .collect(),
        }
    }

    /// The Sources that are reachable because of it: the Server answered, as
    /// `Admin` (its `/user` returned 200) and `Answered` (its event stream
    /// delivered its first line or a keepalive) both prove, so each of its
    /// Sources in `targets` (`ServerSearcher::update_targets`) is reachable
    /// again, whether it was down at start-up or failed a search since.
    pub fn health_events(
        &self,
        targets: &HashMap<SourceId, (String, String)>,
    ) -> Vec<SearchWindowEvent> {
        let (Announcement::Admin { server, .. } | Announcement::Answered { server }) = self else {
            return Vec::new();
        };
        let server = normal_url(server);
        let mut sources: Vec<&SourceId> = targets
            .iter()
            .filter(|(_, (url, _))| normal_url(url) == server)
            .map(|(id, _)| id)
            .collect();
        sources.sort_by_key(|id| id.as_str());
        sources
            .into_iter()
            .map(|source| SearchWindowEvent::SourceHealthChanged {
                source: source.clone(),
                health: SourceHealth::Reachable,
            })
            .collect()
    }

    /// The Settings events for it.
    pub fn settings_events(&self) -> Vec<SettingsWindowEvent> {
        match self {
            Announcement::Update(news) => settings_event(news).into_iter().collect(),
            Announcement::Admin { .. }
            | Announcement::Answered { .. }
            | Announcement::LocalIndexChanged { .. }
            | Announcement::IndexUpdated { .. } => Vec::new(),
            Announcement::ConfigChanged {
                server,
                part,
                database,
            } => vec![SettingsWindowEvent::ServerConfigChanged {
                server: normal_url(server),
                part: *part,
                database: database.clone(),
            }],
            // missed events may have changed anything: every part is read again
            Announcement::Resync { server, now, .. } => {
                let mut events = vec![SettingsWindowEvent::ServerUpdateProgressRequested {
                    server: server.clone(),
                    now: *now,
                }];
                events.extend(
                    [
                        ServerConfigPart::Databases,
                        ServerConfigPart::Users,
                        ServerConfigPart::Access,
                        ServerConfigPart::WebLinks,
                        ServerConfigPart::Settings,
                    ]
                    .map(|part| SettingsWindowEvent::ServerConfigChanged {
                        server: normal_url(server),
                        part,
                        database: None,
                    }),
                );
                events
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

    /// The paths the Update could not scan, once it has ended (the CLI lists
    /// them on its stderr). A child that cannot tell has none.
    fn path_errors(&mut self) -> PathErrors {
        PathErrors::default()
    }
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

/// The per-path errors of one Update: the first few and how many more there were.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathErrors {
    pub listed: Vec<PathError>,
    /// Errors beyond `listed`, counted but not kept.
    pub omitted: u64,
}

/// At most this many per-path error lines are kept from a child.
const MAX_PATH_ERRORS: usize = 200;

struct OsChild {
    child: std::process::Child,
    /// Reads the child's stderr to its end.
    stderr: Option<std::thread::JoinHandle<PathErrors>>,
}

impl UpdateChild for OsChild {
    fn try_wait(&mut self) -> io::Result<Option<ChildExit>> {
        Ok(self.child.try_wait()?.map(|s| ChildExit { code: s.code() }))
    }

    fn path_errors(&mut self) -> PathErrors {
        self.stderr
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

/// The per-path errors in the stderr of `locate64 update`: its lines of the
/// form `  <path>: <message>` (two spaces). Every one is counted, only the
/// first `MAX_PATH_ERRORS` are kept.
pub fn read_path_errors(mut reader: impl io::BufRead) -> PathErrors {
    let mut out = PathErrors::default();
    let mut line = Vec::new();
    loop {
        line.clear();
        if !matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        let Some((path, message)) =
            locate64_core::parse_path_error_line(text.trim_end_matches(['\n', '\r']))
        else {
            continue;
        };
        if out.listed.len() < MAX_PATH_ERRORS {
            out.listed.push(PathError {
                path: path.to_string(),
                message: message.to_string(),
            });
        } else {
            out.omitted += 1;
        }
    }
    out
}

/// `read_path_errors` of a string.
pub fn parse_path_errors(stderr: &str) -> PathErrors {
    read_path_errors(stderr.as_bytes())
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
            .stderr(std::process::Stdio::piped());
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
        let mut child = command.spawn()?;
        // Read to the end on a thread, so a chatty child never blocks on a
        // full pipe; only the first lines are kept, all are counted.
        let stderr = child.stderr.take().map(|pipe| {
            std::thread::spawn(move || read_path_errors(std::io::BufReader::new(pipe)))
        });
        Ok(Box::new(OsChild { child, stderr }))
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
            database,
            started,
            mut child,
            ..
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
        let result = (outcome == UpdateOutcome::Succeeded)
            .then(|| self.result_of(&database, started, now, child.path_errors()));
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
        errors: PathErrors,
    ) -> SettingsUpdateResult {
        let index = open_index(&self.data_dir, database).ok();
        SettingsUpdateResult {
            finished_at: now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            entries: index.as_ref().map_or(0, |i| i.len() as u64),
            duration_ms: now
                .duration_since(started)
                .map_or(0, |d| d.as_millis() as u64),
            errors: errors.listed,
            omitted_errors: errors.omitted,
            index_version: index.as_ref().map(|i| i.version()),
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
        // newer than the Update's start (even after a stop that came too
        // late), else its outcome is unknown.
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
            let kind = if self.index_newer_than(&database, seen.started) {
                NewsKind::Finished {
                    outcome: UpdateOutcome::Succeeded,
                    problem: None,
                    result: Some(self.result_of(
                        &database,
                        seen.started,
                        now,
                        PathErrors::default(),
                    )),
                    now,
                }
            } else if seen.stop_requested {
                NewsKind::Finished {
                    outcome: UpdateOutcome::Cancelled,
                    problem: None,
                    result: None,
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

/// The text of the desktop notification for an Update's end.
pub fn notification_text(server: Option<&str>, database: &str, outcome: UpdateOutcome) -> String {
    use locate64_core::search_window::{Message, MessageArg};
    let mut args = vec![("database", MessageArg::Text(database.to_string()))];
    if let Some(s) = server {
        args.push(("server", MessageArg::Text(s.to_string())));
    }
    message_text(&Message {
        id: match (outcome, server.is_some()) {
            (UpdateOutcome::Succeeded, false) => "update-notify-succeeded",
            (UpdateOutcome::Succeeded, true) => "update-notify-succeeded-server",
            (UpdateOutcome::Failed, false) => "update-notify-failed",
            (UpdateOutcome::Failed, true) => "update-notify-failed-server",
            (UpdateOutcome::Cancelled, false) => "update-notify-cancelled",
            (UpdateOutcome::Cancelled, true) => "update-notify-cancelled-server",
        },
        args,
    })
}

/// `osascript` arguments that show `text`; the text is an argument of the
/// script, never part of its source.
pub fn macos_notify_args(text: &str) -> Vec<String> {
    [
        "-e",
        "on run argv",
        "-e",
        "display notification (item 1 of argv) with title \"locate64\"",
        "-e",
        "end run",
        text,
    ]
    .map(String::from)
    .to_vec()
}

/// A PowerShell script that shows a toast with the text of the environment
/// variable it names, and that variable: the text never enters the script.
pub fn windows_notify_script(text: &str) -> (String, (&'static str, String)) {
    let script = "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
$xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent('ToastText02'); \
$nodes = $xml.GetElementsByTagName('text'); \
$nodes.Item(0).AppendChild($xml.CreateTextNode('locate64')) | Out-Null; \
$nodes.Item(1).AppendChild($xml.CreateTextNode($env:LOCATE64_NOTIFY_TEXT)) | Out-Null; \
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($toast)";
    (
        script.to_string(),
        ("LOCATE64_NOTIFY_TEXT", text.to_string()),
    )
}

/// Desktop notifications of the running system: `notify-send` on Linux,
/// `osascript` on macOS, a PowerShell toast on Windows.
pub struct DesktopNotifier;

impl Notifier for DesktopNotifier {
    fn notify(&self, server: Option<&str>, database: &str, outcome: UpdateOutcome) {
        let text = notification_text(server, database, outcome);
        #[cfg(target_os = "linux")]
        let command = {
            let mut c = std::process::Command::new("notify-send");
            c.args(["locate64", &text]);
            Some(c)
        };
        #[cfg(target_os = "macos")]
        let command = {
            let mut c = std::process::Command::new("osascript");
            c.args(macos_notify_args(&text));
            Some(c)
        };
        #[cfg(windows)]
        let command = {
            let (script, (name, value)) = windows_notify_script(&text);
            let mut c = std::process::Command::new("powershell");
            c.args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .env(name, value);
            std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
            Some(c)
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let command: Option<std::process::Command> = None;
        match command {
            Some(mut c) => {
                let child = c
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                // Wait for it on a short thread, so it never stays a zombie.
                if let Ok(mut child) = child {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                }
            }
            None => tracing::info!("{text}"),
        }
    }
}

// ----------------------------------------------------------- model events

/// The search-window event for `news`, given the Source of its Database.
pub fn search_event(news: &UpdateNews) -> Option<SearchWindowEvent> {
    let source = match &news.server {
        None => SourceId::new(news.database.as_str()),
        Some(url) => server_source_id(url, &news.database),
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

/// A Server the host can control and watch: one signed in to, or a Guest
/// Server (empty token).
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// An Update snapshot as the Server sends it (`update_detail`, and a
/// Database's `update_progress` in the Databases list); `now` is the clock it
/// is read by.
pub(crate) fn progress_report(json: &Value, now: SystemTime) -> Option<ProgressReport> {
    let phase = match json["phase"].as_str()? {
        "scanning" => UpdatePhase::Scanning,
        "building" => UpdatePhase::Building,
        "writing" => UpdatePhase::Writing,
        _ => return None,
    };
    Some(ProgressReport {
        progress: UpdateProgress {
            phase,
            files: json["files"].as_u64()?,
            folders: json["folders"].as_u64()?,
            bytes: json["bytes"].as_u64()?,
            errors: json["errors"].as_u64()?,
            recent_dir: json["recent_dir"].as_str()?.to_string(),
            started: UNIX_EPOCH + Duration::from_secs(json["started"].as_u64()?),
        },
        previous_entries: json["previous_entries"].as_u64(),
        now,
    })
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
        "update_detail" => NewsKind::Progress(progress_report(&json, now)?),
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

/// The Database named by the data of an `index_updated` event.
fn index_updated_database(data: &str) -> Option<String> {
    let json: Value = serde_json::from_str(data).ok()?;
    Some(json["database"].as_str()?.to_string())
}

/// The part and Database named by the data of a `config_changed` event.
fn config_changed_data(data: &str) -> Option<(ServerConfigPart, Option<String>)> {
    let json: Value = serde_json::from_str(data).ok()?;
    let part = match json["part"].as_str()? {
        "databases" => ServerConfigPart::Databases,
        "users" => ServerConfigPart::Users,
        "access" => ServerConfigPart::Access,
        "web_links" => ServerConfigPart::WebLinks,
        "settings" => ServerConfigPart::Settings,
        "saved_searches" => ServerConfigPart::SavedSearches,
        _ => return None,
    };
    Some((part, json["database"].as_str().map(str::to_string)))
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
        let mut answered = false;
        let reply = transport.send_streaming(&request, cancel, &mut |line| {
            // the first line, and each keepalive comment: the Server still answers
            if !std::mem::replace(&mut answered, true) || line.starts_with(':') {
                sink(Announcement::Answered {
                    server: link.url.clone(),
                });
            }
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
                && event == "config_changed"
            {
                if let Some((part, database)) = config_changed_data(data.trim()) {
                    sink(Announcement::ConfigChanged {
                        server: link.url.clone(),
                        part,
                        database,
                    });
                }
            } else if let Some(data) = line.strip_prefix("data:")
                && event == "index_updated"
            {
                if let Some(database) = index_updated_database(data.trim()) {
                    sink(Announcement::IndexUpdated {
                        server: link.url.clone(),
                        database,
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

/// Which local Databases had their Index replaced from outside since the last
/// look (and opened it again): see [`UpdateService::with_local_index_watch`].
pub type LocalIndexWatch = Arc<dyn Fn() -> Vec<String> + Send + Sync>;
/// Where news goes: the windows' models, on the UI thread.
pub type NewsSink = Box<dyn Fn(Vec<Announcement>) + Send + Sync>;

/// Everything the GUI process shares about Updates.
pub struct UpdateService {
    host: Mutex<UpdateHost>,
    notices: Mutex<Notices>,
    transport: Arc<dyn Transport>,
    /// The Servers followed, each with the signal that ends its watcher.
    servers: Mutex<Vec<(ServerLink, CancelSignal)>>,
    /// The watchers are running (`spawn_watchers` was called): a Server
    /// added later gets one at once.
    watching: std::sync::atomic::AtomicBool,
    /// Each Server Source's Server and Database name.
    server_sources: Mutex<HashMap<SourceId, (String, String)>>,
    sink: NewsSink,
    /// Opens again the local Indexes another process replaced and names
    /// their Databases; asked at every look, beside the progress directory.
    local_indexes: Option<LocalIndexWatch>,
    cancel: CancelSignal,
    /// Set when the watcher should poll now, not when its sleep ends.
    wake: Mutex<bool>,
    woken: Condvar,
    /// The time the watcher's pauses are counted in.
    clock: Arc<dyn Clock>,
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
            servers: Mutex::new(
                servers
                    .into_iter()
                    .map(|link| (link, CancelSignal::default()))
                    .collect(),
            ),
            watching: std::sync::atomic::AtomicBool::new(false),
            server_sources: Mutex::new(server_sources),
            sink,
            local_indexes: None,
            cancel: CancelSignal::default(),
            wake: Mutex::new(false),
            woken: Condvar::new(),
            clock: Arc::new(SystemClock),
        }
    }

    /// The same service with the watcher's pauses counted on `clock`.
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> UpdateService {
        self.clock = clock;
        self
    }

    /// At every look, `watch` is asked which local Databases had their Index
    /// replaced from outside; each is announced as `LocalIndexChanged`.
    pub fn with_local_index_watch(mut self, watch: LocalIndexWatch) -> UpdateService {
        self.local_indexes = Some(watch);
        self
    }

    /// The Server Sources are these now (a Server's Databases changed).
    pub fn set_server_sources(&self, sources: HashMap<SourceId, (String, String)>) {
        *self.server_sources.lock().unwrap() = sources;
    }

    fn server_source(&self, source: &SourceId) -> Option<(String, String)> {
        self.server_sources.lock().unwrap().get(source).cloned()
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
                    Announcement::Admin { .. }
                    | Announcement::Answered { .. }
                    | Announcement::ConfigChanged { .. }
                    | Announcement::LocalIndexChanged { .. }
                    | Announcement::IndexUpdated { .. } => {}
                }
            }
        }
        (self.sink)(news);
    }

    fn deliver_news(&self, news: Vec<UpdateNews>) {
        self.deliver(news.into_iter().map(Announcement::Update).collect());
    }

    fn link(&self, server: &str) -> Option<ServerLink> {
        let wanted = normal_url(server);
        self.servers
            .lock()
            .unwrap()
            .iter()
            .find(|(l, _)| normal_url(&l.url) == wanted)
            .map(|(l, _)| l.clone())
    }

    /// The Servers followed are `links` now, with these Server Sources (a
    /// Server signed in to, removed or signed in again): a Server that stays
    /// with the same token keeps its watcher, a gone one's watcher ends, a
    /// new one's starts at once when the watchers run.
    pub fn set_servers(
        self: &Arc<Self>,
        links: Vec<ServerLink>,
        sources: HashMap<SourceId, (String, String)>,
    ) {
        let mut started = Vec::new();
        {
            let mut servers = self.servers.lock().unwrap();
            let before = std::mem::take(&mut *servers);
            let mut stale = Vec::new();
            for (link, cancel) in before {
                if links.contains(&link) {
                    servers.push((link, cancel));
                } else {
                    stale.push(cancel);
                }
            }
            for link in links {
                if !servers.iter().any(|(l, _)| *l == link) {
                    let cancel = CancelSignal::default();
                    // after `shutdown` nothing may start that nothing ends
                    if self.cancel.is_cancelled() {
                        cancel.cancel();
                    }
                    started.push((link.clone(), cancel.clone()));
                    servers.push((link, cancel));
                }
            }
            for cancel in stale {
                cancel.cancel();
            }
        }
        self.set_server_sources(sources);
        if self.watching.load(std::sync::atomic::Ordering::SeqCst) {
            for (link, cancel) in started.into_iter().filter(|(_, c)| !c.is_cancelled()) {
                self.watch(link, cancel);
            }
        }
    }

    /// Starts the Update of a local Database.
    pub fn start_local(&self, database: &str) {
        let news = self.host.lock().unwrap().start(database);
        self.deliver_news(news);
        self.tick();
        // The watcher sleeps for the idle interval it chose before this
        // Update existed; it must look at the progress files soon.
        *self.wake.lock().unwrap() = true;
        self.woken.notify_all();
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
        let Some((server, database)) = self.server_source(source) else {
            if start {
                self.start_local(source.as_str());
            } else {
                self.stop_local(source.as_str());
            }
            return;
        };
        let Some(link) = self.link(&server) else {
            return;
        };
        if let Err(problem) = server_update_call(self.transport.as_ref(), &link, &database, start)
            && start
        {
            let now = self.host.lock().unwrap().now();
            self.deliver_news(vec![UpdateNews {
                server: Some(server),
                database,
                kind: NewsKind::failed(Some(problem), now),
            }]);
        }
    }

    /// A model asked for a notification about `source`'s Update.
    pub fn notify_source(&self, source: &SourceId, server: Option<&str>, outcome: UpdateOutcome) {
        let database = self
            .server_source(source)
            .map_or_else(|| source.as_str().to_string(), |(_, d)| d);
        self.notify(server, &database, outcome);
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
        let mut announced: Vec<Announcement> = Vec::new();
        if let Some(watch) = &self.local_indexes {
            // A replaced Index is announced before the news of the same look: when an Update
            // ends in it, the window searches on the replacement and the end then skips its own
            // search, so a replacement that came in with the end is never missed.
            announced.extend(
                watch()
                    .into_iter()
                    .map(|database| Announcement::LocalIndexChanged { database }),
            );
        }
        announced.extend(news.into_iter().map(Announcement::Update));
        let news = announced;
        self.deliver(news);
        wait
    }

    /// Ends the watchers: their sleep stops at once.
    pub fn shutdown(&self) {
        self.cancel.cancel();
        for (_, cancel) in self.servers.lock().unwrap().iter() {
            cancel.cancel();
        }
        *self.wake.lock().unwrap() = true;
        self.woken.notify_all();
    }

    /// Sleeps for `wait` or until an Update is started, whichever is first;
    /// true if the service was cancelled meanwhile.
    pub fn pause(&self, wait: Duration) -> bool {
        let end = self.clock.now() + wait;
        let mut woken = self.wake.lock().unwrap();
        loop {
            if self.cancel.is_cancelled() {
                return true;
            }
            if std::mem::take(&mut *woken) {
                return false;
            }
            let left = end.saturating_duration_since(self.clock.now());
            if left.is_zero() {
                return false;
            }
            woken = self
                .woken
                .wait_timeout(woken, self.clock.real_wait(left))
                .unwrap()
                .0;
        }
    }

    /// Starts the threads that poll and follow the Servers' event streams.
    /// Production only.
    pub fn spawn_watchers(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            while !me.cancel.is_cancelled() {
                let wait = me.tick();
                if me.pause(wait) {
                    break;
                }
            }
        });
        self.watching
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let servers = self.servers.lock().unwrap().clone();
        for (link, cancel) in servers {
            self.watch(link, cancel);
        }
    }

    /// Follows `link`'s event stream on a thread of its own until `cancel`
    /// (or the service) ends it.
    fn watch(self: &Arc<Self>, link: ServerLink, cancel: CancelSignal) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut sink = |n: Announcement| me.deliver(vec![n]);
            let clock = || me.host.lock().unwrap().now();
            watch_server_events(
                me.transport.as_ref(),
                &link,
                &cancel,
                &clock,
                RECONNECT_PAUSE,
                &mut sink,
            );
        });
    }
}
