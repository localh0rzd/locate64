use crate::cli::{Cli, TriggerArg, UpdateArgs};
use crate::{Env, Failure, emit, load_env};
use locate64_core::{
    DatabaseDef, UpdateError, UpdateOptions, UpdatePhase, UpdateProgress, UpdateTrigger,
    default_runtime_dir, request_stop, update_published, valid_database_name, wait_until_idle,
};
use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

/// Exit code of an Update stopped on request (as after SIGINT).
use locate64_core::UPDATE_CANCELLED_EXIT as EXIT_CANCELLED;
/// How long `--stop` waits for the Update to let go of its lock.
const STOP_WAIT: Duration = Duration::from_secs(10);

pub fn run(cli: &Cli, args: &UpdateArgs) -> Result<u8, Failure> {
    if args.stop {
        return stop(cli, args);
    }
    let mut failures = Vec::new();
    // before the config loads: a config that fails to load still says which file.
    // The log file gets the lines whatever the level: it records which
    // directories a timer run used.
    if let Some(lines) = crate::log_locations(cli, tracing::Level::INFO)
        && let Some(log) = &args.log
    {
        for l in &lines {
            if let Err(Failure(why)) = append_log_line(log, l) {
                tracing::warn!("cannot write {}: {why}", log.display());
            }
        }
    }
    // loading the config is part of the run: its failure is logged too
    let result = load_env(cli).and_then(|env| run_updates(&env, args, &mut failures));
    if let Some(log) = &args.log {
        let line = match &result {
            Ok(0) => "ok".to_string(),
            Ok(EXIT_CANCELLED) if failures.iter().all(|f| f.ends_with(": cancelled")) => {
                failures.join("; ")
            }
            Ok(_) => format!("error: {}", failures.join("; ")),
            Err(Failure(message)) => format!("error: {message}"),
        };
        append_log_line(log, &line)?;
    }
    result
}

/// One path-error line on `out`. A reader that has gone (the GUI that started
/// this Update has exited) must not turn a finished Update into a panic.
fn write_path_error(out: &mut impl Write, path: &str, message: &str) {
    let _ = writeln!(
        out,
        "{}",
        locate64_core::format_path_error_line(path, message)
    );
}

