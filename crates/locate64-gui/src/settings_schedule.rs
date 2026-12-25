//! The host half of the Schedule section: `locate64 schedule install|remove|status`
//! run as a child process, so the GUI and the CLI share one OS-timer backend.

use crate::format::message_text;
use locate64_core::settings_window::{
    ScheduleFailure, ScheduleRequest, ScheduleSetting, ScheduleState, ScheduleStatus,
    SettingsWindowEvent, ViewState,
};
use std::path::PathBuf;

/// How long a `locate64 schedule` run may take before it is killed.
const RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Runs `locate64 schedule <args>`.
pub trait ScheduleRunner: Send + Sync {
    /// The standard output of a successful run, or the problem it printed.
    fn run(&self, args: &[String]) -> Result<String, String>;
}

/// Runs the real CLI with the GUI's own `--config` and `--data-dir`.
pub struct ExeScheduleRunner {
    exe: PathBuf,
    config_path: PathBuf,
    data_dir: PathBuf,
}

impl ExeScheduleRunner {
    /// `exe` is the `locate64` binary.
    pub fn new(exe: PathBuf, config_path: PathBuf, data_dir: PathBuf) -> ExeScheduleRunner {
        ExeScheduleRunner {
            exe,
            config_path,
            data_dir,
        }
    }
}

impl ScheduleRunner for ExeScheduleRunner {
    fn run(&self, args: &[String]) -> Result<String, String> {
        let mut command = std::process::Command::new(&self.exe);
        command
            .arg("--config")
            .arg(&self.config_path)
            .arg("--data-dir")
            .arg(&self.data_dir)
            .arg("schedule")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", self.exe.display()))?;
        let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut bytes);
                }
                bytes
            })
        };
        let stdout = read(child.stdout.take().map(|p| Box::new(p) as _));
        let stderr = read(child.stderr.take().map(|p| Box::new(p) as _));
        let deadline = std::time::Instant::now() + RUN_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "locate64 schedule did not finish within {} seconds",
                        RUN_TIMEOUT.as_secs()
                    ));
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(e) => return Err(e.to_string()),
            }
        };
        let (stdout, stderr) = (
            stdout.join().unwrap_or_default(),
            stderr.join().unwrap_or_default(),
        );
        if status.success() {
            Ok(String::from_utf8_lossy(&stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&stderr);
            let problem = stderr.trim().trim_start_matches("error: ").trim();
            Err(if problem.is_empty() {
                format!("locate64 schedule failed ({status})")
            } else {
                problem.to_string()
            })
        }
    }
}

fn failure(problem: impl Into<String>) -> ScheduleFailure {
    ScheduleFailure {
        problem: problem.into(),
    }
}

/// `InstallSchedule`.
pub fn install(
    runner: Option<&dyn ScheduleRunner>,
    schedule: ScheduleSetting,
) -> SettingsWindowEvent {
    let args = match schedule {
        ScheduleSetting::Daily { hour, minute } => {
            vec![
                "install".into(),
                "--daily".into(),
                format!("{hour:02}:{minute:02}"),
            ]
        }
        ScheduleSetting::EveryHours(n) => {
            vec!["install".into(), "--every".into(), format!("{n}h")]
        }
    };
    changed(runner, &args)
}

/// `RemoveSchedule`.
pub fn remove(runner: Option<&dyn ScheduleRunner>) -> SettingsWindowEvent {
    changed(runner, &["remove".to_string()])
}

fn changed(runner: Option<&dyn ScheduleRunner>, args: &[String]) -> SettingsWindowEvent {
    let result = match runner {
        Some(runner) => runner.run(args).map(|_| ()).map_err(failure),
        None => Err(failure("no OS timer backend")),
    };
    SettingsWindowEvent::ScheduleChanged { result }
}

/// `QuerySchedule`.
pub fn query(runner: Option<&dyn ScheduleRunner>) -> SettingsWindowEvent {
    let result = match runner {
        Some(runner) => runner
            .run(&["status".to_string()])
            .map_err(failure)
            .and_then(|out| parse_status(&out).map_err(failure)),
        None => Err(failure("no OS timer backend")),
    };
    SettingsWindowEvent::ScheduleStatusReported { result }
}

/// What `locate64 schedule status` prints: `not installed`, or `installed`
/// followed by `key: value` lines in which `-` means unknown.
pub fn parse_status(out: &str) -> Result<Option<ScheduleStatus>, String> {
    match out.lines().next().map(str::trim) {
        Some("not installed") => return Ok(None),
        Some("installed") => {}
        _ => return Err("unexpected output from locate64 schedule status".into()),
    }
    let value = |key: &str| {
        out.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .map(str::trim)
            .filter(|v| !v.is_empty() && *v != "-")
    };
    Ok(Some(ScheduleStatus {
        schedule: value("schedule").and_then(ScheduleSetting::from_display),
        timer: value("timer").map(String::from),
        last_run: value("last run").map(String::from),
        next_run: value("next run").map(String::from),
        last_result: value("last result")
            .filter(|v| !matches!(*v, "(no log yet)" | "(log is empty)"))
            .map(String::from),
    }))
}

