//! Desktop integration: the platform trait through which the search window's
//! file commands reach the OS, and the host loop that maps commands to calls.
//! The trait knows nothing about Hits, Remap rules or Sources (ADR-0006): the
//! model has already remapped every path it hands over.

use locate64_core::search_window::{ActionTarget, Message, SearchWindowCommand};
use locate64_core::settings_window::{ColorScheme, SettingsWindowEvent};
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_clipboard;
#[cfg(target_os = "linux")]
mod linux_handlers;
pub mod os_appearance;
#[cfg(target_os = "linux")]
pub use linux::LinuxPlatform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_handlers;
#[cfg(windows)]
mod windows_shell_menu;
#[cfg(windows)]
mod windows_transfer;
#[cfg(windows)]
pub use windows::WindowsPlatform;

/// The platform of the running OS. Linux and Windows are implemented; macOS
/// is not planned (desktop-integration/02).
#[cfg(target_os = "linux")]
pub type NativePlatform = LinuxPlatform;
#[cfg(windows)]
pub type NativePlatform = WindowsPlatform;
/// The platform of the running OS: every call fails until it is implemented.
#[cfg(not(any(target_os = "linux", windows)))]
pub type NativePlatform = Unsupported;

/// The platform on OSes without file, clipboard or URL commands yet: those
/// calls fail. On macOS its theme and locale come from the command line
/// tools; elsewhere the locale comes from the environment.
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
    // macOS: theme and locale through the OS's command line tools.
    #[cfg(target_os = "macos")]
    fn watch_theme(&self, on_change: Box<dyn Fn(ColorScheme) + Send>) {
        os_appearance::command_line::watch_theme(on_change);
    }
    #[cfg(target_os = "macos")]
    fn locale(&self) -> Option<String> {
        os_appearance::command_line::locale()
    }
    #[cfg(not(target_os = "macos"))]
    fn locale(&self) -> Option<String> {
        os_appearance::locale_from_env()
    }
}

/// Opening more Hits than this asks for confirmation first.
pub const OPEN_CONFIRM_THRESHOLD: usize = 10;

/// An application the OS registers for a file type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handler {
    /// The OS's own identifier (desktop file id, ProgID, bundle path); only
    /// meaningful to the platform that produced it.
    pub id: String,
    /// The name to show.
    pub name: String,
    /// The icon: a theme icon name or an image path, where the OS gives one.
    /// Windows: `path,index` of an `.exe`/`.dll`/`.ico`; packaged apps whose
    /// icon is an indirect resource string that does not resolve to a file
    /// have none.
    pub icon: Option<String>,
    /// The OS's default application for the file(s).
    pub is_default: bool,
}

/// The handlers that handle every one of `paths`: see
/// [`DesktopPlatform::handlers_for`].
pub fn handlers_for<P: DesktopPlatform + ?Sized>(
    platform: &P,
    paths: &[PathBuf],
) -> Result<Vec<Handler>, PlatformError> {
    platform.handlers_for(paths)
}

/// The handlers present in every list, in the first list's order. A handler
/// is the default only if it is the default of every list. No lists give an
/// empty result.
pub fn common_handlers(lists: impl IntoIterator<Item = Vec<Handler>>) -> Vec<Handler> {
    let mut common: Option<Vec<Handler>> = None;
    for list in lists {
        common = Some(match common {
            None => list,
            Some(so_far) => so_far
                .into_iter()
                .filter_map(|mut h| {
                    let other = list.iter().find(|o| o.id == h.id)?;
                    h.is_default &= other.is_default;
                    Some(h)
                })
                .collect(),
        });
    }
    common.unwrap_or_default()
}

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

/// A point in a window's client area, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientPoint {
    /// From the left edge.
    pub x: i32,
    /// From the top edge.
    pub y: i32,
}

/// Where and for what the OS's own file menu is shown (Windows: the Explorer
/// context menu).
pub struct ShellMenuRequest<'a> {
    /// The files; the menu is for those in the first one's folder.
    pub paths: &'a [PathBuf],
    /// The main window's native handle (an `HWND` on Windows), 0 for none:
    /// the menu belongs to it, and what the menu starts is parented to it.
    pub window: isize,
    /// The menu's corner, in physical pixels from the window's client area.
    pub at: ClientPoint,
    /// Shift was held: also the extended verbs ("Copy as path", ...).
    pub extended: bool,
}

/// Shows the OS's file menu for `request.paths`; nothing happens where the
/// platform has none. It runs the menu to its end (a modal loop), so the GUI
/// calls it on the UI thread.
pub fn show_shell_menu<P: DesktopPlatform + ?Sized>(
    platform: &P,
    request: &ShellMenuRequest<'_>,
) -> Vec<HostEvent> {
    if !platform.has_shell_context_menu() {
        return Vec::new();
    }
    error_events(platform.shell_context_menu(request), PlatformError::message)
}

