//! The GUI's operational log: startup lines and the `-v`/`-q` levels
//! (ADR-0015), as the CLI has them.

use locate64_core::Config;
use locate64_gui::logging::{self, Origin, Verbosity};
use std::path::Path;

const NONE: Verbosity = Verbosity {
    verbose: 0,
    quiet: false,
};

/// What `emit` logs under `verbosity` and a `LOCATE64_LOG` of `configured`.
fn logged_with(verbosity: Verbosity, configured: Option<&str>, emit: impl FnOnce()) -> Vec<String> {
    let capture = crate::test_log::LogCapture::default();
    let (filter, _) = logging::filter_or_default(verbosity, configured);
    let subscriber = logging::subscriber(filter, false, capture.clone());
    tracing::subscriber::with_default(subscriber, emit);
    capture.lines()
}

fn logged(verbosity: Verbosity, emit: impl FnOnce()) -> Vec<String> {
    logged_with(verbosity, None, emit)
}

fn startup(config: Option<&Config>, from_flags: bool) -> impl FnOnce() + '_ {
    move || {
        logging::log_startup(
            Path::new("/c/config.toml"),
            Origin::of(from_flags, "--config"),
            Path::new("/d"),
            Origin::of(from_flags, "--data-dir"),
            config,
        )
    }
}

#[test]
fn startup_names_the_config_file_the_local_data_directory_and_each_server() {
    let config = Config::parse(
        "[servers.'http://nas:8080']\nusername = 'u'\n[servers.'https://b.example']\nusername = 'u'\n",
    )
    .unwrap();
    let lines = logged(NONE, startup(Some(&config), false));
    assert_eq!(
        lines,
        [
            "Config file: /c/config.toml (default)",
            "Local data directory: /d (default)",
            "Server: http://nas:8080",
            "Server: https://b.example",
        ]
    );
}

#[test]
fn startup_says_which_flag_gave_a_path_and_needs_no_config() {
    let lines = logged(NONE, startup(None, true));
    assert_eq!(
        lines,
        [
            "Config file: /c/config.toml (from --config)",
            "Local data directory: /d (from --data-dir)",
        ]
    );
}

#[test]
fn quiet_hides_the_startup_lines_and_verbose_shows_debug_events() {
    let q = Verbosity {
        quiet: true,
        ..NONE
    };
    assert!(logged(q, startup(None, false)).is_empty());
    let v = Verbosity { verbose: 1, ..NONE };
    let lines = logged(
        v,
        || tracing::debug!(target: "locate64_gui::main", "a debug"),
    );
    assert_eq!(lines, ["a debug"]);
    assert!(
        logged(
            NONE,
            || tracing::debug!(target: "locate64_gui::main", "a debug")
        )
        .is_empty()
    );
}

#[test]
fn quiet_keeps_errors() {
    let q = Verbosity {
        quiet: true,
        ..NONE
    };
    let lines = logged(
        q,
        || tracing::error!(target: "locate64_gui::main", "locate64-gui: it broke"),
    );
    assert_eq!(lines, ["locate64-gui: it broke"]);
}

fn every_level() {
    tracing::debug!(target: "locate64_gui::main", "a debug");
    tracing::trace!(target: "locate64_gui::main", "a trace");
    tracing::debug!(target: "hyper::proto", "from hyper");
    tracing::info!(target: "hyper::proto", "info from hyper");
}

#[test]
fn twice_verbose_shows_trace_events_and_the_dependencies_own() {
    let vv = Verbosity { verbose: 2, ..NONE };
    assert_eq!(
        logged(vv, every_level),
        [
            "a debug",
            "a trace",
            "hyper::proto: from hyper",
            "hyper::proto: info from hyper"
        ]
    );
}

#[test]
fn a_locate64_log_level_shows_our_events_alone() {
    assert_eq!(logged_with(NONE, Some("debug"), every_level), ["a debug"]);
}

#[test]
fn a_locate64_log_directive_can_name_a_dependency() {
    assert_eq!(
        logged_with(NONE, Some("debug,hyper=info"), every_level),
        ["a debug", "hyper::proto: info from hyper"]
    );
}

#[test]
fn a_flag_wins_over_locate64_log() {
    let q = Verbosity {
        quiet: true,
        ..NONE
    };
    assert!(logged_with(q, Some("debug"), every_level).is_empty());
}

#[test]
fn a_locate64_log_that_does_not_parse_is_ignored_with_a_warning() {
    let (filter, ignored) = logging::filter_or_default(NONE, Some("debug,=="));
    let warning = ignored.expect("a warning");
    assert!(
        warning.starts_with("locate64-gui: ignoring LOCATE64_LOG: invalid log level or filter"),
        "{warning}"
    );
    // the default filter stands in: info shows, debug does not
    let capture = crate::test_log::LogCapture::default();
    tracing::subscriber::with_default(logging::subscriber(filter, false, capture.clone()), || {
        tracing::info!(target: "locate64_gui::main", "an info");
        tracing::debug!(target: "locate64_gui::main", "a debug");
    });
    assert_eq!(capture.lines(), ["an info"]);
    assert!(logging::filter_or_default(NONE, Some("debug")).1.is_none());
}
