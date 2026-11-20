//! Notices changes to the config file made outside the Settings window. A
//! poll of the file's content is enough for a file this small, needs no
//! platform watcher, and the debounce falls out of it: a change counts once it
//! was seen unchanged on two polls in a row.

use std::path::PathBuf;
use std::time::Duration;

/// Compares the config file with the content last reported.
pub struct ConfigPoller {
    path: PathBuf,
    /// The content the window knows about.
    reported: String,
    /// A different content seen on the previous poll, not yet reported.
    candidate: Option<String>,
}

impl ConfigPoller {
    /// Watches `path`, whose content is `current` now.
    pub fn new(path: PathBuf, current: String) -> ConfigPoller {
        ConfigPoller {
            path,
            reported: current,
            candidate: None,
        }
    }

    /// Looks at the file: the new content when it differs from the last
    /// reported one and has not changed since the previous poll. A file that
    /// cannot be read, or is missing (an editor may replace it in two steps),
    /// is skipped.
    pub fn poll(&mut self) -> Option<String> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        if text == self.reported {
            self.candidate = None;
            return None;
        }
        if self.candidate.as_ref() == Some(&text) {
            self.candidate = None;
            self.reported = text.clone();
            return Some(text);
        }
        self.candidate = Some(text);
        None
    }
}

/// Polls every `interval` while `alive()` holds and passes each change to
/// `on_change`. Blocks; run it on its own thread.
pub fn watch(
    mut poller: ConfigPoller,
    interval: Duration,
    alive: impl Fn() -> bool,
    on_change: impl Fn(String),
) {
    while alive() {
        std::thread::sleep(interval);
        if !alive() {
            break;
        }
        if let Some(text) = poller.poll() {
            on_change(text);
        }
    }
}
