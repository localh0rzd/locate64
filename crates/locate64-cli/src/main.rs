//! The `locate64` command line: a thin layer over `locate64-core`.
//! It has no matching logic; flags are translated into Query text.
mod cli;
mod healthcheck_cmd;
mod logging;
mod output;
mod privdrop;
mod query_text;
mod remote_cmd;
mod schedule_cmd;
mod search_cmd;
mod serve_cmd;
mod service_binary_access;
mod service_cmd;
mod service_first_run;
#[cfg(windows)]
mod service_windows;
mod sync_cmd;
mod update_cmd;

use clap::Parser;
use cli::{Cli, Command};
use locate64_core::Config;
use std::path::PathBuf;
use std::process::ExitCode;

/// Exit status for errors (0 = Hits, 1 = no Hits, as in `grep`).
const EXIT_ERROR: u8 = 2;

/// A failure to report on stderr, exiting with status 2.
pub(crate) struct Failure(pub String);

impl<E: std::fmt::Display> From<E> for Failure {
    fn from(e: E) -> Failure {
        Failure(e.to_string())
    }
}

pub(crate) struct Env {
    pub config: Config,
    pub data_dir: PathBuf,
    /// The `--config`/`--data-dir` the user passed, as text to repeat in hints.
    pub hint_flags: String,
}

/// Writes to stdout, treating a closed pipe (`| head`) as a quiet stop.
pub(crate) fn emit(
    f: impl FnOnce(&mut dyn std::io::Write) -> std::io::Result<()>,
) -> Result<(), Failure> {
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    match f(&mut out).and_then(|()| out.flush()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

pub(crate) fn shell_word(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    let plain = !s.is_empty()
        && !s.starts_with('~')
        && s.chars()
            .all(|c| c.is_alphanumeric() || "/._-+=:,@%~".contains(c));
    if plain {
        s.into_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// `--data-dir`, or the default data directory.
pub(crate) fn resolve_data_dir(cli: &Cli) -> Result<PathBuf, Failure> {
    match &cli.data_dir {
        Some(p) => Ok(p.clone()),
        None => locate64_core::default_data_dir()
            .ok_or_else(|| Failure("cannot determine the data directory; use --data-dir".into())),
    }
}

/// `--config`, or the default config file.
pub(crate) fn resolve_config_path(cli: &Cli) -> Result<PathBuf, Failure> {
    match &cli.config {
        Some(p) => Ok(p.clone()),
        None => locate64_core::default_config_path()
            .ok_or_else(|| Failure("cannot determine the config directory; use --config".into())),
    }
}

/// The two lines naming the config file and the Local data directory in use, each
/// with where it came from.
pub(crate) fn location_lines(cli: &Cli) -> Result<[String; 2], Failure> {
    let source = |flag: &Option<PathBuf>, name: &str| match flag {
        Some(_) => format!("from {name}"),
        None => "default".to_string(),
    };
    Ok([
        format!(
            "Config file: {} ({})",
            resolve_config_path(cli)?.display(),
            source(&cli.config, "--config")
        ),
        format!(
            "Local data directory: {} ({})",
            resolve_data_dir(cli)?.display(),
            source(&cli.data_dir, "--data-dir")
        ),
    ])
}

/// Logs the lines of [`location_lines`] at `level` (info for `update`, debug for
/// `search`, whose stdout carries Hits) and returns them; none when a path
/// cannot be determined (the command then fails with that error itself).
pub(crate) fn log_locations(cli: &Cli, level: tracing::Level) -> Option<[String; 2]> {
    let lines = location_lines(cli).ok()?;
    for l in &lines {
        match level {
            tracing::Level::DEBUG => tracing::debug!("{l}"),
            _ => tracing::info!("{l}"),
        }
    }
    Some(lines)
}

pub(crate) fn load_env(cli: &Cli) -> Result<Env, Failure> {
    let config_path = resolve_config_path(cli)?;
    let config = Config::load(&config_path)?;
    let data_dir = resolve_data_dir(cli)?;
    let mut hint_flags = String::new();
    if let Some(p) = &cli.config {
        hint_flags += &format!(" --config {}", shell_word(p));
    }
    if let Some(p) = &cli.data_dir {
        hint_flags += &format!(" --data-dir {}", shell_word(p));
    }
    Ok(Env {
        config,
        data_dir,
        hint_flags,
    })
}

fn main() -> ExitCode {
    // before anything else: the Server re-runs this executable as its SVG renderer
    locate64_server::svg_render::run_if_requested();
    let cli = Cli::parse();
    if !matches!(cli.command, Command::Serve(_)) {
        // `serve` reads `log_level` from its seed file first, so it installs its own
        if let Err(Failure(message)) =
            logging::init(cli.verbosity(), logging::configured_from_env().as_deref())
        {
            eprintln!("error: {message}");
            return ExitCode::from(EXIT_ERROR);
        }
    }
    let result = match &cli.command {
        // the Server's `--config` is its optional seed file, not the local config
        Command::Serve(args) => serve_cmd::run(&cli, args),
        Command::Healthcheck(args) => healthcheck_cmd::run(&cli, args),
        Command::Schedule(args) => schedule_cmd::run(&cli, args),
        Command::Service(args) => service_cmd::run(&cli, args),
        Command::Remote(args) => remote_cmd::run(&cli, args),
        Command::Update(args) => update_cmd::run(&cli, args),
        Command::Search(args) => {
            log_locations(&cli, tracing::Level::DEBUG);
            load_env(&cli).and_then(|env| search_cmd::run(&env, args))
        }
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(Failure(message)) => {
            // unstamped on purpose: the GUI strips a leading `error: ` from the
            // stderr of the schedule commands (settings_schedule.rs)
            eprintln!("error: {message}");
            ExitCode::from(EXIT_ERROR)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_lines_say_default_unless_a_flag_gave_the_path() {
        let default = location_lines(&Cli::parse_from(["locate64", "update"]))
            .map_err(|f| f.0)
            .unwrap();
        assert!(
            default[0].starts_with("Config file: ") && default[0].ends_with(" (default)"),
            "{default:?}"
        );
        assert!(
            default[1].starts_with("Local data directory: ") && default[1].ends_with(" (default)"),
            "{default:?}"
        );
        let given = location_lines(&Cli::parse_from([
            "locate64",
            "--config",
            "c.toml",
            "--data-dir",
            "d",
            "update",
        ]))
        .map_err(|f| f.0)
        .unwrap();
        assert_eq!(
            given,
            [
                "Config file: c.toml (from --config)",
                "Local data directory: d (from --data-dir)"
            ]
        );
    }
}
