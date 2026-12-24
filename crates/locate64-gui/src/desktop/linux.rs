//! Linux: `xdg-open`, the freedesktop FileManager1 D-Bus service, and the
//! system clipboard (X11 or Wayland data-control).

use super::linux_clipboard;
use super::linux_handlers::{self, Dirs};
use super::os_appearance::{locale_from_env, scheme_from_portal};
use super::{DesktopPlatform, Handler, PlatformError};
use crate::icons::{IconImage, IconTarget};
use locate64_core::settings_window::ColorScheme;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The Linux desktop.
pub struct LinuxPlatform {
    /// Kept alive: on X11 the clipboard content dies with its owner.
    clipboard: Mutex<Option<arboard::Clipboard>>,
    /// Whether the desktop portal offers `OpenURI`, asked on first use.
    portal_open_uri: std::sync::OnceLock<bool>,
}

impl LinuxPlatform {
    /// A platform using the session's clipboard and D-Bus.
    pub fn new() -> LinuxPlatform {
        LinuxPlatform {
            clipboard: Mutex::new(None),
            portal_open_uri: std::sync::OnceLock::new(),
        }
    }
}

impl Default for LinuxPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopPlatform for LinuxPlatform {
    fn per_file_icon_extensions() -> &'static [&'static str] {
        // A `.desktop` file names its own icon; other files have a type icon.
        &["desktop"]
    }

    fn icon_for(&self, target: IconTarget<'_>, size: u32, dark: bool) -> Option<IconImage> {
        let icons = crate::icons::freedesktop::FreedesktopIcons::shared();
        match target {
            IconTarget::Type(key) => icons.type_icon(key, size, dark),
            IconTarget::File(path) => icons.file_icon(path, size, dark),
        }
    }

    fn open(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        first_error(paths.iter().map(|p| xdg_open(p)))
    }

    fn reveal(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        let checks: Vec<Result<(), PlatformError>> =
            paths.iter().map(|p| check_exists(p)).collect();
        let existing: Vec<PathBuf> = paths
            .iter()
            .zip(&checks)
            .filter(|(_, c)| c.is_ok())
            .map(|(p, _)| p.clone())
            .collect();
        let shown = existing.is_empty() || show_items(&existing).is_ok();
        // No file manager service (or it refused): open each distinct parent folder once.
        let fallback = if shown {
            Ok(())
        } else {
            first_error(parent_folders(&existing).iter().map(|p| xdg_open(p)))
        };
        first_error(checks.into_iter().chain([fallback]))
    }

    fn handlers_for(&self, paths: &[PathBuf]) -> Result<Vec<Handler>, PlatformError> {
        // The registrations are read once, and each distinct MIME type is
        // looked up once, however many paths there are.
        let dirs = Dirs::from_env();
        let lists = linux_handlers::Registry::load(&dirs).handlers_by_type(paths)?;
        Ok(super::common_handlers(lists))
    }

    fn handlers_of(&self, path: &Path) -> Result<Vec<Handler>, PlatformError> {
        self.handlers_for(&[path.to_path_buf()])
    }

    fn has_system_open_with_dialog(&self) -> bool {
        *self
            .portal_open_uri
            .get_or_init(|| portal_open_uri_available().is_ok())
    }

    fn system_open_with_dialog(&self, path: &Path) -> Result<(), PlatformError> {
        check_exists(path)?;
        let file = std::fs::File::open(path).map_err(|e| io_error(&e))?;
        portal_open_with_dialog(file).map_err(|_| PlatformError::Failed)
    }

    fn open_with(&self, handler: &Handler, paths: &[PathBuf]) -> Result<(), PlatformError> {
        first_error(paths.iter().map(|p| check_exists(p)))?;
        linux_handlers::launch(&Dirs::from_env(), &handler.id, paths)
    }

    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        spawn_xdg_open(OsStr::new(url))
    }

    fn register_protocol(&self, exe: &Path) -> Result<(), PlatformError> {
        with_profile("registering", |p| p.register(exe))
    }

    fn unregister_protocol(&self) -> Result<(), PlatformError> {
        with_profile("unregistering", |p| p.unregister())
    }

    fn protocol_registered(&self) -> bool {
        crate::protocol::freedesktop::Profile::from_env().is_ok_and(|p| p.is_registered())
    }

    fn watch_theme(&self, on_change: Box<dyn Fn(ColorScheme) + Send>) {
        std::thread::spawn(move || {
            // No portal (no session bus, or no Settings interface): say so once;
            // the scheme stays light.
            if let Err(e) = watch_portal_color_scheme(&*on_change) {
                tracing::warn!("not following the OS theme: {e}");
            }
        });
    }

    fn locale(&self) -> Option<String> {
        locale_from_env()
    }

    fn can_copy_files(&self) -> bool {
        linux_clipboard::can_copy_files()
    }

    fn copy_files(&self, paths: &[PathBuf]) -> Result<(), PlatformError> {
        linux_clipboard::copy_files(paths)
    }

    // No `start_drag`: see desktop-integration/07 (the Wayland drag needs the
    // triggering input serial, which winit does not expose; X11 needs a
    // hand-written XDND source with a pointer grab).

    // An X11 selection is served by one request of at most 16 MiB (arboard does
    // not send in pieces); Wayland's data control goes through a pipe.
    fn max_copy_text(&self) -> Option<usize> {
        (!linux_clipboard::can_copy_files()).then_some((16 << 20) - 1024)
    }

    fn copy_paths(&self, text: &str) -> Result<(), PlatformError> {
        let mut slot = self.clipboard.lock().map_err(|_| PlatformError::Failed)?;
        if slot.is_none() {
            *slot = Some(arboard::Clipboard::new().map_err(|_| PlatformError::Failed)?);
        }
        slot.as_mut()
            .expect("set above")
            .set_text(text.to_string())
            .map_err(|_| PlatformError::Failed)
    }
}