/// Opens `dir` in the platform file manager, making it first when it does not
/// exist yet (a Local data directory is only created by the first Update).
/// A failure is logged here, with its cause, and returned.
pub fn open_folder<P: DesktopPlatform + ?Sized>(
    platform: &P,
    dir: &std::path::Path,
) -> Result<(), PlatformError> {
    if !dir.exists()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        tracing::error!("cannot create {}: {e}", dir.display());
        return Err(match e.kind() {
            std::io::ErrorKind::PermissionDenied => PlatformError::PermissionDenied,
            _ => PlatformError::Failed,
        });
    }
    platform
        .open(std::slice::from_ref(&dir.to_path_buf()))
        .inspect_err(|e| {
            tracing::error!("cannot open {}: {e:?}", dir.display());
        })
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
    /// The most bytes of text [`DesktopPlatform::copy_paths`] can offer;
    /// `None` when there is no limit to speak of.
    fn max_copy_text(&self) -> Option<usize> {
        None
    }
    /// Whether [`DesktopPlatform::copy_files`] works here (mirrored into the
    /// model's `Platform::can_copy_files`).
    fn can_copy_files(&self) -> bool {
        false
    }
    /// Puts the files themselves on the clipboard ("Copy as file"), so that a
    /// file manager can paste them. A platform without it fails.
    // Windows: windows_transfer.rs. macOS: out of scope.
    fn copy_files(&self, _paths: &[PathBuf]) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// Whether [`DesktopPlatform::start_drag`] works here. Linux: no (see
    /// desktop-integration/07), so the host does not start drags there.
    fn can_drag_out(&self) -> bool {
        false
    }
    /// Starts an OS drag of the files, with their paths as text for text
    /// fields. Only called when [`DesktopPlatform::can_drag_out`].
    // Windows: windows_transfer.rs. macOS: out of scope.
    fn start_drag(&self, _paths: &[PathBuf]) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// Whether [`DesktopPlatform::shell_context_menu`] works here.
    fn has_shell_context_menu(&self) -> bool {
        false
    }
    /// Shows the OS's own context menu for the files and runs the chosen
    /// command; returns when the menu is gone. Only called when
    /// [`DesktopPlatform::has_shell_context_menu`], on the UI thread.
    // Windows: `IContextMenu` from `SHCreateDefaultContextMenu`. macOS: not planned.
    fn shell_context_menu(&self, _request: &ShellMenuRequest<'_>) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// The applications that handle every one of `paths` (see
    /// [`common_handlers`]). The default implementation asks
    /// [`DesktopPlatform::handlers_of`] per path; a platform that can answer
    /// a whole selection more cheaply overrides it.
    fn handlers_for(&self, paths: &[PathBuf]) -> Result<Vec<Handler>, PlatformError> {
        let lists: Result<Vec<_>, _> = paths.iter().map(|p| self.handlers_of(p)).collect();
        lists.map(common_handlers)
    }
    /// The applications the OS registers for one file, the default marked.
    /// A platform without an implementation knows none.
    // Windows: `SHAssocEnumHandlers`. macOS: not planned.
    fn handlers_of(&self, _path: &Path) -> Result<Vec<Handler>, PlatformError> {
        Ok(Vec::new())
    }
    /// Opens every path with `handler` (one of `handlers_of` for them).
    fn open_with(&self, _handler: &Handler, _paths: &[PathBuf]) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// Whether [`DesktopPlatform::system_open_with_dialog`] works here.
    fn has_system_open_with_dialog(&self) -> bool {
        false
    }
    /// The OS's own "choose an application" picker for `path`; the OS opens
    /// the file with the choice.
    fn system_open_with_dialog(&self, _path: &Path) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// The extensions (lower case, no dot) whose icon depends on the file
    /// itself on this OS, so that only those files get a per-file lookup.
    /// Windows: `exe`, `ico`, `lnk`; Linux: `desktop`.
    fn per_file_icon_extensions() -> &'static [&'static str]
    where
        Self: Sized,
    {
        &[]
    }
    /// The OS file-type icon of `target` at about `size` pixels, in the dark
    /// or light colours (desktop-integration/06); `None` where the OS has
    /// none or this platform cannot tell. May block (files): call from a
    /// worker thread, as [`crate::icons::IconService`] does.
    // Linux: freedesktop icon theme; Windows: shell image lists (not
    // theme-aware, `dark` is ignored). macOS: not planned.
    fn icon_for(
        &self,
        _target: crate::icons::IconTarget<'_>,
        _size: u32,
        _dark: bool,
    ) -> Option<crate::icons::IconImage> {
        None
    }
    /// Opens an `http(s)` URL in the system's default browser; returns once
    /// the browser has been launched. A platform without an implementation
    /// fails.
    // Windows: see `WindowsPlatform`. macOS: not planned (desktop-integration/02).
    fn open_url(&self, _url: &str) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// Registers `exe` as the per-user handler of `locate64://` links (no
    /// admin rights); it is started with the link as its argument.
    // Windows: see `WindowsPlatform` (registry `HKCU\Software\Classes\locate64`).
    // TODO(desktop-integration/09): macOS (`CFBundleURLTypes`).
    fn register_protocol(&self, _exe: &Path) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// Removes what [`DesktopPlatform::register_protocol`] wrote.
    fn unregister_protocol(&self) -> Result<(), PlatformError> {
        Err(PlatformError::Failed)
    }
    /// Whether this program is the registered `locate64://` handler.
    fn protocol_registered(&self) -> bool {
        false
    }
    /// Starts watching the OS's light/dark preference without blocking the
    /// caller: on a thread of its own the platform reads the current value
    /// and calls `on_change` with it, then again at each change, for the rest
    /// of the process. Until the first call (or on a platform that cannot
    /// tell) the scheme is light.
    fn watch_theme(&self, _on_change: Box<dyn Fn(ColorScheme) + Send>) {}
    /// The OS UI language code (`de-DE`, `en_US.UTF-8`), if known; the model
    /// maps it to a supported language and falls back to English.
    fn locale(&self) -> Option<String> {
        None
    }
}

