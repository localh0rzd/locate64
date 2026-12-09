//! The operational log of every `locate64` command (ADR-0015): `tracing`
//! events, filtered by level and written one line each to stderr, or for the
//! Windows Service to `serve.log`.
//!
//! The level comes from, last one winning: the default (info), the seed
//! file's `log_level` and `LOCATE64_LOG` (both arrive as
//! `ServerOptions::log_level`), then the flags `-q`, `-v` and `-vv`.
use crate::Failure;
use std::io::Write;
use std::path::PathBuf;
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
    fn flag(self) -> Option<(&'static str, &'static str)> {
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
/// means `off,locate64=debug`.
pub fn filter(verbosity: Verbosity, configured: Option<&str>) -> Result<EnvFilter, Failure> {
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
        Failure(format!(
            "invalid log level or filter `{directive}` (use error, warn, info, debug or trace, or a filter such as `debug,hyper=info`): {e}"
        ))
    })
}

fn is_level(text: &str) -> bool {
    ["error", "warn", "info", "debug", "trace"]
        .iter()
        .any(|level| text.eq_ignore_ascii_case(level))
}

/// One line per event: a UTC stamp (when `timestamps`), then the target unless it is
/// ours, then the message.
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
            write!(writer, "{} ", crate::update_cmd::utc_stamp(secs))?;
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

/// Whether lines carry their own time: not under systemd, where the journal
/// adds one.
pub fn stderr_timestamps() -> bool {
    std::env::var_os("JOURNAL_STREAM").is_none()
}

/// Appends each event to `path` as a line of the `update.log` format (its
/// stamp, newlines flattened).
#[derive(Clone)]
pub struct FileLog(pub PathBuf);

/// The text of one event, appended to the file when it is complete.
pub struct FileLine {
    path: PathBuf,
    text: Vec<u8>,
}

impl Write for FileLine {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for FileLine {
    fn drop(&mut self) {
        let text = String::from_utf8_lossy(&self.text);
        let _ = crate::update_cmd::append_log_line(&self.path, text.trim_end());
    }
}

impl<'a> MakeWriter<'a> for FileLog {
    type Writer = FileLine;

    fn make_writer(&'a self) -> FileLine {
        FileLine {
            path: self.0.clone(),
            text: Vec::new(),
        }
    }
}

/// Adds the `-v`, `-vv` or `-q` flag the Server was started with to the
/// debug line of its `log_level` setting. Call before [`init`], whose
/// `log filter` event follows the settings' lines.
pub fn note_flags(sources: &mut locate64_server::SettingSources, verbosity: Verbosity) {
    if let Some((flag, level)) = verbosity.flag() {
        sources.add_flag_layer("log_level", flag, level);
    }
}

/// Installs the subscriber of this process: events go to stderr.
pub fn init(verbosity: Verbosity, configured: Option<&str>) -> Result<(), Failure> {
    init_with(verbosity, configured, stderr_timestamps(), std::io::stderr)
}

fn init_with<W>(
    verbosity: Verbosity,
    configured: Option<&str>,
    timestamps: bool,
    writer: W,
) -> Result<(), Failure>
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let filter = filter(verbosity, configured)?;
    let shown = filter.to_string();
    install(subscriber(filter, timestamps, writer));
    tracing::debug!("log filter: {shown}");
    Ok(())
}

/// Installs the subscriber of the Windows Service: events go to `path`.
#[cfg_attr(
    not(windows),
    expect(dead_code, reason = "only the Windows Service logs to a file")
)]
pub fn init_file(
    verbosity: Verbosity,
    configured: Option<&str>,
    path: &std::path::Path,
) -> Result<(), Failure> {
    init_with(verbosity, configured, false, FileLog(path.to_path_buf()))
}

fn install(subscriber: impl tracing::Subscriber + Send + Sync) {
    // A second install (tests) keeps the first.
    let _ = tracing::subscriber::set_global_default(subscriber);
}

