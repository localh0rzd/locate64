//! What the config file at startup allows: a normal start, a first run, or a
//! file that has to be fixed first. Settings can still open on a file that
//! parses as TOML but fails validation, so the user can fix it there.

use locate64_core::Config;
use locate64_core::settings_window::{Platform, SettingsWindow};
use std::path::Path;

/// The outcome of reading the config file at startup.
#[derive(Debug)]
pub enum StartupConfig {
    /// The file loaded.
    Loaded(Config),
    /// There is no file (first run): start as with an empty config.
    Missing,
    /// The file is well-formed TOML that fails validation. Settings opens on
    /// its text so the user can fix it there.
    Invalid(String),
    /// The file cannot be read or is not valid TOML. Settings cannot open it.
    Unparseable(String),
}

/// Reads the config file at `path`. This does not reuse `Config::load`
/// because a missing file must be told apart from an unreadable one.
pub fn startup_config(path: &Path) -> StartupConfig {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return StartupConfig::Missing,
        Err(e) => {
            return StartupConfig::Unparseable(with_restart_note(format!(
                "cannot read config {}: {e}",
                path.display()
            )));
        }
    };
    match Config::parse(&text) {
        Ok(config) => StartupConfig::Loaded(config),
        Err(e) => {
            let message = with_restart_note(format!("{}: {e}", path.display()));
            // The Settings model's own criterion for "can open this text":
            // `toml::from_str` would call well-formed TOML of the wrong shape
            // (`databases = 5`) unparseable, though Settings can open and fix it.
            if SettingsWindow::new(&text, Platform::default()).is_ok() {
                StartupConfig::Invalid(message)
            } else {
                StartupConfig::Unparseable(message)
            }
        }
    }
}

/// The message for a config that did not load.
// TODO(fluent)
fn with_restart_note(problem: String) -> String {
    format!("{problem}\n\nChanges you make to the config take effect after restarting locate64.")
}
