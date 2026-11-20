//! `locate64 schedule install|remove|status`: registers an OS timer that runs
//! `locate64 update`. Only the Linux systemd user-timer backend exists so far.
//! Backends write per-user locations only.
use crate::cli::{Cli, ScheduleAction, ScheduleArgs, ScheduleInstallArgs};
use crate::{Failure, emit};
use std::path::{Path, PathBuf};
use std::process::Command;

/// When the timer fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Schedule {
    Daily { hour: u32, minute: u32 },
    EveryHours(u32),
}

pub fn parse_daily(text: &str) -> Result<Schedule, String> {
    let bad = || format!("`{text}` is not a time like 03:00");
    let (h, m) = text.split_once(':').ok_or_else(bad)?;
    let digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(h) || !digits(m) {
        return Err(bad());
    }
    let (hour, minute) = (h.parse().unwrap(), m.parse().unwrap());
    if hour > 23 || minute > 59 {
        return Err(bad());
    }
    Ok(Schedule::Daily { hour, minute })
}

pub fn parse_every(text: &str) -> Result<Schedule, String> {
    let bad = || format!("`{text}` is not an interval like 6h");
    let n = text.strip_suffix('h').ok_or_else(bad)?;
    let not_divisor =
        || format!("`{text}`: the interval must divide 24 hours (1, 2, 3, 4, 6, 8, 12 or 24)");
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    match n.parse::<u32>() {
        Ok(n) if n >= 1 && 24 % n == 0 => Ok(Schedule::EveryHours(n)),
        Ok(n) if n >= 1 => Err(not_divisor()),
        _ => Err(bad()),
    }
}

impl std::fmt::Display for Schedule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Schedule::Daily { hour, minute } => write!(f, "daily {hour:02}:{minute:02}"),
            Schedule::EveryHours(n) => write!(f, "every {n}h"),
        }
    }
}

/// What a backend reports about the installed timer.
struct TimerStatus {
    schedule: Option<String>,
    /// e.g. `enabled, active`
    state: Option<String>,
    last_run: Option<String>,
    next_run: Option<String>,
}

/// One backend: renders, writes, removes and reads back its own files.
///
/// Contract: `install` must write exactly the files `render` returns for the
/// same arguments (so `--dry-run` shows what `install` creates), then register
/// them with the OS; `remove` deletes exactly those files and is a no-op when
/// nothing is installed.
trait Scheduler {
    /// `(file path, contents)` pairs `install` would create.
    fn render(&self, schedule: Schedule, command: &[String]) -> Vec<(PathBuf, String)>;
    fn install(&self, schedule: Schedule, command: &[String]) -> Result<(), Failure>;
    fn remove(&self) -> Result<(), Failure>;
    /// `None` when not installed.
    fn status(&self) -> Result<Option<TimerStatus>, Failure>;
}

pub fn run(cli: &Cli, args: &ScheduleArgs) -> Result<u8, Failure> {
    let scheduler = backend(args.home.as_deref())?;
    match &args.action {
        ScheduleAction::Install(install) => run_install(cli, scheduler.as_ref(), install)?,
        ScheduleAction::Remove => {
            scheduler.remove()?;
            emit(|o| writeln!(o, "schedule removed"))?;
        }
        ScheduleAction::Status => run_status(cli, scheduler.as_ref())?,
    }
    Ok(0)
}

fn backend(home: Option<&Path>) -> Result<Box<dyn Scheduler>, Failure> {
    if !cfg!(target_os = "linux") {
        return Err(Failure(
            "scheduling is not supported on this platform yet".into(),
        ));
    }
    let home = match home {
        Some(h) => h.to_path_buf(),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| Failure("cannot determine the home directory".into()))?,
    };
    Ok(Box::new(Systemd::new(&home)))
}

fn log_path(cli: &Cli) -> Result<PathBuf, Failure> {
    Ok(crate::resolve_data_dir(cli)?.join("update.log"))
}

