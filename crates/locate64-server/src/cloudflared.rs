//! Runs `cloudflared` for the Tunnel (ADR 0018, spec "cloudflared").
//!
//! One supervisor task per Server: once the Admin has a password and the
//! tunnel port listens, it runs `cloudflared tunnel --no-autoupdate --metrics
//! 127.0.0.1:<port> [--output json] run`, with the token only in the child's
//! environment, watches it, and starts it again after a growing delay when it
//! is missing or exits. Whether it is connected comes from the child's
//! `/ready` endpoint on that metrics port (200 with `readyConnections >= 1`);
//! its log lines are read from its output and the warnings and errors passed
//! on. Whatever it does, the Server goes on serving.
//!
//! The tunnel port is taken here too, and tried again with the same delays
//! when it is taken by somebody else.
//!
//! Do not run `Supervisor::run` (or anything that starts the child) from
//! `spawn_blocking` or `block_in_place`: on Linux the child is killed by the
//! parent-death signal (`PR_SET_PDEATHSIG`), which fires when the *thread*
//! that forked it ends, not the process, and a blocking-pool thread ends
//! after a few idle seconds. A task of the runtime's workers lives as long
//! as the Server.
use crate::api::AppState;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The first delay before a new try.
const FIRST_DELAY: u64 = 1;
/// The longest delay between tries.
const LONGEST_DELAY: u64 = 300;
/// A run this long (by the Server's clock) starts the delays over.
const RESET_AFTER: u64 = 600;
/// `--output json` needs cloudflared 2025.6.1.
const JSON_FROM: (u32, u32, u32) = (2025, 6, 1);

/// Which `cloudflared` the Server runs.
#[derive(Clone, Debug)]
pub struct CloudflaredSettings {
    /// A path, or a name looked up in `PATH`.
    pub path: String,
    /// How often the Server asks cloudflared whether it is connected.
    #[doc(hidden)]
    pub status_poll: Duration,
}

impl Default for CloudflaredSettings {
    fn default() -> Self {
        CloudflaredSettings {
            path: "cloudflared".to_string(),
            status_poll: Duration::from_secs(5),
        }
    }
}

/// What the Tunnel is doing (shown to the Admin by `GET /api/v1/admin/tunnel`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum TunnelState {
    /// No tunnel token.
    #[default]
    Off,
    WaitingForAdminPassword,
    Connecting,
    Connected,
    Failed {
        /// What went wrong last.
        error: String,
        /// Unix seconds (the Server's clock) of the next try; `None` when
        /// there is none.
        retry_at: Option<u64>,
    },
}

impl TunnelState {
    /// The state's name in the API.
    pub fn name(&self) -> &'static str {
        match self {
            TunnelState::Off => "off",
            TunnelState::WaitingForAdminPassword => "waiting_for_admin_password",
            TunnelState::Connecting => "connecting",
            TunnelState::Connected => "connected",
            TunnelState::Failed { .. } => "failed",
        }
    }
}

/// The one status value, written by the supervisor and read by whoever shows it.
#[derive(Default)]
pub(crate) struct TunnelStatus(Mutex<TunnelState>);

impl TunnelStatus {
    pub(crate) fn get(&self) -> TunnelState {
        self.0.lock().unwrap().clone()
    }

    /// Returns whether the state changed.
    pub(crate) fn set(&self, state: TunnelState) -> bool {
        let mut now = self.0.lock().unwrap();
        let changed = *now != state;
        *now = state;
        changed
    }

    /// Sets `connected` or `connecting` while the child runs, unless the
    /// state is something else by now.
    /// Returns whether the state changed.
    pub(crate) fn set_if_running(&self, connected: bool) -> bool {
        let mut state = self.0.lock().unwrap();
        if !matches!(*state, TunnelState::Connecting | TunnelState::Connected) {
            return false;
        }
        let next = if connected {
            TunnelState::Connected
        } else {
            TunnelState::Connecting
        };
        std::mem::replace(&mut *state, next.clone()) != next
    }
}

