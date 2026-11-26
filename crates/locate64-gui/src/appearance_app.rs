//! Keeps the main window's colours in step with the configured theme and the
//! OS's light/dark preference, which it also forwards to the Settings window.
//! The search-window model has no theme input, so this is GUI glue.

use crate::{MainWindow, settings_app};
use locate64_core::settings_window::{ColorScheme, Theme, theme_from_text, try_theme_from_text};
use locate64_gui::appearance::{Appearance, os_scheme_of};
use locate64_gui::config_watch::{ConfigPoller, watch};
use locate64_gui::desktop::{NativePlatform, forward_os_theme};
use slint::{ComponentHandle, Weak};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// The one store of the configured theme and the OS preference. Light until
/// the platform's first read arrives.
static APPEARANCE: Mutex<Appearance> =
    Mutex::new(Appearance::new(Theme::System, ColorScheme::Light));

thread_local! {
    static UI: RefCell<Option<Weak<MainWindow>>> = const { RefCell::new(None) };
}

fn appearance() -> std::sync::MutexGuard<'static, Appearance> {
    APPEARANCE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The OS's preference as last seen.
pub fn os_scheme() -> ColorScheme {
    appearance().os()
}

/// Whether the windows use the dark colours.
pub fn is_dark() -> bool {
    appearance().scheme() == ColorScheme::Dark
}

/// Colours `ui` for the configured theme (from the config text) and follows
/// the OS preference and later edits of the config file. Reads nothing from
/// the OS on the UI thread. UI thread.
pub fn start(ui: &MainWindow, config_path: PathBuf, config_text: String) {
    let _ = appearance().set_theme(theme_from_text(&config_text));
    UI.with(|u| *u.borrow_mut() = Some(ui.as_weak()));
    ui.set_dark(is_dark());
    crate::present::icons_scheme_changed(is_dark());
    forward_os_theme(&NativePlatform::default(), |event| {
        if let Some(scheme) = os_scheme_of(&event) {
            let _ = slint::invoke_from_event_loop(move || os_changed(scheme));
        }
    });
    // A theme edited in the config file while Settings is closed.
    std::thread::spawn(move || {
        watch(
            ConfigPoller::new(config_path, config_text),
            Duration::from_secs(1),
            || true,
            |text| {
                // Half-edited text keeps the current theme.
                if let Some(theme) = try_theme_from_text(&text) {
                    let _ = slint::invoke_from_event_loop(move || theme_changed(theme));
                }
            },
        )
    });
}

fn os_changed(scheme: ColorScheme) {
    let changed = appearance().set_os(scheme);
    show(changed);
    settings_app::os_scheme_changed(scheme);
}

/// The configured theme changed (in Settings or the config file).
pub fn theme_changed(theme: Theme) {
    let changed = appearance().set_theme(theme);
    show(changed);
}

fn show(changed: Option<ColorScheme>) {
    if let Some(scheme) = changed {
        UI.with(|u| {
            if let Some(ui) = u.borrow().as_ref().and_then(Weak::upgrade) {
                ui.set_dark(scheme == ColorScheme::Dark);
            }
        });
        crate::present::icons_scheme_changed(scheme == ColorScheme::Dark);
    }
}

/// Gives `ui` the system's monospace family name. Slint matches
/// `font-family` literally, so the generic "monospace" names no font. The
/// font scan runs off the UI thread. UI thread.
pub fn start_mono_font(ui: &MainWindow) {
    let ui = ui.as_weak();
    std::thread::spawn(move || {
        let Some(family) = mono_family() else { return };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui.upgrade() {
                ui.global::<crate::Fonts>().set_mono(family.into());
            }
        });
    });
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn mono_family() -> Option<String> {
    let mut fonts = fontique::Collection::new(fontique::CollectionOptions::default());
    let id = fonts
        .generic_families(fontique::GenericFamily::Monospace)
        .next()?;
    fonts.family_name(id).map(str::to_owned)
}

#[cfg(target_os = "windows")]
fn mono_family() -> Option<String> {
    Some("Consolas".to_owned())
}

#[cfg(target_os = "macos")]
fn mono_family() -> Option<String> {
    Some("Menlo".to_owned())
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "windows",
    target_os = "macos"
)))]
fn mono_family() -> Option<String> {
    None
}