/// The argv the timer runs: the absolute binary, the flags the user gave, and
/// `update --log`. No `--wait`: a running Update makes the run skip.
fn update_command(cli: &Cli) -> Result<Vec<String>, Failure> {
    let exe = std::env::current_exe()?;
    let path = |p: &Path| {
        p.to_str()
            .map(str::to_string)
            .ok_or_else(|| Failure(format!("path is not valid UTF-8: {}", p.display())))
    };
    let mut argv = vec![path(&exe)?];
    if let Some(p) = &cli.config {
        argv.push("--config".into());
        argv.push(path(&std::path::absolute(p)?)?);
    }
    if let Some(p) = &cli.data_dir {
        argv.push("--data-dir".into());
        argv.push(path(&std::path::absolute(p)?)?);
    }
    argv.push("update".into());
    argv.push("--log".into());
    argv.push(path(&std::path::absolute(log_path(cli)?)?)?);
    Ok(argv)
}

fn run_install(
    cli: &Cli,
    scheduler: &dyn Scheduler,
    args: &ScheduleInstallArgs,
) -> Result<(), Failure> {
    let schedule = args
        .daily
        .or(args.every)
        .expect("clap requires --daily or --every");
    let command = update_command(cli)?;
    if args.dry_run {
        return emit(|o| {
            for (path, text) in scheduler.render(schedule, &command) {
                writeln!(o, "# {}", path.display())?;
                writeln!(o, "{text}")?;
            }
            Ok(())
        });
    }
    scheduler.install(schedule, &command)?;
    emit(|o| writeln!(o, "schedule installed: {schedule}"))
}

fn run_status(cli: &Cli, scheduler: &dyn Scheduler) -> Result<(), Failure> {
    let Some(status) = scheduler.status()? else {
        return emit(|o| writeln!(o, "not installed"));
    };
    let log = log_path(cli)?;
    let last_result = match std::fs::read_to_string(&log) {
        Ok(text) => text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map_or("(log is empty)".to_string(), str::to_string),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "(no log yet)".to_string(),
        Err(e) => return Err(e.into()),
    };
    let or_dash = |v: &Option<String>| v.clone().unwrap_or_else(|| "-".into());
    emit(|o| {
        writeln!(o, "installed")?;
        writeln!(o, "schedule: {}", or_dash(&status.schedule))?;
        writeln!(o, "timer: {}", or_dash(&status.state))?;
        writeln!(o, "last run: {}", or_dash(&status.last_run))?;
        writeln!(o, "next run: {}", or_dash(&status.next_run))?;
        writeln!(o, "last result: {last_result}")?;
        writeln!(o, "log: {}", log.display())
    })
}

// ---- systemd user timer ---------------------------------------------------

const UNIT: &str = "locate64-update";

struct Systemd {
    dir: PathBuf,
}

impl Systemd {
    fn new(home: &Path) -> Systemd {
        Systemd {
            dir: home.join(".config").join("systemd").join("user"),
        }
    }

    fn service_path(&self) -> PathBuf {
        self.dir.join(format!("{UNIT}.service"))
    }

    fn timer_path(&self) -> PathBuf {
        self.dir.join(format!("{UNIT}.timer"))
    }

    /// `systemctl --user <args>`, found on `PATH`.
    fn systemctl(&self, args: &[&str]) -> Result<std::process::Output, Failure> {
        Command::new("systemctl")
            .arg("--user")
            .args(args)
            .output()
            .map_err(|e| Failure(format!("cannot run systemctl: {e}")))
    }

