//! Desktop integration: the platform trait through which the search window's
//! file commands reach the OS, and the host loop that maps commands to calls.
//! The trait knows nothing about Hits, Remap rules or Sources (ADR-0006): the
//! model has already remapped every path it hands over.

use locate64_core::search_window::{ActionTarget, Message, MessageArg, SearchWindowCommand};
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
}

/// The Fluent message for an open of `count` Hits that was declined.
pub fn open_many_declined(count: usize) -> Message {
    Message {
        id: "action-open-many-declined",
        args: vec![("count", MessageArg::Number(count as u64))],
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
        /// How many Hits.
        count: usize,
    },
}

/// Maps search-window commands to exactly one platform call each.
pub struct ActionHost<P> {
    platform: P,
    pending_open: Option<Vec<PathBuf>>,
}

impl<P: DesktopPlatform> ActionHost<P> {
    /// A host over `platform`.
    pub fn new(platform: P) -> Self {
        ActionHost {
            platform,
            pending_open: None,
        }
    }

    /// Executes a command this layer owns; any other command is ignored.
    pub fn execute(&mut self, command: SearchWindowCommand) -> Vec<HostEvent> {
        match command {
            SearchWindowCommand::Open { targets } => {
                let paths = local_paths(&targets);
                if paths.len() > OPEN_CONFIRM_THRESHOLD {
                    let count = paths.len();
                    self.pending_open = Some(paths);
                    return vec![HostEvent::ConfirmOpen { count }];
                }
                self.pending_open = None;
                self.open_events(&paths)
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
    pub fn confirm_open(&mut self) -> Vec<HostEvent> {
        match self.pending_open.take() {
            Some(paths) => self.open_events(&paths),
            None => Vec::new(),
        }
    }

    fn open_events(&self, paths: &[PathBuf]) -> Vec<HostEvent> {
        error_events(self.platform.open(paths), PlatformError::message)
    }

    /// Drops the Hits a [`HostEvent::ConfirmOpen`] asked about.
    pub fn cancel_open(&mut self) {
        self.pending_open = None;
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
