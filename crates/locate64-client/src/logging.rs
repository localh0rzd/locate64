//! The pieces of the operational log (ADR-0015) that the CLI and the GUI
//! share: the `-v`/`-vv`/`-q` flags, the level filter and the one-line format.
//! Each program installs its own subscriber from them.
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, MakeWriter};
use tracing_subscriber::registry::LookupSpan;

/// The `-v`/`-vv`/`-q` flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Verbosity {
    pub verbose: u8,
    pub quiet: bool,
}

impl Verbosity {
    /// The flag given and the level it sets, when there is one: `-q` beats
    /// `-v`, and more than `-vv` is `-vv`. The one place the flags are read.
    pub fn flag(self) -> Option<(&'static str, &'static str)> {
        match self {
            Verbosity { quiet: true, .. } => Some(("-q", "warn")),
            Verbosity { verbose: 0, .. } => None,
            Verbosity { verbose: 1, .. } => Some(("-v", "debug")),
            _ => Some(("-vv", "trace")),
        }
    }
}

/// The target prefix of our own crates.
const OURS: &str = "locate64";

/// The filter for `verbosity`, else for `configured` (a level or an
/// `EnvFilter` directive from `LOCATE64_LOG` or the seed file), else the
/// default level. Our own crates (every target starts with `locate64`) show at
/// the chosen level; dependencies show only at trace, or when a directive
/// names them. A bare level is such a choice for our crates alone, so `debug`
/// means `off,locate64=debug`. The error says what was wrong.
pub fn filter(verbosity: Verbosity, configured: Option<&str>) -> Result<EnvFilter, String> {
    let directive = match (verbosity.flag(), configured) {
        (Some((_, "trace")), _) => "trace".to_string(),
        (Some((_, level)), _) => format!("off,{OURS}={level}"),
        (None, Some(text)) if is_level(text) => {
            format!("off,{OURS}={}", text.to_ascii_lowercase())
        }
        (None, Some(text)) => text.to_string(),
        (None, None) => format!("off,{OURS}=info"),
    };
    EnvFilter::try_new(&directive).map_err(|e| {
        format!(
            "invalid log level or filter `{directive}` (use error, warn, info, debug or trace, or a filter such as `debug,hyper=info`): {e}"
        )
    })
}

fn is_level(text: &str) -> bool {
    ["error", "warn", "info", "debug", "trace"]
        .iter()
        .any(|level| text.eq_ignore_ascii_case(level))
}

/// `YYYY-MM-DDTHH:MM:SSZ` in UTC: the stamp that starts each log line, which
/// sorts as text.
pub fn utc_stamp(secs: i64) -> String {
    let t = locate64_core::civil_from_unix(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// Whether lines carry their own time: not under systemd, where the journal
/// adds one.
pub fn stderr_timestamps() -> bool {
    std::env::var_os("JOURNAL_STREAM").is_none()
}

/// One line per event: a UTC stamp (when `timestamps`), then the target unless
/// it is ours, then the message.
struct Line {
    timestamps: bool,
}

impl<S, N> FormatEvent<S, N> for Line
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        if self.timestamps {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            write!(writer, "{} ", utc_stamp(secs))?;
        }
        let meta = event.metadata();
        if !meta.target().starts_with(OURS) {
            write!(writer, "{}: ", meta.target())?;
        }
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

/// A subscriber that writes to `writer`; `timestamps` starts each line with a
/// UTC stamp.
pub fn subscriber<W>(
    filter: EnvFilter,
    timestamps: bool,
    writer: W,
) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .event_format(Line { timestamps })
        .finish()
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

/// The two lines naming the config file and the Local data directory in use,
/// each with where it came from. The CLI and the GUI both start with them.
pub fn location_lines(
    config_path: &std::path::Path,
    config_origin: Origin,
    data_dir: &std::path::Path,
    data_dir_origin: Origin,
) -> [String; 2] {
    [
        format!("Config file: {} ({config_origin})", config_path.display()),
        format!(
            "Local data directory: {} ({data_dir_origin})",
            data_dir.display()
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn location_lines_name_each_path_with_its_origin() {
        assert_eq!(
            location_lines(
                Path::new("c.toml"),
                Origin::of(true, "--config"),
                Path::new("d"),
                Origin::of(false, "--data-dir"),
            ),
            [
                "Config file: c.toml (from --config)",
                "Local data directory: d (default)"
            ]
        );
    }
}