/// The first error among `results`, after all of them have been produced.
fn first_error(
    results: impl IntoIterator<Item = Result<(), PlatformError>>,
) -> Result<(), PlatformError> {
    let all: Vec<_> = results.into_iter().collect();
    all.into_iter().find(|r| r.is_err()).unwrap_or(Ok(()))
}

/// The parent folders of `paths`, each once, in order of first appearance.
fn parent_folders(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut parents: Vec<PathBuf> = Vec::new();
    for path in paths {
        let parent = path.parent().unwrap_or(path).to_path_buf();
        if !parents.contains(&parent) {
            parents.push(parent);
        }
    }
    parents
}

/// How a failed file system call maps to what the user is told.
pub(super) fn io_error(e: &std::io::Error) -> PlatformError {
    match e.kind() {
        std::io::ErrorKind::NotFound => PlatformError::NotFound,
        std::io::ErrorKind::PermissionDenied => PlatformError::PermissionDenied,
        _ => PlatformError::Failed,
    }
}

fn check_exists(path: &Path) -> Result<(), PlatformError> {
    std::fs::symlink_metadata(path)
        .map(|_| ())
        .map_err(|e| io_error(&e))
}

/// How long `xdg-open` gets to report an error before it counts as launched.
const XDG_OPEN_GRACE: Duration = Duration::from_secs(2);

/// Runs `xdg-open`. Some desktops keep it alive until the handler app exits,
/// so past the grace period the open counts as done and the process is
/// reaped on a detached thread.
fn xdg_open(path: &Path) -> Result<(), PlatformError> {
    check_exists(path)?;
    spawn_xdg_open(path.as_os_str())
}

/// Runs `xdg-open` on a path or URL (see [`xdg_open`]).
fn spawn_xdg_open(target: &OsStr) -> Result<(), PlatformError> {
    let mut child = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| PlatformError::NoHandler)?;
    let deadline = Instant::now() + XDG_OPEN_GRACE;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return match status.code() {
                    Some(0) => Ok(()),
                    Some(2) => Err(PlatformError::NotFound),
                    Some(3) => Err(PlatformError::NoHandler),
                    Some(5) => Err(PlatformError::PermissionDenied),
                    _ => Err(PlatformError::Failed),
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Err(_) => return Err(PlatformError::Failed),
        }
    }
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const APPEARANCE: &str = "org.freedesktop.appearance";

fn portal_proxy(interface: &'static str) -> zbus::Result<zbus::blocking::Proxy<'static>> {
    zbus::blocking::Proxy::new(
        &zbus::blocking::Connection::session()?,
        PORTAL,
        "/org/freedesktop/portal/desktop",
        interface,
    )
}

fn portal_settings() -> zbus::Result<zbus::blocking::Proxy<'static>> {
    portal_proxy("org.freedesktop.portal.Settings")
}

const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";

/// Whether the portal service exports `OpenURI` (it has a version property).
fn portal_open_uri_available() -> zbus::Result<()> {
    portal_proxy(OPEN_URI)?
        .get_property::<u32>("version")
        .map(|_| ())
}

