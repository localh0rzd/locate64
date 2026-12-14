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
    /// The content read by the last poll when it is the reported one.
    steady: Option<String>,
}

impl ConfigPoller {
    /// Watches `path`, whose content is `current` now.
    pub fn new(path: PathBuf, current: String) -> ConfigPoller {
        ConfigPoller {
            path,
            reported: current,
            candidate: None,
            steady: None,
        }
    }

    /// The content the last poll found to be the reported one: the file is
    /// as the window knows it (it may have gone through other texts between
    /// two polls, which no poll saw).
    pub fn steady(&self) -> Option<&str> {
        self.steady.as_deref()
    }

    /// Looks at the file: the new content when it differs from the last
    /// reported one and has not changed since the previous poll. A file that
    /// cannot be read, or is missing (an editor may replace it in two steps),
    /// is skipped.
    pub fn poll(&mut self) -> Option<String> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        if text == self.reported {
            self.candidate = None;
            self.steady = Some(text);
            return None;
        }
        self.steady = None;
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
    poller: ConfigPoller,
    interval: Duration,
    alive: impl Fn() -> bool,
    on_change: impl Fn(String),
) {
    watch_seen(poller, interval, alive, on_change, |_| {});
}

/// Like [`watch`]; `on_steady` is also told, after each poll that found the
/// file as the window knows it, the text it found.
pub fn watch_seen(
    mut poller: ConfigPoller,
    interval: Duration,
    alive: impl Fn() -> bool,
    on_change: impl Fn(String),
    on_steady: impl Fn(String),
) {
    while alive() {
        std::thread::sleep(interval);
        if !alive() {
            break;
        }
        if let Some(text) = poller.poll() {
            on_change(text);
        } else if let Some(text) = poller.steady() {
            on_steady(text.to_string());
        }
    }
}