/// `YYYY-MM-DDTHH:MM:SSZ` in UTC: the stamp that starts each log line, which
/// sorts as text.
pub(crate) fn utc_stamp(secs: i64) -> String {
    let t = locate64_core::civil_from_unix(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// One line `<UTC time> <result>`, newlines in `result` flattened.
pub(crate) fn append_log_line(log: &std::path::Path, result: &str) -> Result<(), Failure> {
    use std::io::Write;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let line = format!(
        "{} {}\n",
        utc_stamp(secs),
        result.replace(['\n', '\r'], " ")
    );
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?
        .write_all(line.as_bytes())?;
    Ok(())
}

/// `update --stop <db>...`: asks each running Update to stop and waits for
/// its lock to go. Exit 0 if all stopped, 1 if none was running, 2 on a
/// timeout or error.
fn stop(cli: &Cli, args: &UpdateArgs) -> Result<u8, Failure> {
    let data_dir = crate::resolve_data_dir(cli)?;
    let runtime_dir = default_runtime_dir(&data_dir);
    // all names first: a typo must not leave half of them stopped
    if let Some(bad) = args.databases.iter().find(|n| !valid_database_name(n)) {
        return Err(Failure(format!("invalid database name `{bad}`")));
    }
    let (mut idle, mut failed) = (0, 0);
    for name in &args.databases {
        match request_stop(&runtime_dir, &data_dir, name) {
            Ok(false) => {
                idle += 1;
                emit(|o| writeln!(o, "{name}: not running"))?;
            }
            Ok(true) if wait_until_idle(&data_dir, name, STOP_WAIT) => {
                emit(|o| writeln!(o, "{name}: stopped"))?;
            }
            Ok(true) => {
                failed += 1;
                tracing::error!(
                    "error: {name}: still running after {} s",
                    STOP_WAIT.as_secs()
                );
            }
            Err(e) => {
                failed += 1;
                tracing::error!("error: {name}: cannot request a stop: {e}");
            }
        }
    }
    Ok(if failed > 0 {
        2
    } else if idle > 0 {
        1
    } else {
        0
    })
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// One live line for a snapshot, cut to `width` columns.
fn progress_line(db: &str, p: &UpdateProgress, width: usize) -> String {
    let phase = match p.phase {
        UpdatePhase::Scanning => "scanning",
        UpdatePhase::Building => "building index",
        UpdatePhase::Writing => "writing index",
    };
    let line = format!(
        "{db}: {phase}: {} files, {} folders, {}{}",
        p.files,
        p.folders,
        human_size(p.bytes),
        if p.errors > 0 {
            format!(", {} errors", p.errors)
        } else {
            String::new()
        }
    );
    line.chars().take(width.saturating_sub(1)).collect()
}

/// Columns of the terminal on stderr (ioctl), else `$COLUMNS`, else 80.
fn terminal_width() -> usize {
    #[cfg(unix)]
    {
        let mut ws = libc::winsize {
            ws_row: 0,
            ws_col: 0,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: TIOCGWINSZ fills the winsize we pass for fd 2.
        let ok = unsafe { libc::ioctl(2, libc::TIOCGWINSZ, &mut ws) } == 0;
        if ok && ws.ws_col > 0 {
            return usize::from(ws.ws_col);
        }
    }
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(80)
}

fn run_updates(env: &Env, args: &UpdateArgs, failures: &mut Vec<String>) -> Result<u8, Failure> {
    let all = env.config.databases();
    if all.is_empty() {
        return Err(Failure("the config defines no databases".into()));
    }
    let chosen: Vec<&DatabaseDef> = if args.databases.is_empty() {
        all.iter().collect()
    } else {
        let mut seen = std::collections::HashSet::new();
        args.databases
            .iter()
            .filter(|name| seen.insert(name.as_str()))
            .map(|name| {
                env.config
                    .database(name)
                    .ok_or_else(|| Failure(format!("unknown database `{name}`")))
            })
            .collect::<Result<_, _>>()?
    };
    let trigger = match args.trigger {
        Some(TriggerArg::Hand) => UpdateTrigger::Hand,
        Some(TriggerArg::Timer) => UpdateTrigger::Timer,
        Some(TriggerArg::Gui) => UpdateTrigger::Gui,
        None if args.log.is_some() => UpdateTrigger::Timer,
        None => UpdateTrigger::Hand,
    };
    let runtime_dir = default_runtime_dir(&env.data_dir);
    let live = std::io::stderr().is_terminal();
    let mut failed = 0;
    let mut cancelled = false;
    for db in chosen {
        emit(|o| writeln!(o, "updating {}...", db.name()))?;
        let started = Instant::now();
        let show = |p: &UpdateProgress| {
            let mut e = std::io::stderr().lock();
            let _ = write!(
                e,
                "\r\x1b[K{}",
                progress_line(db.name(), p, terminal_width())
            );
            let _ = e.flush();
        };
        let mut options = UpdateOptions::default().wait(args.wait);
        // Test-only: LOCATE64_UPDATE_POLL_MS shortens the stop-file poll, so
        // tests need not wait a second for it. Not documented for users.
        if let Some(ms) = std::env::var("LOCATE64_UPDATE_POLL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|ms| *ms > 0)
        {
            options = options.poll_interval(std::time::Duration::from_millis(ms));
        }
        if live {
            options = options.progress(&show);
        }
        let result = update_published(db, &env.data_dir, &runtime_dir, trigger, &options);
        if live {
            eprint!("\r\x1b[K");
        }
        match result {
            Err(UpdateError::Cancelled) => {
                emit(|o| writeln!(o, "{}: cancelled", db.name()))?;
                failures.push(format!("{}: cancelled", db.name()));
                cancelled = true;
            }
            Ok(report) => {
                let errors = report.errors();
                emit(|o| {
                    writeln!(
                        o,
                        "{}: {} entries in {:.2?}, {} errors, skipped {} excluded directories",
                        db.name(),
                        report.entries(),
                        started.elapsed(),
                        errors.count(),
                        report.excluded_dirs()
                    )
                })?;
                // Straight to stderr, unstamped and whatever the log level: these
                // lines are the protocol with the GUI, which parses them
                // (`parse_path_error_line`). The second exception, with the
                // progress line, to logging through `tracing`.
                for e in errors.paths() {
                    write_path_error(&mut std::io::stderr(), &e.path, &e.message);
                }
            }
            Err(e) => {
                failed += 1;
                tracing::error!("error: {}: {e}", db.name());
                failures.push(format!("{}: {e}", db.name()));
            }
        }
    }
    Ok(if cancelled {
        EXIT_CANCELLED
    } else if failed > 0 {
        2
    } else {
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_error_line_is_unstamped_and_parses_for_the_gui() {
        let mut out = Vec::new();
        write_path_error(&mut out, "/data/secret", "permission denied");
        let line = String::from_utf8(out).unwrap();
        assert_eq!(
            locate64_core::parse_path_error_line(line.trim_end()),
            Some(("/data/secret", "permission denied")),
            "{line:?}"
        );
    }
}