/// The tunnel port's listener once it is taken: its address and the task
/// serving it. Shared by the Server and the supervisor.
#[derive(Default)]
pub(crate) struct TunnelPort {
    addr: Mutex<Option<SocketAddr>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    abort: Mutex<Option<tokio::task::AbortHandle>>,
}

impl TunnelPort {
    pub(crate) fn addr(&self) -> Option<SocketAddr> {
        *self.addr.lock().unwrap()
    }

    /// Records the listener's address and the task serving on it.
    pub(crate) fn install(&self, addr: SocketAddr, task: tokio::task::JoinHandle<()>) {
        *self.abort.lock().unwrap() = Some(task.abort_handle());
        *self.task.lock().unwrap() = Some(task);
        *self.addr.lock().unwrap() = Some(addr);
    }

    /// Waits for the serving task to end. Dropping this future leaves the
    /// task running, but `abort` still reaches it.
    pub(crate) async fn finished(&self) {
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    pub(crate) fn abort(&self) {
        if let Some(task) = &*self.abort.lock().unwrap() {
            task.abort();
        }
    }
}

/// What the last warning and the last error line of the child said; the
/// error is preferred in a failure's text.
#[derive(Default)]
struct LastLines {
    error: Option<String>,
    warning: Option<String>,
}

impl LastLines {
    fn take(&mut self) -> Option<String> {
        let (error, warning) = (self.error.take(), self.warning.take());
        error.or(warning)
    }
}

/// Everything the supervisor needs.
pub(crate) struct Supervisor {
    pub app: Arc<AppState>,
    pub token: String,
    pub settings: CloudflaredSettings,
    /// How long a stop signal may take before the child is killed.
    pub grace: Duration,
    /// Turns true when the Server shuts down.
    pub stopped: tokio::sync::watch::Receiver<bool>,
    pub port: Arc<TunnelPort>,
    pub bind: SocketAddr,
    /// The app as the tunnel port serves it.
    pub tunnel_app: axum::Router,
}

/// How a run of the child ended.
enum Ended {
    Exited(String),
    Stopped,
}

impl Supervisor {
    /// Takes the tunnel port and serves on it, unless that is done or the
    /// Server is stopping.
    pub(crate) async fn listen(&self) -> std::io::Result<()> {
        if self.port.addr().is_some() || *self.stopped.borrow() {
            return Ok(());
        }
        let listener = tokio::net::TcpListener::bind(self.bind).await?;
        let addr = listener.local_addr()?;
        let task = crate::task::spawn(crate::serve::run(
            listener,
            None,
            self.tunnel_app.clone(),
            self.stopped.clone(),
        ));
        self.port.install(addr, task);
        Ok(())
    }

    pub(crate) async fn run(mut self) {
        if !self.wait_for_admin_password().await {
            return;
        }
        let mut next_delay = FIRST_DELAY;
        loop {
            let started = self.app.clock.now();
            self.app.set_tunnel_state(TunnelState::Connecting);
            let last_error = Arc::new(Mutex::new(LastLines::default()));
            let failure = match self.run_once(&last_error).await {
                Ok(Ended::Stopped) => return,
                Ok(Ended::Exited(how)) => match last_error.lock().unwrap().take() {
                    Some(line) => format!("cloudflared exited ({how}): {line}"),
                    None => format!("cloudflared exited ({how})"),
                },
                Err(problem) => problem,
            };
            let now = self.app.clock.now();
            if now.saturating_sub(started) >= RESET_AFTER {
                next_delay = FIRST_DELAY;
            }
            let delay = next_delay;
            next_delay = (next_delay * 2).min(LONGEST_DELAY);
            tracing::error!("{failure}; trying again in {delay} s");
            self.app.set_tunnel_state(TunnelState::Failed {
                error: failure,
                retry_at: Some(now + delay),
            });
            let retry = self.app.clock.wait_until(now + delay);
            tokio::select! {
                () = retry => {}
                () = stop_requested(&mut self.stopped) => return,
            }
        }
    }