/// Feeds the OS colour scheme, as the model event, to `send` whenever the
/// platform reports it (first at its first read). `send` may be called from
/// any thread; this does not block.
pub fn forward_os_theme<P: DesktopPlatform>(
    platform: &P,
    send: impl Fn(SettingsWindowEvent) + Send + 'static,
) {
    platform.watch_theme(Box::new(move |scheme| {
        send(SettingsWindowEvent::OsColorSchemeChanged(scheme))
    }));
}

/// The OS UI language code, read once per process (it is cheap, but may run
/// a tool on macOS).
pub fn native_locale() -> Option<String> {
    static LOCALE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    LOCALE
        .get_or_init(|| NativePlatform::default().locale())
        .clone()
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
    /// Open with ▸: offer `handlers` for the files. Answer with
    /// [`ActionHost::open_with`] or [`ActionHost::choose_other`], or drop it
    /// with [`ActionHost::cancel_open_with`].
    ChooseHandler {
        /// Names the question, as for [`HostEvent::ConfirmOpen`].
        id: u64,
        /// The apps that handle every file, the default marked.
        handlers: Vec<Handler>,
        /// Whether "Choose another app…" is offered.
        can_choose_other: bool,
    },
}

/// Maps search-window commands to exactly one platform call each.
pub struct ActionHost<P> {
    platform: P,
    /// The question being asked.
    pending_open: Option<PendingOpen>,
    next_question: u64,
    /// The Open with question being asked: its id, the paths, and the
    /// handlers that were offered for them.
    pending_open_with: Option<PendingOpenWith>,
}

/// An Open with question: its id, the paths, and the handlers offered for them.
struct PendingOpenWith {
    id: u64,
    paths: Vec<PathBuf>,
    handlers: Vec<Handler>,
}

/// An "open many" question: its id, the paths it would open, and the handler
/// to open them with (`None`: each one's default application).
struct PendingOpen {
    id: u64,
    paths: Vec<PathBuf>,
    with: Option<Handler>,
}

impl<P: DesktopPlatform> ActionHost<P> {
    /// A host over `platform`.
    pub fn new(platform: P) -> Self {
        ActionHost {
            platform,
            pending_open: None,
            next_question: 0,
            pending_open_with: None,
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
                    self.pending_open = Some(PendingOpen {
                        id,
                        paths,
                        with: None,
                    });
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
            SearchWindowCommand::OpenWith { targets } => {
                let paths = local_paths(&targets);
                match self.platform.handlers_for(&paths) {
                    Ok(handlers) => {
                        self.next_question += 1;
                        let id = self.next_question;
                        // The picker takes one path.
                        let can_choose_other =
                            paths.len() == 1 && self.platform.has_system_open_with_dialog();
                        self.pending_open_with = Some(PendingOpenWith {
                            id,
                            paths,
                            handlers: handlers.clone(),
                        });
                        vec![HostEvent::ChooseHandler {
                            id,
                            handlers,
                            can_choose_other,
                        }]
                    }
                    Err(e) => vec![HostEvent::Error(e.message())],
                }
            }
            SearchWindowCommand::CopyAsFile { targets } => error_events(
                self.platform.copy_files(&local_paths(&targets)),
                copy_failed,
            ),
            SearchWindowCommand::DragOut { targets } => {
                drag_out(&self.platform, &local_paths(&targets))
            }
            SearchWindowCommand::OpenUrl { url } => {
                // The Server only stores http(s) addresses; the host does not
                // hand anything else to the shell.
                if is_web_url(&url) {
                    error_events(self.platform.open_url(&url), PlatformError::message)
                } else {
                    vec![HostEvent::Error(PlatformError::Failed.message())]
                }
            }
            SearchWindowCommand::CopyToClipboard { text } => {
                error_events(self.platform.copy_paths(&text), copy_failed)
            }
            _ => Vec::new(),
        }
    }

