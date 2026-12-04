//! `locate64 schedule install|remove|status`: registers an OS timer that runs
//! `locate64 update`: a systemd user timer (Linux), a launchd agent (macOS), a
//! Task Scheduler task (Windows) or a tagged crontab line (FreeBSD). Backends write per-user locations only.
use crate::cli::{Cli, ScheduleAction, ScheduleArgs, ScheduleBackend, ScheduleInstallArgs};
use crate::{Failure, emit};
use std::path::{Path, PathBuf};
use std::process::Command;

pub use locate64_core::settings_window::ScheduleSetting;
use locate64_core::settings_window::{
    EVERY_HOURS_CHOICES, ScheduleParseError, parse_daily as parse_daily_core,
    parse_every as parse_every_core,
};

/// The `Last Result` of a task that never ran (0x41303).
const SCHED_S_TASK_HAS_NOT_RUN: &str = "267011";

pub fn parse_daily(text: &str) -> Result<ScheduleSetting, String> {
    parse_daily_core(text).map_err(|_| format!("`{text}` is not a time like 03:00"))
}

pub fn parse_every(text: &str) -> Result<ScheduleSetting, String> {
    parse_every_core(text).map_err(|e| match e {
        ScheduleParseError::BadFormat => format!("`{text}` is not an interval like 6h"),
        ScheduleParseError::NotADivisorOf24 => {
            let (last, rest) = EVERY_HOURS_CHOICES
                .split_last()
                .expect("choices are not empty");
            let rest: Vec<String> = rest.iter().map(u32::to_string).collect();
            format!(
                "`{text}`: the interval must divide 24 hours ({} or {last})",
                rest.join(", ")
            )
        }
    })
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
/// nothing is installed. A backend with no files (cron) renders the one entry
/// it adds to the OS's table instead, with a path that is only a placeholder;
/// `dry_run_header` is what `--dry-run` prints above each rendered item.
trait Scheduler {
    /// Rejects a command this backend cannot write safely (before dry run and install).
    fn check(&self, _command: &[String]) -> Result<(), Failure> {
        Ok(())
    }
    /// The line `--dry-run` prints above each rendered item.
    fn dry_run_header(&self, path: &Path) -> String {
        format!("# {}", path.display())
    }
    /// `(file path, contents)` pairs `install` would create.
    fn render(&self, schedule: ScheduleSetting, command: &[String]) -> Vec<(PathBuf, String)>;
    fn install(&self, schedule: ScheduleSetting, command: &[String]) -> Result<(), Failure>;
    fn remove(&self) -> Result<(), Failure>;
    /// `None` when not installed.
    fn status(&self) -> Result<Option<TimerStatus>, Failure>;
}

pub fn run(cli: &Cli, args: &ScheduleArgs) -> Result<u8, Failure> {
    let scheduler = backend(cli, args.today, args.backend, args.home.as_deref())?;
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

fn backend(
    cli: &Cli,
    today: Option<jiff::civil::Date>,
    choice: Option<ScheduleBackend>,
    home: Option<&Path>,
) -> Result<Box<dyn Scheduler>, Failure> {
    let choice = choice.or(if cfg!(target_os = "linux") {
        Some(ScheduleBackend::Systemd)
    } else if cfg!(target_os = "macos") {
        Some(ScheduleBackend::Launchd)
    } else if cfg!(windows) {
        Some(ScheduleBackend::Windows)
    } else if cfg!(target_os = "freebsd") {
        Some(ScheduleBackend::Cron)
    } else {
        None
    });
    let Some(choice) = choice else {
        return Err(Failure(
            "scheduling is not supported on this platform yet".into(),
        ));
    };
    // only the file-based backends of Unix keep files under the home directory
    let home = || match home {
        Some(h) => Ok(h.to_path_buf()),
        None => std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| Failure("cannot determine the home directory".into())),
    };
    Ok(match choice {
        ScheduleBackend::Systemd => Box::new(Systemd::new(&home()?)),
        ScheduleBackend::Launchd => Box::new(Launchd::new(&home()?)),
        ScheduleBackend::Cron => Box::new(Cron),
        ScheduleBackend::Windows => Box::new(TaskScheduler::new(
            crate::resolve_data_dir(cli)?.join("update-task.xml"),
            today,
        )?),
    })
}

fn log_path(cli: &Cli) -> Result<PathBuf, Failure> {
    Ok(crate::resolve_data_dir(cli)?.join("update.log"))
}

/// The argv the timer runs: the absolute binary, the flags the user gave, and
/// `update --trigger timer --log`. No `--wait`: a running Update makes the run skip.
fn update_command(cli: &Cli) -> Result<Vec<String>, Failure> {
    let exe = std::env::current_exe()?;
    let path = |p: &Path| {
        let text = p
            .to_str()
            .ok_or_else(|| Failure(format!("path is not valid UTF-8: {}", p.display())))?;
        // a line break would start a second crontab entry or break a unit line
        if text.contains(['\n', '\r', '\0']) {
            return Err(Failure(format!(
                "path contains a control character: {}",
                p.display()
            )));
        }
        Ok(text.to_string())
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
    argv.push("--trigger".into());
    argv.push("timer".into());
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
    scheduler.check(&command)?;
    if args.dry_run {
        return emit(|o| {
            for (path, text) in scheduler.render(schedule, &command) {
                writeln!(o, "{}", scheduler.dry_run_header(&path))?;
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
pub(crate) fn exec_word(arg: &str) -> String {
    let arg = arg.replace('%', "%%").replace('$', "$$");
    if !arg.is_empty()
        && !arg
            .chars()
            .any(|c| c.is_whitespace() || "\"'\\;".contains(c))
    {
        arg
    } else {
        format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

impl Scheduler for Systemd {
    fn render(&self, schedule: ScheduleSetting, command: &[String]) -> Vec<(PathBuf, String)> {
        let exec: Vec<String> = command.iter().map(|a| exec_word(a)).collect();
        let service = format!(
            "[Unit]\nDescription=locate64 Update\n\n[Service]\nType=oneshot\n\
             Nice=19\nIOSchedulingClass=idle\nExecStart={}\n",
            exec.join(" ")
        );
        let trigger = match schedule {
            ScheduleSetting::Daily { hour, minute } => {
                format!("OnCalendar=*-*-* {hour:02}:{minute:02}:00\n")
            }
            ScheduleSetting::EveryHours(n) => format!("OnCalendar=*-*-* 00/{n}:00:00\n"),
        };
        let timer = format!(
            "# locate64-schedule: {schedule}\n[Unit]\nDescription=locate64 Update schedule ({schedule})\n\n[Timer]\n\
             {trigger}Persistent=true\nUnit={UNIT}.service\n\n[Install]\nWantedBy=timers.target\n"
        );
        vec![(self.service_path(), service), (self.timer_path(), timer)]
    }

    fn install(&self, schedule: ScheduleSetting, command: &[String]) -> Result<(), Failure> {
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

// ---- launchd agent (macOS) ------------------------------------------------

/// Pause before the single `bootstrap` retry (no time seam in this crate).
const BOOTSTRAP_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

const LABEL: &str = "dev.locate64.update";

struct Launchd {
    plist: PathBuf,
}

impl Launchd {
    fn new(home: &Path) -> Launchd {
        Launchd {
            plist: home
                .join("Library")
                .join("LaunchAgents")
                .join(format!("{LABEL}.plist")),
        }
    }

    /// `launchctl <args>`, found on `PATH`.
    fn launchctl(&self, args: &[&str]) -> Result<std::process::Output, Failure> {
        Command::new("launchctl")
            .args(args)
            .output()
            .map_err(|e| Failure(format!("cannot run launchctl: {e}")))
    }

    fn domain() -> String {
        format!("gui/{}", current_uid())
    }

    /// The agent as `launchctl bootout` and `print` name it.
    fn target() -> String {
        format!("{}/{LABEL}", Self::domain())
    }
}

#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
fn current_uid() -> u32 {
    0
}

/// The hours of the day (0-23) an `every N hours` schedule fires at.
fn every_hours(n: u32) -> impl Iterator<Item = u32> {
    (0..24).step_by(n as usize)
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// XML 1.0 has no representation for control characters other than tab.
fn check_xml_text(command: &[String], what: &str) -> Result<(), Failure> {
    match command
        .iter()
        .find(|a| a.chars().any(|c| c.is_control() && c != '\t'))
    {
        Some(arg) => Err(Failure(format!(
            "argument contains a control character {what} cannot hold: {arg:?}"
        ))),
        None => Ok(()),
    }
}

impl Scheduler for Launchd {
    fn check(&self, command: &[String]) -> Result<(), Failure> {
        check_xml_text(command, "a plist")
    }

    fn render(&self, schedule: ScheduleSetting, command: &[String]) -> Vec<(PathBuf, String)> {
        let args: String = command
            .iter()
            .map(|a| format!("\t\t<string>{}</string>\n", xml_escape(a)))
            .collect();
        let trigger = match schedule {
            ScheduleSetting::Daily { hour, minute } => format!(
                "\t<key>StartCalendarInterval</key>\n\t<dict>\n\t\t<key>Hour</key>\n\t\t<integer>{hour}</integer>\n\
                 \t\t<key>Minute</key>\n\t\t<integer>{minute}</integer>\n\t</dict>\n"
            ),
            ScheduleSetting::EveryHours(n) => {
                // one dict per hour, like systemd and cron: unlike StartInterval,
                // missed calendar runs are made up after sleep
                let dicts: String = every_hours(n)
                    .map(|hour| {
                        format!(
                            "\t\t<dict>\n\t\t\t<key>Hour</key>\n\t\t\t<integer>{hour}</integer>\n\
                             \t\t\t<key>Minute</key>\n\t\t\t<integer>0</integer>\n\t\t</dict>\n"
                        )
                    })
                    .collect();
                format!("\t<key>StartCalendarInterval</key>\n\t<array>\n{dicts}\t</array>\n")
            }
        };
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <!-- locate64-schedule: {schedule} -->\n\
             <plist version=\"1.0\">\n<dict>\n\
             \t<key>Label</key>\n\t<string>{LABEL}</string>\n\
             \t<key>ProgramArguments</key>\n\t<array>\n{args}\t</array>\n\
             {trigger}\
             \t<key>LowPriorityIO</key>\n\t<true/>\n\
             \t<key>Nice</key>\n\t<integer>19</integer>\n\
             </dict>\n</plist>\n"
        );
        vec![(self.plist.clone(), plist)]
    }

    fn install(&self, schedule: ScheduleSetting, command: &[String]) -> Result<(), Failure> {
        let dir = self.plist.parent().expect("plist has a parent");
        std::fs::create_dir_all(dir)?;
        let (_, text) = self.render(schedule, command).remove(0);
        let target = Self::target();
        // `bootout` stops a running Update (SIGTERM), so an unchanged agent that
        // is still loaded is left alone
        let unchanged = std::fs::read_to_string(&self.plist).is_ok_and(|old| old == text);
        if unchanged
            && self
                .launchctl(&["print", &target])
                .is_ok_and(|o| o.status.success())
        {
            return Ok(());
        }
        // boot out an older agent first; it may not be loaded
        let _ = self.launchctl(&["bootout", &target]);
        std::fs::write(&self.plist, text)?;
        let plist = self.plist.to_string_lossy();
        let mut out = self.launchctl(&["bootstrap", &Self::domain(), &plist])?;
        if !out.status.success() {
            // bootout can still be finishing; try once more
            std::thread::sleep(BOOTSTRAP_RETRY_DELAY);
            out = self.launchctl(&["bootstrap", &Self::domain(), &plist])?;
        }
        if out.status.success() {
            Ok(())
        } else {
            Err(Failure(format!(
                "launchctl bootstrap {} failed (the {} domain needs a GUI login session): {}",
                self.plist.display(),
                Self::domain(),
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }

    fn remove(&self) -> Result<(), Failure> {
        if !self.plist.exists() {
            return Ok(());
        }
        let _ = self.launchctl(&["bootout", &Self::target()]);
        match std::fs::remove_file(&self.plist) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    fn status(&self) -> Result<Option<TimerStatus>, Failure> {
        let Ok(plist) = std::fs::read_to_string(&self.plist) else {
            return Ok(None);
        };
        let schedule = plist
            .lines()
            .find_map(|l| l.strip_prefix("<!-- locate64-schedule: "))
            .and_then(|l| l.strip_suffix(" -->"))
            .map(str::to_string);
        let mut status = TimerStatus {
            schedule,
            state: None,
            last_run: None,
            next_run: None,
        };
        if let Ok(out) = self.launchctl(&["print", &Self::target()]) {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let field = |key: &str| {
                    stdout
                        .lines()
                        .find_map(|l| l.trim().strip_prefix(key))
                        .map(|v| v.trim().to_string())
                };
                status.state = match (field("state = "), field("last exit code = ")) {
                    (Some(state), Some(code)) => Some(format!("{state} (last exit code {code})")),
                    (state, _) => state,
                };
            } else {
                status.state = Some("not loaded".into());
            }
        }
        Ok(Some(status))
    }
}

// ---- crontab line (FreeBSD) -----------------------------------------------

/// Marks the line this backend owns; the schedule follows it.
const CRON_TAG: &str = " # locate64-update: ";

struct Cron;

impl Cron {
    fn crontab(args: &[&str]) -> Result<std::process::Output, Failure> {
        Command::new("crontab")
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|e| Failure(format!("cannot run crontab: {e}")))
    }

    /// The user's crontab, empty when there is none.
    fn read() -> Result<String, Failure> {
        let out = Self::crontab(&["-l"])?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        // "no crontab for <user>" is an empty table, anything else is an error
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("no crontab") {
            Ok(String::new())
        } else {
            Err(Failure(format!("crontab -l failed: {}", err.trim())))
        }
    }

    fn write(table: &str) -> Result<(), Failure> {
        use std::io::Write;
        let mut child = Command::new("crontab")
            .arg("-")
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| Failure(format!("cannot run crontab: {e}")))?;
        child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(table.as_bytes())?;
        let out = child.wait_with_output()?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Failure(format!(
                "crontab - failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }

    /// Only a line this backend rendered: not a comment, ending in the tag and
    /// a schedule we know.
    fn is_ours(line: &str) -> bool {
        !line.trim_start().starts_with('#')
            && line
                .rsplit_once(CRON_TAG)
                .is_some_and(|(_, s)| ScheduleSetting::from_display(s).is_some())
    }

    /// `table` without our line, every other line kept as it was.
    fn without_ours(table: &str) -> String {
        table
            .lines()
            .filter(|l| !Self::is_ours(l))
            .map(|l| format!("{l}\n"))
            .collect()
    }
}

/// One shell word of a cron command (`%` is special to cron).
fn cron_word(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-=:,+@".contains(c));
    let word = if plain {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    };
    word.replace('%', "\\%")
}

impl Scheduler for Cron {
    fn render(&self, schedule: ScheduleSetting, command: &[String]) -> Vec<(PathBuf, String)> {
        let when = match schedule {
            ScheduleSetting::Daily { hour, minute } => format!("{minute} {hour} * * *"),
            ScheduleSetting::EveryHours(n) => {
                let hours: Vec<String> = every_hours(n).map(|h| h.to_string()).collect();
                format!("0 {} * * *", hours.join(","))
            }
        };
        let words: Vec<String> = command.iter().map(|a| cron_word(a)).collect();
        // low priority (story 11); cron has no per-job I/O class
        let line = format!(
            "{when} /usr/bin/nice -n 19 {}{CRON_TAG}{schedule}",
            words.join(" ")
        );
        // no file: the path is a placeholder, see `dry_run_header`
        vec![(PathBuf::from("crontab"), line)]
    }

    fn dry_run_header(&self, _path: &Path) -> String {
        "# crontab line".into()
    }

    fn install(&self, schedule: ScheduleSetting, command: &[String]) -> Result<(), Failure> {
        let (_, line) = self.render(schedule, command).remove(0);
        let mut table = Self::without_ours(&Self::read()?);
        table.push_str(&line);
        table.push('\n');
        Self::write(&table)
    }

    fn remove(&self) -> Result<(), Failure> {
        let table = Self::read()?;
        if !table.lines().any(Self::is_ours) {
            return Ok(());
        }
        let rest = Self::without_ours(&table);
        if rest.trim().is_empty() {
            // nothing else is scheduled: delete the table rather than leave an empty one
            let out = Self::crontab(&["-r"])?;
            if !out.status.success() {
                return Err(Failure(format!(
                    "crontab -r failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            return Ok(());
        }
        Self::write(&rest)
    }

    fn status(&self) -> Result<Option<TimerStatus>, Failure> {
        let table = Self::read()?;
        let Some(line) = table.lines().find(|l| Self::is_ours(l)) else {
            return Ok(None);
        };
        let schedule = line
            .rsplit_once(CRON_TAG)
            .map(|(_, s)| s.trim().to_string());
        Ok(Some(TimerStatus {
            schedule,
            state: Some("in crontab".into()),
            last_run: None,
            next_run: None,
        }))
    }
}

// ---- Task Scheduler task (Windows) ----------------------------------------

struct TaskScheduler {
    /// Where the task definition is kept (in the data dir) for `schtasks /XML`.
    xml: PathBuf,
    /// The task's name in the Task Scheduler library.
    name: String,
    /// `YYYY-MM-DD`, the day the triggers start.
    start_date: String,
}

impl TaskScheduler {
    /// The task goes in the library's root folder, named after the user: the
    /// library is machine-wide, and creating a folder of our own may need admin
    /// rights (and `remove` would leave it behind).
    fn new(xml: PathBuf, today: Option<jiff::civil::Date>) -> Result<TaskScheduler, Failure> {
        // a `\` would make a folder, the others are not allowed in a task name
        let usable = |v: &String| {
            !v.is_empty() && !v.contains(|c: char| c.is_control() || "\\/:*?\"<>|".contains(c))
        };
        let user = std::env::var("USERNAME")
            .ok()
            .filter(|u| !u.is_empty())
            .ok_or_else(|| {
                Failure("cannot determine the user name (USERNAME is not set)".into())
            })?;
        if !usable(&user) {
            return Err(Failure(format!(
                "user name `{user}` cannot be part of a task name"
            )));
        }
        // two accounts of the same name in different domains get different tasks;
        // `DOMAIN\user` is not a valid name, so the parts are joined with a dot
        let who = match std::env::var("USERDOMAIN").ok().filter(usable) {
            Some(domain) => format!("{domain}.{user}"),
            None => user,
        };
        let today = today.unwrap_or_else(|| jiff::ZonedDateTime::now().date());
        Ok(TaskScheduler {
            xml,
            name: format!("locate64 update ({who})"),
            start_date: today.to_string(),
        })
    }

    /// `schtasks <args>`, found on `PATH`.
    fn schtasks(args: &[&str]) -> Result<std::process::Output, Failure> {
        Command::new("schtasks")
            .args(args)
            .output()
            .map_err(|e| Failure(format!("cannot run schtasks: {e}")))
    }

    /// `schtasks /Query /TN <task> <extra>`: `None` when the task is not there
    /// (a failure saying "cannot find"), any other failure (access denied, ...)
    /// is an error. (The message is localized on a non-English Windows; there
    /// it is reported as an error.)
    fn query(&self, extra: &[&str]) -> Result<Option<std::process::Output>, Failure> {
        let args: Vec<&str> = ["/Query", "/TN", &self.name]
            .into_iter()
            .chain(extra.iter().copied())
            .collect();
        let out = Self::schtasks(&args)?;
        if out.status.success() {
            return Ok(Some(out));
        }
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("cannot find") {
            Ok(None)
        } else {
            Err(Failure(format!("schtasks /Query failed: {}", err.trim())))
        }
    }
}

/// One argument of a Windows command line (the rules `CommandLineToArgvW` undoes).
fn windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // backslashes before a quote are doubled, the quote is escaped
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // backslashes before the closing quote are doubled
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// The task definition as `schtasks` reads it: UTF-16 little endian with a byte order mark.
fn utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// The text of a file `utf16le_with_bom` wrote.
fn utf16le_bom_to_string(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .strip_prefix(&[0xFF, 0xFE])?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16(&units).ok()
}

/// Whether the text holds a `%NAME%` pair: Task Scheduler expands those in
/// `Exec` and has no way to escape a percent sign.
fn has_variable_reference(text: &str) -> bool {
    let mut percents = text.match_indices('%').map(|(i, _)| i);
    let mut prev = percents.next();
    for next in percents {
        if prev.is_some_and(|p| next > p + 1) {
            return true;
        }
        prev = Some(next);
    }
    false
}

impl Scheduler for TaskScheduler {
    fn check(&self, command: &[String]) -> Result<(), Failure> {
        check_xml_text(command, "a task definition")?;
        match command.iter().find(|a| has_variable_reference(a)) {
            Some(arg) => Err(Failure(format!(
                "argument contains a %NAME% pair, which Task Scheduler would expand: {arg:?}"
            ))),
            None => Ok(()),
        }
    }

    fn render(&self, schedule: ScheduleSetting, command: &[String]) -> Vec<(PathBuf, String)> {
        // One daily trigger per start time, also for `every N hours` (0, N, 2N, ...
        // like the other backends): `StartWhenAvailable` makes up a start missed
        // while the machine was off or asleep for each trigger, and a task that
        // is still running ignores the extra starts (`IgnoreNew`). A single
        // trigger with a `Repetition` would only catch up from its next interval.
        let starts: Vec<(u32, u32)> = match schedule {
            ScheduleSetting::Daily { hour, minute } => vec![(hour, minute)],
            ScheduleSetting::EveryHours(n) => every_hours(n).map(|h| (h, 0)).collect(),
        };
        let start_date = &self.start_date;
        let triggers: String = starts
            .iter()
            .map(|(hour, minute)| {
                format!(
                    "\t\t<CalendarTrigger>\n\
                     \t\t\t<StartBoundary>{start_date}T{hour:02}:{minute:02}:00</StartBoundary>\n\
                     \t\t\t<Enabled>true</Enabled>\n\
                     \t\t\t<ScheduleByDay>\n\t\t\t\t<DaysInterval>1</DaysInterval>\n\t\t\t</ScheduleByDay>\n\
                     \t\t</CalendarTrigger>\n"
                )
            })
            .collect();
        let program = xml_escape(&command[0]);
        let arguments = xml_escape(
            &command[1..]
                .iter()
                .map(|a| windows_arg(a))
                .collect::<Vec<_>>()
                .join(" "),
        );
        // Both battery settings are false so a laptop on battery still updates
        // overnight, like the timers on the other platforms.
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n\
             <Task version=\"1.4\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n\
             \t<RegistrationInfo>\n\t\t<Description>locate64 Update; locate64-schedule: {schedule}</Description>\n\t</RegistrationInfo>\n\
             \t<Triggers>\n{triggers}\t</Triggers>\n\
             \t<Principals>\n\t\t<Principal id=\"Author\">\n\
             \t\t\t<LogonType>InteractiveToken</LogonType>\n\
             \t\t\t<RunLevel>LeastPrivilege</RunLevel>\n\
             \t\t</Principal>\n\t</Principals>\n\
             \t<Settings>\n\
             \t\t<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n\
             \t\t<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n\
             \t\t<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n\
             \t\t<StartWhenAvailable>true</StartWhenAvailable>\n\
             \t\t<WakeToRun>false</WakeToRun>\n\
             \t\t<Enabled>true</Enabled>\n\
             \t\t<Priority>7</Priority>\n\
             \t</Settings>\n\
             \t<Actions Context=\"Author\">\n\
             \t\t<Exec>\n\t\t\t<Command>{program}</Command>\n\t\t\t<Arguments>{arguments}</Arguments>\n\t\t</Exec>\n\
             \t</Actions>\n\
             </Task>\n"
        );
        vec![(self.xml.clone(), xml)]
    }

    fn install(&self, schedule: ScheduleSetting, command: &[String]) -> Result<(), Failure> {
        let (path, xml) = self.render(schedule, command).remove(0);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, utf16le_with_bom(&xml))?;
        // /F replaces an existing task of the same name
        let xml_path = path.to_string_lossy();
        let out = Self::schtasks(&["/Create", "/TN", &self.name, "/XML", &xml_path, "/F"])?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Failure(format!(
                "schtasks /Create failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }

    fn remove(&self) -> Result<(), Failure> {
        let out = Self::schtasks(&["/Delete", "/TN", &self.name, "/F"])?;
        // a failed delete is fine when the task is not there (any more)
        if !out.status.success() && self.query(&[])?.is_some() {
            return Err(Failure(format!(
                "schtasks /Delete failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        match std::fs::remove_file(&self.xml) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    fn status(&self) -> Result<Option<TimerStatus>, Failure> {
        // `/V /FO LIST` prints `Key:   value` lines (English keys; a localized
        // Windows prints translated keys, then those fields stay `-`)
        let Some(out) = self.query(&["/V", "/FO", "LIST"])? else {
            return Ok(None);
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        let field = |key: &str| {
            stdout
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty() && v != "N/A")
        };
        // the schedule is in the definition `install` wrote (the task's own XML is UTF-16)
        let schedule = std::fs::read(&self.xml).ok().and_then(|bytes| {
            let text = utf16le_bom_to_string(&bytes)?;
            let (_, rest) = text.split_once("locate64-schedule: ")?;
            Some(rest.split('<').next()?.to_string())
        });
        // a task that never ran shows 30/11/1999 and SCHED_S_TASK_HAS_NOT_RUN
        let never_ran = field("Last Result").as_deref() == Some(SCHED_S_TASK_HAS_NOT_RUN);
        let state = match (field("Status"), field("Last Result")) {
            (Some(state), Some(code)) if !never_ran => {
                Some(format!("{state} (last result {code})"))
            }
            (state, _) => state,
        };
        Ok(Some(TimerStatus {
            schedule,
            state,
            last_run: if never_ran {
                None
            } else {
                field("Last Run Time")
            },
            next_run: field("Next Run Time"),
        }))
    }
}
