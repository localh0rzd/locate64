//! The desktop entry an AppImage lacks. GNOME (and any Wayland desktop) takes
//! a window's name and icon from the installed `.desktop` file its app id
//! names; without one it shows the bare id and a generic icon. Nothing
//! installs an AppImage, so it writes that file itself when it starts. The
//! entry is hidden from the menus: it only names the windows.

use crate::app_icon::APP_ID;
use crate::protocol::RegistrationError;
use std::path::{Path, PathBuf};

/// Marks the entry as written here, so an installed one is never replaced.
const MARKER: &str = "X-Locate64-AppImage=true";

const ICON: &[u8] = include_bytes!("../../../packaging/linux/locate64.svg");

/// Writes the entry and its icon under `data_dirs[0]` (the data home) for the
/// AppImage file `appimage`, replacing the one of an AppImage that was
/// elsewhere. Does nothing when another installation has its own entry in any
/// of `data_dirs`. Returns whether the entry is this AppImage's.
pub fn install(data_dirs: &[PathBuf], appimage: &Path) -> Result<bool, RegistrationError> {
    let data_home = data_dirs.first().ok_or(RegistrationError::NoProfile)?;
    let in_dir = |d: &PathBuf| d.join("applications").join(format!("{APP_ID}.desktop"));
    let installed = |file: PathBuf| {
        file.exists()
            && !std::fs::read_to_string(file).is_ok_and(|t| t.lines().any(|l| l == MARKER))
    };
    if data_dirs.iter().map(in_dir).any(installed) {
        return Ok(false);
    }
    let exec = crate::protocol::freedesktop::exec_line(appimage)?;
    // A full path: found at once, where a name waits for the icon theme's rescan.
    let icon = data_home.join("icons/hicolor/scalable/apps/locate64.svg");
    write_if_changed(&icon, ICON)?;
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=locate64\nGenericName=File search\n\
         Exec={exec}\nTryExec={}\nIcon={}\nTerminal=false\nNoDisplay=true\n\
         StartupWMClass={APP_ID}\n{MARKER}\n",
        value(appimage)?,
        value(&icon)?,
    );
    write_if_changed(&in_dir(data_home), entry.as_bytes())?;
    Ok(true)
}

/// [`install`] for this process; nothing when it is not an AppImage. A failure
/// only costs the name and the icon, so it is logged.
pub fn install_for_this_process() {
    if !crate::protocol::in_appimage() {
        return;
    }
    let done = crate::protocol::this_program()
        .map_err(RegistrationError::from)
        .and_then(|appimage| install(&crate::xdg::data_dirs(), &appimage));
    if let Err(e) = done {
        tracing::warn!("cannot write the AppImage's desktop entry: {e}");
    }
}

/// `path` as a key file string: its backslashes doubled.
fn value(path: &Path) -> Result<String, RegistrationError> {
    let s = path
        .to_str()
        .ok_or(RegistrationError::UnusableProgramPath)?;
    Ok(s.replace('\\', "\\\\"))
}

fn write_if_changed(file: &Path, content: &[u8]) -> std::io::Result<()> {
    if std::fs::read(file).is_ok_and(|old| old == content) {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, content)
}