    /// Returns `false` when the Server stopped first.
    async fn wait_for_admin_password(&mut self) -> bool {
        let mut said = false;
        let mut delay = FIRST_DELAY;
        loop {
            // a permit left by a password set meanwhile ends the wait at once
            let set = self.app.admin_password_set.notified();
            if self.app.store.admin_has_password().unwrap_or(false) {
                return true;
            }
            self.app
                .set_tunnel_state(TunnelState::WaitingForAdminPassword);
            if !std::mem::replace(&mut said, true) {
                tracing::warn!(
                    "the Tunnel waits for the Admin password: cloudflared starts as soon as it is set, so that the first-run setup is never on the internet",
                );
            }
            // a taken tunnel port is tried again meanwhile
            let retry = if self.port.addr().is_some() {
                None
            } else if let Err(e) = self.listen().await {
                let now = self.app.clock.now();
                tracing::error!(
                    "cannot listen on the tunnel port {}: {e}; trying again in {delay} s",
                    self.bind
                );
                let wait = self.app.clock.wait_until(now + delay);
                delay = (delay * 2).min(LONGEST_DELAY);
                Some(wait)
            } else {
                None
            };
            tokio::select! {
                () = set => {}
                () = async {
                    match retry {
                        Some(wait) => wait.await,
                        None => std::future::pending().await,
                    }
                } => {}
                () = stop_requested(&mut self.stopped) => return false,
            }
        }
    }

    /// Starts the child and watches it until it exits or the Server stops.
    /// `Err` is a failure to start.
    async fn run_once(&mut self, last_error: &Arc<Mutex<LastLines>>) -> Result<Ended, String> {
        self.listen()
            .await
            .map_err(|e| format!("cannot listen on the tunnel port {}: {e}", self.bind))?;
        let program = find_program(&self.settings.path)?;
        let json = tokio::select! {
            json = supports_json(&program) => json,
            () = stop_requested(&mut self.stopped) => return Ok(Ended::Stopped),
        };
        // no start after a stop
        if *self.stopped.borrow() {
            return Ok(Ended::Stopped);
        }
        let port =
            free_port().map_err(|e| format!("no free port for cloudflared's metrics: {e}"))?;
        let mut args: Vec<String> = ["tunnel", "--no-autoupdate", "--metrics"]
            .map(str::to_string)
            .into();
        args.push(format!("127.0.0.1:{port}"));
        if json {
            args.extend(["--output".to_string(), "json".to_string()]);
        }
        // cloudflared drains requests for as long as the Server's grace
        let grace = self.grace;
        let seconds = grace.as_secs() + u64::from(grace.subsec_nanos() > 0);
        args.extend(["--grace-period".to_string(), format!("{seconds}s")]);
        args.push("run".to_string());
        #[allow(unused_mut)]
        let mut std_command = command(&program, &args, Some(&self.token));
        // started suspended, put in the Job Object, and only then resumed
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
            std_command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        }
        let mut child = tokio::process::Command::from(std_command)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                format!(
                    "cannot start cloudflared ({}): {e}; {CLOUDFLARED_PATH_HINT}",
                    program.display()
                )
            })?;
        let _guard = tie_to_server(&child)
            .map_err(|e| format!("cannot keep cloudflared from outliving the Server: {e}"))?;
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(crate::task::spawn(log_output(
                out,
                self.token.clone(),
                last_error.clone(),
            )));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(crate::task::spawn(log_output(
                err,
                self.token.clone(),
                last_error.clone(),
            )));
        }
        tracing::info!("cloudflared started (process {})", child.id().unwrap_or(0));
        let mut tick = tokio::time::interval(self.settings.status_poll);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let ended = loop {
            tokio::select! {
                status = child.wait() => {
                    break Ended::Exited(match status {
                        Ok(status) => status.to_string(),
                        Err(e) => e.to_string(),
                    });
                }
                _ = tick.tick() => {
                    self.app.set_tunnel_running(is_ready(port).await);
                }
                () = stop_requested(&mut self.stopped) => {
                    stop_child(&mut child, self.grace).await;
                    break Ended::Stopped;
                }
            }
        };
        // the last lines the child wrote come before what we say about its end
        for reader in readers {
            let abort = reader.abort_handle();
            if tokio::time::timeout(Duration::from_secs(1), reader)
                .await
                .is_err()
            {
                abort.abort();
            }
        }
        Ok(ended)
    }
}