// ---- the section's lines ----

/// Which way of scheduling the controls are set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleMode {
    /// Every day at a time.
    Daily,
    /// Every N hours.
    EveryHours,
    /// No timer.
    Off,
}

impl ScheduleMode {
    /// The mode of the chooser's entry (0 every day, otherwise every N hours).
    pub fn from_index(index: i32) -> ScheduleMode {
        if index == 0 {
            ScheduleMode::Daily
        } else {
            ScheduleMode::EveryHours
        }
    }

    /// The chooser entry showing this mode (`Off` has none: it is a button).
    pub fn index(self) -> i32 {
        match self {
            ScheduleMode::Daily | ScheduleMode::Off => 0,
            ScheduleMode::EveryHours => 1,
        }
    }
}

/// What the Schedule section shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScheduleBlock {
    /// Why there are no controls; empty when there are.
    pub unavailable: String,
    /// Whether the controls are offered.
    pub controls: bool,
    /// The timer's state, one fact per line.
    pub status: String,
    /// The last refusal or failure.
    pub error: String,
    /// "Remove the timer" is usable.
    pub remove_enabled: bool,
}

/// The section for `view`.
pub fn block(view: &ViewState) -> ScheduleBlock {
    let s = &view.schedule;
    let or_unknown = |v: &Option<String>, unknown: &str| v.clone().unwrap_or(unknown.into());
    let status = match &s.state {
        _ if !s.available => String::new(),
        ScheduleState::Unknown => String::new(),
        ScheduleState::Checking => "Checking the timer\u{2026}".into(),
        ScheduleState::NotInstalled => "No timer is installed.".into(),
        ScheduleState::Installed(t) => {
            let mut head = "Timer installed".to_string();
            if let Some(schedule) = &t.schedule {
                head.push_str(&format!(": {schedule}"));
            }
            if let Some(timer) = &t.timer {
                head.push_str(&format!(" ({timer})"));
            }
            format!(
                "{head}\nLast run: {}\nNext run: {}\nLast result: {}",
                or_unknown(&t.last_run, "unknown"),
                or_unknown(&t.next_run, "unknown"),
                or_unknown(&t.last_result, "no result yet"),
            )
        }
    };
    ScheduleBlock {
        unavailable: s
            .unavailable_reason
            .as_ref()
            .map(message_text)
            .unwrap_or_default(),
        controls: s.available,
        status,
        error: s.error.as_ref().map(message_text).unwrap_or_default(),
        remove_enabled: s.remove_enabled,
    }
}

/// The model event for the controls as they stand.
pub fn request(mode: ScheduleMode, text: &str) -> ScheduleRequest {
    match mode {
        ScheduleMode::Daily => ScheduleRequest::Daily { time: text.into() },
        ScheduleMode::EveryHours => ScheduleRequest::EveryHours { hours: text.into() },
        ScheduleMode::Off => ScheduleRequest::Off,
    }
}

/// The controls' mode and text that show the installed schedule.
pub fn prefill(status: &ScheduleStatus) -> Option<(ScheduleMode, String)> {
    Some(match status.schedule? {
        ScheduleSetting::Daily { hour, minute } => {
            (ScheduleMode::Daily, format!("{hour:02}:{minute:02}"))
        }
        ScheduleSetting::EveryHours(n) => (ScheduleMode::EveryHours, n.to_string()),
    })
}

/// What to put into the controls now, if anything: the text that is typed or
/// on its way, else the installed schedule, once per status (`prefilled`) so
/// that a mode chosen since is not put back.
pub fn fields(
    view: &ViewState,
    prefilled: &mut Option<ScheduleStatus>,
) -> Option<(ScheduleMode, String)> {
    if let Some(typed) = &view.schedule.typed {
        *prefilled = None;
        return match typed {
            ScheduleRequest::Daily { time } => Some((ScheduleMode::Daily, time.clone())),
            ScheduleRequest::EveryHours { hours } => {
                Some((ScheduleMode::EveryHours, hours.clone()))
            }
            ScheduleRequest::Off => None,
        };
    }
    match &view.schedule.state {
        // while busy the status shown may be about to be replaced
        ScheduleState::Installed(status)
            if !view.schedule.busy && prefilled.as_ref() != Some(status) =>
        {
            *prefilled = Some(status.clone());
            prefill(status)
        }
        _ => None,
    }
}