/// `OpenURI.OpenFile` with `ask`: the portal shows its application chooser
/// and opens the file with the choice. Returns once the request is made.
fn portal_open_with_dialog(file: std::fs::File) -> zbus::Result<()> {
    use zbus::zvariant::{Fd, Value};
    let options = std::collections::HashMap::from([("ask", Value::from(true))]);
    portal_proxy(OPEN_URI)?.call_method("OpenFile", &("", Fd::from(&file), options))?;
    Ok(())
}

/// The value of a portal setting, however deeply the portal wrapped it in variants.
fn portal_u32(value: &zbus::zvariant::Value<'_>) -> Option<u32> {
    match value {
        zbus::zvariant::Value::U32(n) => Some(*n),
        zbus::zvariant::Value::Value(inner) => portal_u32(inner),
        _ => None,
    }
}

/// Reports the portal's colour scheme (`Settings.Read` of
/// `org.freedesktop.appearance color-scheme`) and then each change of it
/// (`SettingChanged`). Subscribes before reading, so no change falls between
/// the two. Blocks; run it on its own thread.
fn watch_portal_color_scheme(on_change: &dyn Fn(ColorScheme)) -> zbus::Result<()> {
    let proxy = portal_settings()?;
    let signals = proxy.receive_signal("SettingChanged")?;
    let read: zbus::Result<zbus::zvariant::OwnedValue> =
        proxy.call("Read", &(APPEARANCE, "color-scheme"));
    match read {
        Ok(v) => {
            if let Some(n) = portal_u32(&v) {
                on_change(scheme_from_portal(n));
            }
        }
        // No appearance key: later changes may still come.
        Err(e) => tracing::warn!("not following the OS theme: {e}"),
    }
    for signal in signals {
        let body = signal.body();
        let Ok((namespace, key, value)) =
            body.deserialize::<(String, String, zbus::zvariant::Value)>()
        else {
            continue;
        };
        if namespace == APPEARANCE
            && key == "color-scheme"
            && let Some(n) = portal_u32(&value)
        {
            on_change(scheme_from_portal(n));
        }
    }
    Ok(())
}

/// `org.freedesktop.FileManager1.ShowItems`: one call selecting every file.
fn show_items(paths: &[PathBuf]) -> zbus::Result<()> {
    let uris: Vec<String> = paths.iter().map(|p| file_uri(p)).collect();
    let connection = zbus::blocking::Connection::session()?;
    connection.call_method(
        Some("org.freedesktop.FileManager1"),
        "/org/freedesktop/FileManager1",
        Some("org.freedesktop.FileManager1"),
        "ShowItems",
        &(uris, ""),
    )?;
    Ok(())
}

pub(super) fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Runs `f` on the session's profile; a failure is logged and becomes `Failed`.
fn with_profile(
    what: &str,
    f: impl FnOnce(
        &crate::protocol::freedesktop::Profile,
    ) -> Result<(), crate::protocol::RegistrationError>,
) -> Result<(), PlatformError> {
    crate::protocol::freedesktop::Profile::from_env()
        .and_then(|p| f(&p))
        .map_err(|e| {
            tracing::error!("{what} locate64:// failed: {e}");
            PlatformError::Failed
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_map_to_what_the_user_is_told() {
        let e = |k| std::io::Error::from(k);
        assert_eq!(
            io_error(&e(std::io::ErrorKind::NotFound)),
            PlatformError::NotFound
        );
        assert_eq!(
            io_error(&e(std::io::ErrorKind::PermissionDenied)),
            PlatformError::PermissionDenied
        );
        assert_eq!(
            io_error(&e(std::io::ErrorKind::TimedOut)),
            PlatformError::Failed
        );
    }

    #[test]
    fn parent_folders_are_deduplicated_in_order() {
        let paths: Vec<PathBuf> = ["/a/1", "/b/2", "/a/3"].iter().map(PathBuf::from).collect();
        assert_eq!(
            parent_folders(&paths),
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );
    }

    #[test]
    fn a_batch_reports_the_first_error_after_trying_everything() {
        let mut tried = 0;
        let results = [
            Err(PlatformError::NotFound),
            Ok(()),
            Err(PlatformError::Failed),
        ]
        .into_iter()
        .inspect(|_| tried += 1);
        assert_eq!(first_error(results), Err(PlatformError::NotFound));
        assert_eq!(tried, 3);
    }

    #[test]
    fn file_uris_percent_encode_everything_but_unreserved_and_slash() {
        assert_eq!(
            file_uri(Path::new("/mnt/My Docs/ä#1.txt")),
            "file:///mnt/My%20Docs/%C3%A4%231.txt"
        );
    }
}
