//! Captures the events of a test's Server through a `tracing` subscriber,
//! one line per event with only its message, at the default level (info), or
//! at debug for `install_debug`. Shared by the unit tests and, through
//! `#[path]`, the integration tests.
#![allow(dead_code)]
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tracing_subscriber::fmt::MakeWriter;

thread_local! {
    /// The capture of this thread, ended with the thread.
    static GUARD: std::cell::RefCell<Option<tracing::subscriber::DefaultGuard>> = const { std::cell::RefCell::new(None) };
}

/// The lines logged since `install`.
#[derive(Clone, Default)]
pub struct LogCapture {
    lines: Arc<Mutex<Vec<String>>>,
    logged: Arc<Notify>,
}

/// Collects the text of one event, then files its lines when dropped.
pub struct EventWriter {
    text: Vec<u8>,
    capture: LogCapture,
}

impl std::io::Write for EventWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for EventWriter {
    fn drop(&mut self) {
        let text = String::from_utf8_lossy(&self.text);
        let mut lines = self.capture.lines.lock().unwrap();
        lines.extend(text.lines().map(str::to_string));
        drop(lines);
        self.capture.logged.notify_waiters();
    }
}

impl<'a> MakeWriter<'a> for LogCapture {
    type Writer = EventWriter;

    fn make_writer(&'a self) -> EventWriter {
        EventWriter {
            text: Vec::new(),
            capture: self.clone(),
        }
    }
}

impl LogCapture {
    /// Starts capturing the events of this thread, and of the tasks and
    /// blocking work a Server started on it spawns (`crate::task`). It lasts as
    /// long as the thread; a second `install` on it replaces the first.
    pub fn install() -> LogCapture {
        Self::install_at(tracing::Level::INFO)
    }

    /// [`install`](Self::install) at debug level, as with `-v`.
    pub fn install_debug() -> LogCapture {
        Self::install_at(tracing::Level::DEBUG)
    }

    fn install_at(level: tracing::Level) -> LogCapture {
        let capture = LogCapture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_max_level(level)
            .without_time()
            .with_target(false)
            .with_level(false)
            .with_ansi(false)
            .finish();
        // The previous capture of this thread goes first, so the guards unwind in order.
        GUARD.with(|g| drop(g.borrow_mut().take()));
        let guard = tracing::subscriber::set_default(subscriber);
        GUARD.with(|g| *g.borrow_mut() = Some(guard));
        capture
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    /// Waits for a line that contains `text`, and returns it.
    pub async fn line_containing(&self, text: &str) -> String {
        let wait = async {
            loop {
                let logged = self.logged.notified();
                if let Some(l) = self.lines().into_iter().find(|l| l.contains(text)) {
                    return l;
                }
                logged.await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .unwrap_or_else(|_| panic!("no log line with `{text}`; got {:?}", self.lines()))
    }
}