/// `LOCATE64_LOG`, for the commands that do not read a seed file.
pub fn configured_from_env() -> Option<String> {
    std::env::var("LOCATE64_LOG")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// A subscriber that keeps what it writes, for the tests that read the log.
#[cfg(test)]
pub(crate) mod capture {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    pub struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Buffer {
        pub fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }

        /// The default-level subscriber of `locate64`, writing here.
        pub fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync {
            let filter = filter(Verbosity::default(), None).map_err(|f| f.0).unwrap();
            subscriber(filter, false, self.clone())
        }
    }

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Buffer {
        type Writer = Buffer;

        fn make_writer(&'a self) -> Buffer {
            self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::capture::Buffer;
    use super::*;

    /// What `emit` logs under `verbosity` and `configured`.
    fn logged(
        verbosity: Verbosity,
        configured: Option<&str>,
        timestamps: bool,
        emit: impl FnOnce(),
    ) -> String {
        let out = Buffer::default();
        let subscriber = subscriber(
            filter(verbosity, configured).map_err(|f| f.0).unwrap(),
            timestamps,
            out.clone(),
        );
        tracing::subscriber::with_default(subscriber, emit);
        out.text()
    }

    fn every_level() {
        tracing::error!("an error");
        tracing::warn!("a warning");
        tracing::info!("an info");
        tracing::debug!("a debug");
        tracing::trace!("a trace");
    }

    const NONE: Verbosity = Verbosity {
        verbose: 0,
        quiet: false,
    };

    #[test]
    fn the_default_level_is_info_and_an_info_line_is_its_bare_text() {
        let text = logged(NONE, None, false, every_level);
        assert_eq!(text, "an error\na warning\nan info\n");
    }

    #[test]
    fn quiet_hides_info_but_keeps_warnings_and_errors() {
        let q = Verbosity {
            quiet: true,
            ..NONE
        };
        let text = logged(q, None, false, every_level);
        assert_eq!(text, "an error\na warning\n");
    }

    #[test]
    fn verbose_shows_debug_and_twice_shows_trace() {
        let v = Verbosity { verbose: 1, ..NONE };
        let text = logged(v, None, false, every_level);
        assert!(text.contains("a debug\n"), "{text}");
        assert!(!text.contains("a trace"), "{text}");
        let vv = Verbosity { verbose: 2, ..NONE };
        let text = logged(vv, None, false, every_level);
        assert!(text.contains("a trace\n"), "{text}");
    }

    #[test]
    fn a_configured_level_or_directive_is_honoured_and_flags_win_over_it() {
        let text = logged(NONE, Some("debug"), false, every_level);
        assert!(text.contains("a debug\n"), "{text}");
        let text = logged(NONE, Some("warn"), false, every_level);
        assert_eq!(text, "an error\na warning\n");
        let q = Verbosity {
            quiet: true,
            ..NONE
        };
        let text = logged(q, Some("debug"), false, every_level);
        assert!(!text.contains("an info"), "{text}");
        let v = Verbosity { verbose: 1, ..NONE };
        let text = logged(v, Some("error"), false, every_level);
        assert!(text.contains("a debug\n"), "{text}");
    }

    #[test]
    fn a_directive_can_name_a_dependency_and_dependencies_are_otherwise_hidden() {
        let from_dependency = || {
            tracing::info!(target: "hyper::proto", "from hyper");
            tracing::info!(target: "locate64_server::tls", "from us");
        };
        let text = logged(NONE, None, false, from_dependency);
        assert_eq!(text, "from us\n");
        let text = logged(NONE, Some("warn,hyper=info"), false, from_dependency);
        assert_eq!(text, "hyper::proto: from hyper\n");
        let vv = Verbosity { verbose: 2, ..NONE };
        let text = logged(vv, None, false, from_dependency);
        assert_eq!(text, "hyper::proto: from hyper\nfrom us\n");
    }

    #[test]
    fn a_bare_level_is_for_our_crates_alone_and_a_directive_is_taken_as_written() {
        let both = || {
            tracing::info!(target: "hyper::proto", "from hyper");
            tracing::debug!(target: "locate64_server::tls", "from us");
        };
        let text = logged(NONE, Some("debug"), false, both);
        assert_eq!(
            text,
            "from us
"
        );
        let text = logged(NONE, Some("DEBUG"), false, both);
        assert_eq!(
            text,
            "from us
"
        );
        let text = logged(NONE, Some("debug,hyper=info"), false, both);
        assert_eq!(
            text,
            "hyper::proto: from hyper
from us
"
        );
    }

    #[test]
    fn a_line_starts_with_a_utc_stamp_unless_the_journal_adds_one() {
        let text = logged(NONE, None, true, || tracing::info!("hello"));
        let (stamp, rest) = text.split_once(' ').unwrap();
        assert_eq!(rest, "hello\n");
        let shape: Vec<bool> = stamp.chars().map(|c| c.is_ascii_digit()).collect();
        assert_eq!(stamp.len(), 20, "{stamp}");
        assert!(
            stamp.ends_with('Z') && stamp.as_bytes()[10] == b'T',
            "{stamp}"
        );
        assert!(shape[0] && shape[3] && shape[18], "{stamp}");
        let text = logged(NONE, None, false, || tracing::info!("hello"));
        assert_eq!(text, "hello\n");
    }

    #[test]
    fn a_filter_that_does_not_parse_is_a_failure_that_says_so() {
        let bad = filter(NONE, Some("debug,=="));
        assert!(bad.is_err());
        let Err(Failure(message)) = filter(NONE, Some("loud[")) else {
            panic!("a bad directive was accepted");
        };
        assert!(message.contains("loud["), "{message}");
    }

    #[test]
    fn the_file_log_appends_update_log_lines() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("sub").join("serve.log");
        let subscriber = subscriber(
            filter(NONE, None).map_err(|f| f.0).unwrap(),
            false,
            FileLog(path.clone()),
        );
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("first");
            tracing::warn!("second");
        });
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].ends_with("Z first"), "{text}");
        assert!(lines[1].ends_with("Z second"), "{text}");
        assert_eq!(lines[0].find('Z'), Some(19), "{text}");
    }

    #[test]
    fn a_verbosity_flag_is_the_last_layer_of_the_log_level_line() {
        let env = |k: &str| (k == "LOCATE64_LOG").then(|| "info".to_string());
        let sources = |verbosity| {
            let mut options = locate64_server::ServerOptions::resolve(None, &env).unwrap();
            note_flags(&mut options.sources, verbosity);
            options
                .sources
                .layers
                .into_iter()
                .find(|l| l.starts_with("log_level: "))
                .unwrap()
        };
        let verbose = |verbose| Verbosity {
            verbose,
            quiet: false,
        };
        assert_eq!(
            sources(verbose(1)),
            "log_level: default info, seed file unset, LOCATE64_LOG info, -v → debug"
        );
        assert!(sources(verbose(2)).ends_with(", -vv → trace"));
        let quiet = Verbosity {
            verbose: 0,
            quiet: true,
        };
        assert!(sources(quiet).ends_with(", -q → warn"));
        assert!(sources(verbose(0)).ends_with("LOCATE64_LOG info → info"));
    }
}