/// Completes when the Server shuts down (or is gone).
async fn stop_requested(stopped: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = stopped.wait_for(|stop| *stop).await;
}

/// What to do when cloudflared cannot be found or started.
const CLOUDFLARED_PATH_HINT: &str = "install it where the Server's PATH finds it, or set `cloudflared_path = \"...\"` in the seed file (LOCATE64_CLOUDFLARED_PATH)";

/// The executable `setting` names. On Windows the name is left to the
/// system, which searches `PATH` and adds `.exe`.
fn find_program(setting: &str) -> Result<PathBuf, String> {
    find_program_in(setting, std::env::var_os("PATH"))
}

fn find_program_in(setting: &str, search: Option<std::ffi::OsString>) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let _ = search;
        Ok(PathBuf::from(setting))
    }
    #[cfg(not(windows))]
    {
        let searched = match (&search, setting.contains('/')) {
            (_, true) => String::new(),
            (Some(path), false) => format!(" (the Server's PATH: {})", path.to_string_lossy()),
            (None, false) => " (the Server has no PATH)".to_string(),
        };
        crate::subprocess::resolve(setting, search).ok_or_else(|| {
            format!(
                "cloudflared not found: `{setting}` is not an executable file{searched}; {CLOUDFLARED_PATH_HINT}"
            )
        })
    }
}

/// What the child needs to run, and nothing else of the Server's
/// environment: the Server's own secrets (the Admin password, OIDC secrets)
/// stay out. The token is set by `command`.
const FORWARDED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    // Windows needs these to run a program at all
    "SystemRoot",
    "SystemDrive",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "ProgramData",
];

/// The command line of the child. The token goes in `TUNNEL_TOKEN`, never
/// in the arguments. On Linux the child gets SIGKILL when the Server's
/// thread that started it dies (so when the Server is killed).
///
/// The parent-death signal fires when the *thread* that forked ends, not the
/// process: the child must be started from a thread that lives as long as
/// the Server, which a task of the runtime's workers does.
fn command(program: &Path, args: &[String], token: Option<&str>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.args(args).env_clear();
    for name in FORWARDED_ENV {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    if let Some(token) = token {
        command.env("TUNNEL_TOKEN", token);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: the closure runs between fork and exec and calls only
        // `prctl` and `getppid`, which are async-signal-safe.
        let parent = unsafe { libc::getpid() };
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // the Server may have died before the signal was set
                if libc::getppid() != parent {
                    return Err(std::io::Error::other("the Server ended"));
                }
                Ok(())
            });
        }
    }
    command
}

/// Whether `cloudflared --version` names a version with `--output json`.
/// Anything we cannot read counts as no: an older program given a flag it
/// does not know would not start at all.
async fn supports_json(program: &Path) -> bool {
    let mut command =
        tokio::process::Command::from(command(program, &["--version".to_string()], None));
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output()).await;
    let Ok(Ok(output)) = output else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    match parse_version(&text) {
        Some(version) => version >= JSON_FROM,
        None => {
            tracing::info!(
                "cannot read the version of cloudflared from `{}`; its logs stay in plain text",
                text.trim()
            );
            false
        }
    }
}

