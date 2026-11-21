//! Desktop integration: the platform trait through which the search window's
//! file commands reach the OS, and the host loop that maps commands to calls.
//! The trait knows nothing about Hits, Remap rules or Sources (ADR-0006): the
//! model has already remapped every path it hands over.

use locate64_core::search_window::{ActionTarget, Message, SearchWindowCommand};
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::LinuxPlatform;

/// The platform of the running OS. Only Linux is implemented so far
/// (desktop-integration/02 and /04 add Windows and macOS).
#[cfg(target_os = "linux")]
pub type NativePlatform = LinuxPlatform;
/// The platform of the running OS: every call fails until it is implemented.
#[cfg(not(target_os = "linux"))]
pub type NativePlatform = Unsupported;

/// A platform that does nothing and fails every call.
#[derive(Default)]
pub struct Unsupported;

impl DesktopPlatform for Unsupported {
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
}

/// Opening more Hits than this asks for confirmation first.
pub const OPEN_CONFIRM_THRESHOLD: usize = 10;

/// Why a platform call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformError {
    /// The file is gone.
    NotFound,
    /// The OS refused access.
    PermissionDenied,
    /// No application is registered for the file.
    NoHandler,
    /// Anything else.
    Failed,
}

impl PlatformError {
    /// The Fluent message for a failed open or reveal.
    pub fn message(self) -> Message {
        Message::plain(match self {
            PlatformError::NotFound => "action-error-not-found",
            PlatformError::PermissionDenied => "action-error-permission-denied",
            PlatformError::NoHandler => "action-error-no-handler",
            PlatformError::Failed => "action-error-failed",
        })
    }
}

/// What the OS does for the search window. Paths are local, already remapped.
pub trait DesktopPlatform {
    /// Opens each path with its default application (a folder in the file
    /// manager). Tries every path; on failure returns the first error.
    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError>;
    /// Shows the paths in their folders, selected where the file manager
    /// supports it. Acts on every path it can; on failure returns the first error.
    fn reveal(&self, paths: &[PathBuf]) -> Result<(), PlatformError>;
    /// Puts `text` on the clipboard.
    fn copy_paths(&self, text: &str) -> Result<(), PlatformError>;
    /// Opens an `http(s)` URL in the system's default browser; returns once
    /// the browser has been launched. A platform without an implementation
    /// fails.
    // TODO(desktop-integration/02, /04): Windows and macOS.
    fn open_url(&self, _url: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
}

/// What the host loop asks the window to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent {
    /// An action failed; show the message.
    Error(Message),
    /// `count` Hits are about to be opened: ask, then call
    /// [`ActionHost::confirm_open`] or [`ActionHost::cancel_open`].
    ConfirmOpen {
        /// Names the question; answers carry it back, and an answer to an
        /// older question is ignored.
        id: u64,
        /// How many Hits.
        count: usize,
    },
    /// The question that was up is void (another open replaced it): close its
    /// dialog without answering.
    ConfirmDismissed,
}

/// Maps search-window commands to exactly one platform call each.
pub struct ActionHost<P> {
    platform: P,
    /// The question being asked: its id and the paths it would open.
    pending_open: Option<(u64, Vec<PathBuf>)>,
    next_question: u64,
}

impl<P: DesktopPlatform> ActionHost<P> {
    /// A host over `platform`.
    pub fn new(platform: P) -> Self {
        ActionHost {
            platform,
            pending_open: None,
            next_question: 0,
        }
    }

    /// Executes a command this layer owns; any other command is ignored.
    pub fn execute(&mut self, command: SearchWindowCommand) -> Vec<HostEvent> {
        match command {
            SearchWindowCommand::Open { targets } => {
                let paths = local_paths(&targets);
                if paths.len() > OPEN_CONFIRM_THRESHOLD {
                    let count = paths.len();
                    self.next_question += 1;
                    let id = self.next_question;
                    self.pending_open = Some((id, paths));
                    return vec![HostEvent::ConfirmOpen { id, count }];
                }
                // A new open replaces a question that is still up.
                let mut events = Vec::new();
                if self.pending_open.take().is_some() {
                    events.push(HostEvent::ConfirmDismissed);
                }
                events.extend(self.open_events(&paths));
                events
            }
            SearchWindowCommand::OpenFolder { targets } => error_events(
                self.platform.reveal(&local_paths(&targets)),
                PlatformError::message,
            ),
            SearchWindowCommand::CopyToClipboard { text } => {
                error_events(self.platform.copy_paths(&text), |_| {
                    Message::plain("action-error-copy-failed")
                })
            }
            _ => Vec::new(),
        }
    }

    /// Opens the Hits a [`HostEvent::ConfirmOpen`] asked about.
    pub fn confirm_open(&mut self, id: u64) -> Vec<HostEvent> {
        match self.pending_open.take() {
            Some((pending, paths)) if pending == id => self.open_events(&paths),
            other => {
                // An answer to an older question leaves the newer one alone.
                self.pending_open = other;
                Vec::new()
            }
        }
    }

    fn open_events(&self, paths: &[PathBuf]) -> Vec<HostEvent> {
        error_events(self.platform.open(paths), PlatformError::message)
    }

    /// Drops the Hits a [`HostEvent::ConfirmOpen`] asked about.
    pub fn cancel_open(&mut self, id: u64) {
        if self.pending_open.as_ref().is_some_and(|(p, _)| *p == id) {
            self.pending_open = None;
        }
    }
}

fn local_paths(targets: &[ActionTarget]) -> Vec<PathBuf> {
    targets.iter().map(|t| PathBuf::from(&t.path)).collect()
}

fn error_events(
    result: Result<(), PlatformError>,
    message: impl FnOnce(PlatformError) -> Message,
) -> Vec<HostEvent> {
    match result {
        Ok(()) => Vec::new(),
        Err(e) => vec![HostEvent::Error(message(e))],
    }
}