    /// Opens the Hits a [`HostEvent::ConfirmOpen`] asked about.
    pub fn confirm_open(&mut self, id: u64) -> Vec<HostEvent> {
        match self.pending_open.take() {
            Some(PendingOpen {
                id: pending,
                paths,
                with,
            }) if pending == id => match with {
                None => self.open_events(&paths),
                Some(handler) => error_events(
                    self.platform.open_with(&handler, &paths),
                    PlatformError::message,
                ),
            },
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

    /// Launches the handler with id `handler_id` on the files of Open with
    /// question `id`; an answer to a stale or answered question does nothing.
    /// More files than [`OPEN_CONFIRM_THRESHOLD`] ask first.
    pub fn open_with(&mut self, id: u64, handler_id: &str) -> Vec<HostEvent> {
        let Some((paths, handlers)) = self.take_open_with(id) else {
            return Vec::new();
        };
        let Some(handler) = handlers.into_iter().find(|h| h.id == handler_id) else {
            return vec![HostEvent::Error(PlatformError::NoHandler.message())];
        };
        if paths.len() > OPEN_CONFIRM_THRESHOLD {
            let count = paths.len();
            self.next_question += 1;
            let id = self.next_question;
            let mut events = Vec::new();
            if self.pending_open.is_some() {
                events.push(HostEvent::ConfirmDismissed);
            }
            self.pending_open = Some(PendingOpen {
                id,
                paths,
                with: Some(handler),
            });
            events.push(HostEvent::ConfirmOpen { id, count });
            return events;
        }
        error_events(
            self.platform.open_with(&handler, &paths),
            PlatformError::message,
        )
    }

    /// Hands the first file of Open with question `id` to the OS's picker.
    pub fn choose_other(&mut self, id: u64) -> Vec<HostEvent> {
        match self
            .take_open_with(id)
            .and_then(|(p, _)| p.into_iter().next())
        {
            Some(path) => error_events(
                self.platform.system_open_with_dialog(&path),
                PlatformError::message,
            ),
            None => Vec::new(),
        }
    }

    /// Drops Open with question `id` unanswered.
    pub fn cancel_open_with(&mut self, id: u64) {
        self.take_open_with(id);
    }

    fn take_open_with(&mut self, id: u64) -> Option<(Vec<PathBuf>, Vec<Handler>)> {
        match self.pending_open_with.take() {
            Some(PendingOpenWith {
                id: pending,
                paths,
                handlers,
            }) if pending == id => Some((paths, handlers)),
            other => {
                self.pending_open_with = other;
                None
            }
        }
    }

    /// Drops the Hits a [`HostEvent::ConfirmOpen`] asked about.
    pub fn cancel_open(&mut self, id: u64) {
        if self.pending_open.as_ref().is_some_and(|p| p.id == id) {
            self.pending_open = None;
        }
    }
}

fn local_paths(targets: &[ActionTarget]) -> Vec<PathBuf> {
    targets.iter().map(|t| PathBuf::from(&t.path)).collect()
}

/// Starts the OS drag of `paths`; nothing happens where the platform cannot
/// drag. The GUI calls this on the UI thread, where a drag must start.
pub fn drag_out<P: DesktopPlatform + ?Sized>(platform: &P, paths: &[PathBuf]) -> Vec<HostEvent> {
    if !platform.can_drag_out() {
        return Vec::new();
    }
    error_events(platform.start_drag(paths), PlatformError::message)
}

/// The message for a failed clipboard write.
/// Whether `url` is one `open_url` hands to the shell: `http://` or `https://`.
pub(crate) fn is_web_url(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn copy_failed(_: PlatformError) -> Message {
    Message::plain("action-error-copy-failed")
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

/// The native handle of `window` as [`ShellMenuRequest::window`] takes it
/// (Windows: the `HWND`); 0 where the window has none or the OS has no shell
/// menu.
pub fn native_window_handle(window: &slint::Window) -> isize {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = window.window_handle().window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            return win32.hwnd.get();
        }
    }
    let _ = window;
    0
}
