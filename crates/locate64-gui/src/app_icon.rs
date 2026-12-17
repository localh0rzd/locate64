//! The application id the windows carry: the Wayland app id / X11 WM class,
//! which the desktop matches to `locate64-gui.desktop` (its file name and
//! `StartupWMClass`) for the dock, Alt-Tab and the icon.

/// The desktop file's name without `.desktop`.
pub const APP_ID: &str = "locate64-gui";

/// The id for a Flatpak id (`this_flatpak_id`): inside a Flatpak the exported
/// desktop file is named after the Flatpak id, so windows must carry it.
pub fn app_id_for(flatpak_id: Option<String>) -> String {
    flatpak_id.unwrap_or_else(|| APP_ID.to_string())
}

/// Names the app for the windows made from now on. Call it after the first
/// window is created (that sets up Slint's platform) and before it is shown.
/// A failure only costs the grouping under the right icon, so it is ignored.
pub fn set_app_id() {
    let _ = slint::set_xdg_app_id(app_id_for(crate::protocol::this_flatpak_id()));
}
