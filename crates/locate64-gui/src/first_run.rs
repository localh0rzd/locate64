//! The host half of the first-run offer (Linux has no installer): reads the
//! profile into the model's state, runs the commands the user consented to
//! and remembers that the question was answered.

use crate::desktop::DesktopPlatform;
use crate::settings_schedule::{ScheduleRunner, install, query};
use locate64_core::first_run::{Consent, FirstRunCommand, FirstRunOffer, FirstRunState, commands};
use locate64_core::settings_window::SettingsWindowEvent;
use std::path::{Path, PathBuf};

/// The file in the config directory that records an answer.
const MARKER: &str = "first-run-answered";

/// Whether the offer was answered (either way) in this config directory.
pub fn answered(config_dir: &Path) -> bool {
    config_dir.join(MARKER).exists()
}

fn record_answer(config_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    std::fs::write(config_dir.join(MARKER), "")
}

/// A GUI profile asked to set itself up.
pub struct FirstRun<'a> {
    platform: &'a dyn DesktopPlatform,
    /// `None`: no `locate64` CLI next to the GUI, or no timer backend.
    scheduler: Option<&'a dyn ScheduleRunner>,
    exe: PathBuf,
    config_dir: &'a Path,
    /// The package (a Flatpak) already handles `locate64://` links.
    protocol_handled_by_package: bool,
}

impl<'a> FirstRun<'a> {
    /// `exe` is the GUI program that would be registered.
    pub fn new(
        platform: &'a dyn DesktopPlatform,
        scheduler: Option<&'a dyn ScheduleRunner>,
        exe: PathBuf,
        config_dir: &'a Path,
    ) -> FirstRun<'a> {
        FirstRun {
            platform,
            scheduler,
            exe,
            config_dir,
            protocol_handled_by_package: false,
        }
    }

    /// The package's own desktop file handles `locate64://`: never offer to register it.
    pub fn protocol_handled_by_package(mut self) -> FirstRun<'a> {
        self.protocol_handled_by_package = true;
        self
    }

    /// What to ask the user, if anything. Only reads state.
    pub fn offer(&self) -> Option<FirstRunOffer> {
        // Answered already: do not even run `locate64 schedule status`.
        if answered(self.config_dir) {
            return None;
        }
        let schedule_installed = match self.scheduler {
            // Nothing to install it with: not offered.
            None => true,
            Some(runner) => !matches!(
                query(Some(runner)),
                SettingsWindowEvent::ScheduleStatusReported { result: Ok(None) }
            ),
        };
        locate64_core::first_run::offer(&FirstRunState {
            answered: answered(self.config_dir),
            protocol_registered: self.protocol_handled_by_package
                || self.platform.protocol_registered(),
            schedule_installed,
        })
    }

    /// Runs what `consent` allows, remembers the answer and returns what
    /// failed, as lines for the user.
    pub fn respond(&self, offer: &FirstRunOffer, consent: Consent) -> Vec<String> {
        let mut problems = Vec::new();
        for command in commands(offer, consent) {
            match command {
                FirstRunCommand::RegisterProtocol => {
                    if self.platform.register_protocol(&self.exe).is_err() {
                        problems.push("Could not register locate64:// links.".to_string());
                    }
                }
                FirstRunCommand::InstallSchedule(schedule) => {
                    if let SettingsWindowEvent::ScheduleChanged { result: Err(e) } =
                        install(self.scheduler, schedule)
                    {
                        problems.push(format!("Could not install the schedule: {}", e.problem));
                    }
                }
            }
        }
        if let Err(e) = record_answer(self.config_dir) {
            problems.push(format!("Could not remember the answer: {e}"));
        }
        problems
    }
}
