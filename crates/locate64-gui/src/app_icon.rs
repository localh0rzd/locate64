//! The application id the windows carry: the Wayland app id / X11 WM class,
//! which the desktop matches to `locate64-gui.desktop` (its file name and
//! `StartupWMClass`) for the dock, Alt-Tab and the icon.

/// The desktop file's name without `.desktop`.
pub const APP_ID: &str = "locate64-gui";

/// Names the app for the windows made from now on. Call it after the first
/// window is created (that sets up Slint's platform) and before it is shown.
/// A failure only costs the grouping under the right icon, so it is ignored.
pub fn set_app_id() {
    let _ = slint::set_xdg_app_id(APP_ID);
}