/// `2025.6.1` out of `cloudflared version 2025.6.1 (built ...)`.
fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let word = text
        .split_whitespace()
        .skip_while(|w| *w != "version")
        .nth(1)?;
    let mut parts = word.split('.').map(|p| p.parse::<u32>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

fn free_port() -> std::io::Result<u16> {
    // the port is free only until the child binds it; if somebody is faster,
    // cloudflared fails and the normal retry covers it
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// Whether `/ready` on the child's metrics port says it holds an edge
/// connection: 200 and `readyConnections >= 1`.
async fn is_ready(port: u16) -> bool {
    let ask = async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        stream
            .write_all(b"GET /ready HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await?;
        let mut answer = Vec::new();
        stream.take(64 * 1024).read_to_end(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let Ok(Ok(answer)) = tokio::time::timeout(Duration::from_secs(1), ask).await else {
        return false;
    };
    let text = String::from_utf8_lossy(&answer);
    let Some(status_line) = text.lines().next() else {
        return false;
    };
    if status_line.split_whitespace().nth(1) != Some("200") {
        return false;
    }
    let body = text.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    let (Some(start), Some(end)) = (body.find('{'), body.rfind('}')) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&body[start..=end])
        .ok()
        .and_then(|v| v["readyConnections"].as_u64())
        .is_some_and(|n| n >= 1)
}

/// Asks the child to stop, and kills it when it has not by the end of the
/// grace. Windows has no stop signal for a process like this: it is killed.
async fn stop_child(child: &mut tokio::process::Child, grace: Duration) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: `kill` only sends a signal; the child is ours and has not
        // been waited for, so its pid is not reused.
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        if tokio::time::timeout(grace, child.wait()).await.is_ok() {
            return;
        }
        tracing::warn!(
            "cloudflared did not stop within the shutdown grace of {} s; killing it",
            grace.as_secs_f32()
        );
    }
    #[cfg(not(unix))]
    let _ = grace;
    let _ = child.kill().await;
}

/// Reads a child's output line by line into the Server's log.
async fn log_output<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    token: String,
    last_error: Arc<Mutex<LastLines>>,
) {
    use tokio::io::AsyncBufReadExt;
    let mut reader = tokio::io::BufReader::new(reader);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        // bytes, so that a line that is not UTF-8 does not end the reading
        match reader.read_until(b'\n', &mut raw).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&raw).into_owned();
        let line = line
            .trim_end_matches(['\n', '\r'])
            .replace(&token, "[redacted]");
        if line.trim().is_empty() {
            continue;
        }
        let (level, text) = classify(&line);
        match level {
            Level::Error => {
                last_error.lock().unwrap().error = Some(text.clone());
                tracing::error!("cloudflared: {text}");
            }
            Level::Warn => {
                last_error.lock().unwrap().warning = Some(text.clone());
                tracing::warn!("cloudflared: {text}");
            }
            Level::Debug => tracing::debug!("cloudflared: {text}"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Level {
    Error,
    Warn,
    /// Routine lines: cloudflared is chatty.
    Debug,
}

/// The level and text of a line of cloudflared's output: a JSON object with a
/// `level` (`--output json`), else text such as
/// `2026-12-15T10:00:00Z WRN message`. A line that is neither is kept as a
/// warning: it may be the one thing that says why cloudflared does not run.
fn classify(line: &str) -> (Level, String) {
    if let Ok(serde_json::Value::Object(object)) = serde_json::from_str(line)
        && let Some(level) = object.get("level").and_then(|l| l.as_str())
    {
        let level = match level.to_ascii_lowercase().as_str() {
            "error" | "fatal" | "panic" => Level::Error,
            "warn" | "warning" => Level::Warn,
            _ => Level::Debug,
        };
        let mut text = object
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        if let Some(error) = object.get("error").and_then(|e| e.as_str()) {
            text = format!("{text}: {error}");
        }
        return (level, text);
    }
    // text: `<time> LVL message`
    let mut words = line.splitn(3, char::is_whitespace);
    let (_time, tag, rest) = (words.next(), words.next(), words.next());
    let level = match tag {
        Some("ERR" | "ERROR" | "FTL" | "FATAL" | "PNC") => Some(Level::Error),
        Some("WRN" | "WARN") => Some(Level::Warn),
        Some("INF" | "INFO" | "DBG" | "DEBUG" | "TRC") => Some(Level::Debug),
        _ => None,
    };
    match (level, rest) {
        (Some(level), Some(rest)) => (level, rest.trim().to_string()),
        _ => (Level::Warn, line.trim().to_string()),
    }
}

/// Keeps what ties the child's life to the Server's. On Windows that is a
/// Job Object that kills the child when its handle closes, so when the
/// Server dies and the system closes it. On Linux the parent-death signal
/// set in `command` does it, and there is nothing to keep.
#[cfg(not(windows))]
struct NothingToKeep;

#[cfg(not(windows))]
fn tie_to_server(_child: &tokio::process::Child) -> std::io::Result<NothingToKeep> {
    Ok(NothingToKeep)
}

#[cfg(windows)]
fn tie_to_server(child: &tokio::process::Child) -> std::io::Result<crate::subprocess::Job> {
    use std::io::Error;
    let job = crate::subprocess::Job::kill_on_close()
        .ok_or_else(|| Error::other("the Job Object could not be created"))?;
    let process = child
        .raw_handle()
        .ok_or_else(|| Error::other("cloudflared has already ended"))?;
    if !job.assign(process) {
        // e.g. the Service already runs in a Job Object that forbids a new one
        // (before Windows 8 jobs could not nest). The child is still suspended
        // and is killed when `child` is dropped, so nothing is left behind.
        let e = Error::last_os_error();
        return Err(Error::other(format!(
            "AssignProcessToJobObject failed, so cloudflared is not started: {e}"
        )));
    }
    // the child was made suspended: it runs only once it is in the job
    let pid = child
        .id()
        .ok_or_else(|| Error::other("cloudflared has already ended"))?;
    if !crate::subprocess::resume_main_thread(pid) {
        return Err(Error::other("cloudflared could not be resumed"));
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_the_version_line() {
        assert_eq!(
            parse_version("cloudflared version 2025.6.1 (built 2025-06-01-1234 UTC)\n"),
            Some((2025, 6, 1))
        );
        assert_eq!(
            parse_version("cloudflared version 2026.12.0"),
            Some((2026, 12, 0))
        );
        assert_eq!(parse_version("cloudflared version DEV"), None);
        assert_eq!(parse_version(""), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_is_not_found_names_what_was_tried_and_the_seed_setting() {
        use std::ffi::OsString;
        let none = find_program_in(
            "cloudflared",
            Some(OsString::from("/nonexistent-a:/nonexistent-b")),
        )
        .unwrap_err();
        assert!(none.contains("`cloudflared`"), "{none}");
        assert!(none.contains("/nonexistent-a:/nonexistent-b"), "{none}");
        assert!(none.contains("cloudflared_path = \"...\""), "{none}");
        let no_path = find_program_in("cloudflared", None).unwrap_err();
        assert!(no_path.contains("no PATH"), "{no_path}");
        // a file that is there but not executable is no program either
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("cloudflared");
        std::fs::write(&file, "#!/bin/sh\n").unwrap();
        let err = find_program_in(file.to_str().unwrap(), None).unwrap_err();
        assert!(err.contains(file.to_str().unwrap()), "{err}");
        assert!(err.contains("cloudflared_path = \"...\""), "{err}");
    }

    #[test]
    fn lines_are_classified_by_their_level() {
        let (level, text) = classify(r#"{"level":"error","message":"m","error":"e"}"#);
        assert_eq!((level, text.as_str()), (Level::Error, "m: e"));
        assert_eq!(classify("2026-01-01T00:00:00Z WRN slow").0, Level::Warn);
        assert_eq!(classify("2026-01-01T00:00:00Z INF fine").0, Level::Debug);
        assert_eq!(classify("no level here").0, Level::Warn);
    }

    /// A child started from a thread is killed when that thread ends: the
    /// parent-death signal of `command`. (Killing the whole Server ends
    /// its threads the same way.)
    #[cfg(target_os = "linux")]
    #[test]
    fn the_child_does_not_outlive_the_thread_that_started_it() {
        let (sender, pid) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let child = command(
                Path::new("/bin/sleep"),
                &["600".to_string()],
                Some("a-token"),
            )
            .spawn()
            .unwrap();
            sender.send(child.id()).unwrap();
            // the thread ends without waiting for the child
            std::mem::forget(child);
        });
        let pid = pid.recv().unwrap();
        thread.join().unwrap();
        let state = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|s| {
                    s.rsplit_once(')')
                        .and_then(|(_, rest)| rest.trim_start().chars().next())
                })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        // gone, or a zombie nobody has waited for
        while !matches!(state(), None | Some('Z')) {
            assert!(
                std::time::Instant::now() < deadline,
                "the child is still running"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
