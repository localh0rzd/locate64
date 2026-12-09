//! The operational log of the GUI (ADR-0015): `tracing` events, filtered by
//! level and written one line each to stderr, never to a file. The levels and
//! the filter are `locate64_client::logging`'s, shared with the CLI: the
//! default is info, `LOCATE64_LOG` sets a level or a directive, and `-q`,
//! `-v` and `-vv` win over it.
use std::path::Path;
use tracing_subscriber::EnvFilter;

pub use locate64_client::logging::{Verbosity, filter, subscriber};

/// The filter for `verbosity` and `configured` (`LOCATE64_LOG`); a value that
/// does not parse never stops the GUI (the installer runs it hidden): the
/// default filter stands in, and the second part says that the value was ignored.
pub fn filter_or_default(
    verbosity: Verbosity,
    configured: Option<&str>,
) -> (EnvFilter, Option<String>) {
    match filter(verbosity, configured) {
        Ok(filter) => (filter, None),
        Err(why) => {
            let fallback = filter(verbosity, None).expect("the default filter parses");
            (
                fallback,
                Some(format!("locate64-gui: ignoring LOCATE64_LOG: {why}")),
            )
        }
    }
}

/// `LOCATE64_LOG`, when set and not empty.
pub fn configured_from_env() -> Option<String> {
    std::env::var("LOCATE64_LOG")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Installs the subscriber of this process: events go to stderr (with a UTC
/// stamp, except under systemd, where the journal adds the time). Never fails:
/// a bad `LOCATE64_LOG` is ignored with a warning.
pub fn init(verbosity: Verbosity, configured: Option<&str>) {
    let (filter, ignored) = filter_or_default(verbosity, configured);
    let timestamps = locate64_client::logging::stderr_timestamps();
    let shown = filter.to_string();
    // A second install keeps the first.
    let _ =
        tracing::subscriber::set_global_default(subscriber(filter, timestamps, std::io::stderr));
    tracing::debug!("log filter: {shown}");
    if let Some(warning) = ignored {
        tracing::warn!("{warning}");
    }
}

/// Where a path came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Default,
    /// The command-line flag that gave it, such as `--config`.
    Flag(&'static str),
}

impl Origin {
    /// `Flag(flag)` when the flag was `given`, else `Default`.
    pub fn of(given: bool, flag: &'static str) -> Origin {
        if given {
            Origin::Flag(flag)
        } else {
            Origin::Default
        }
    }
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::Default => write!(f, "default"),
            Origin::Flag(flag) => write!(f, "from {flag}"),
        }
    }
}

/// The startup summary at info level, in the CLI's wording: the config file,
/// the Local data directory (each with its source) and, when the config
/// loaded, each configured Server's address.
pub fn log_startup(
    config_path: &Path,
    config_origin: Origin,
    data_dir: &Path,
    data_dir_origin: Origin,
    config: Option<&locate64_core::Config>,
) {
    tracing::info!("Config file: {} ({config_origin})", config_path.display());
    tracing::info!(
        "Local data directory: {} ({data_dir_origin})",
        data_dir.display()
    );
    for server in config.map_or(&[][..], |c| c.servers()) {
        tracing::info!("Server: {}", server.url);
    }
}