    fn systemctl_checked(&self, args: &[&str]) -> Result<(), Failure> {
        let out = self.systemctl(args)?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Failure(format!(
                "systemctl --user {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }
}

/// A word of an `ExecStart=` line.
fn exec_word(arg: &str) -> String {
    let arg = arg.replace('%', "%%").replace('$', "$$");
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || "\"'\\;".contains(c))
    {
        arg
    } else {
        format!(
            "\"{}\"",
            arg.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
        )
    }
}

impl Scheduler for Systemd {
    fn render(&self, schedule: Schedule, command: &[String]) -> Vec<(PathBuf, String)> {
        let exec: Vec<String> = command.iter().map(|a| exec_word(a)).collect();
        let service = format!(
            "[Unit]\nDescription=locate64 Update\n\n[Service]\nType=oneshot\n\
             Nice=19\nIOSchedulingClass=idle\nExecStart={}\n",
            exec.join(" ")
        );
        let trigger = match schedule {
            Schedule::Daily { hour, minute } => {
                format!("OnCalendar=*-*-* {hour:02}:{minute:02}:00\n")
            }
            Schedule::EveryHours(n) => format!("OnCalendar=*-*-* 00/{n}:00:00\n"),
        };
        let timer = format!(
            "# locate64-schedule: {schedule}\n[Unit]\nDescription=locate64 Update schedule ({schedule})\n\n[Timer]\n\
             {trigger}Persistent=true\nUnit={UNIT}.service\n\n[Install]\nWantedBy=timers.target\n"
        );
        vec![(self.service_path(), service), (self.timer_path(), timer)]
    }

    fn install(&self, schedule: Schedule, command: &[String]) -> Result<(), Failure> {
        std::fs::create_dir_all(&self.dir)?;
        for (path, text) in self.render(schedule, command) {
            std::fs::write(path, text)?;
        }
        self.systemctl_checked(&["daemon-reload"])?;
        // enable is idempotent; restart so a replaced schedule takes effect
        self.systemctl_checked(&["enable", "--now", &format!("{UNIT}.timer")])?;
        self.systemctl_checked(&["restart", &format!("{UNIT}.timer")])
    }

    fn remove(&self) -> Result<(), Failure> {
        let present = self.timer_path().exists() || self.service_path().exists();
        if !present {
            return Ok(());
        }
        // a timer that is already gone or never ran must not stop the cleanup
        let _ = self.systemctl(&["disable", "--now", &format!("{UNIT}.timer")]);
        for path in [self.timer_path(), self.service_path()] {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        let _ = self.systemctl(&["daemon-reload"]);
        Ok(())
    }

    fn status(&self) -> Result<Option<TimerStatus>, Failure> {
        let Ok(timer) = std::fs::read_to_string(self.timer_path()) else {
            return Ok(None);
        };
        let schedule = timer
            .lines()
            .find_map(|l| l.strip_prefix("# locate64-schedule: "))
            .map(str::to_string);
        let mut status = TimerStatus {
            schedule,
            state: None,
            last_run: None,
            next_run: None,
        };
        // without a usable systemctl the systemd fields stay unknown
        let Ok(shown) = self.systemctl(&[
            "show",
            &format!("{UNIT}.timer"),
            "--property=ActiveState,UnitFileState,LastTriggerUSec,NextElapseUSecRealtime",
        ]) else {
            return Ok(Some(status));
        };
        let (mut active, mut enabled) = (None, None);
        let value = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty() && v != "n/a");
        for line in String::from_utf8_lossy(&shown.stdout).lines() {
            if let Some(v) = line.strip_prefix("LastTriggerUSec=") {
                status.last_run = value(v);
            } else if let Some(v) = line.strip_prefix("NextElapseUSecRealtime=") {
                status.next_run = value(v);
            } else if let Some(v) = line.strip_prefix("ActiveState=") {
                active = value(v);
            } else if let Some(v) = line.strip_prefix("UnitFileState=") {
                enabled = value(v);
            }
        }
        status.state = match (enabled, active) {
            (Some(e), Some(a)) => Some(format!("{e}, {a}")),
            (e, a) => e.or(a),
        };
        Ok(Some(status))
    }
}
