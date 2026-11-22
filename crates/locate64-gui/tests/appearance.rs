use locate64_core::settings_window::{ColorScheme, Theme};
use locate64_gui::appearance::{Appearance, os_scheme_of};
use locate64_gui::desktop::{DesktopPlatform, PlatformError, forward_os_theme};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[test]
fn the_system_theme_follows_the_os() {
    let mut a = Appearance::new(Theme::System, ColorScheme::Light);
    assert_eq!(a.scheme(), ColorScheme::Light);
    assert_eq!(a.set_os(ColorScheme::Dark), Some(ColorScheme::Dark));
    assert_eq!(a.scheme(), ColorScheme::Dark);
}

#[test]
fn a_fixed_theme_ignores_the_os_and_reports_no_change() {
    let mut a = Appearance::new(Theme::Light, ColorScheme::Light);
    assert_eq!(a.set_os(ColorScheme::Dark), None);
    assert_eq!(a.scheme(), ColorScheme::Light);
}

#[test]
fn changing_the_theme_reports_the_new_scheme_only_when_it_differs() {
    let mut a = Appearance::new(Theme::System, ColorScheme::Dark);
    assert_eq!(a.set_theme(Theme::Dark), None);
    assert_eq!(a.set_theme(Theme::Light), Some(ColorScheme::Light));
    assert_eq!(a.set_theme(Theme::System), Some(ColorScheme::Dark));
}

type ThemeCallback = Box<dyn Fn(ColorScheme) + Send>;

/// A platform whose watcher the test drives.
#[derive(Default)]
struct Fake {
    watcher: Mutex<Option<ThemeCallback>>,
}

impl DesktopPlatform for Fake {
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        Ok(())
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        Ok(())
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        Ok(())
    }
    fn watch_theme(&self, on_change: Box<dyn Fn(ColorScheme) + Send>) {
        *self.watcher.lock().unwrap() = Some(on_change);
    }
}

#[test]
fn os_theme_events_from_the_platform_drive_the_main_windows_appearance() {
    let fake = Fake::default();
    let state = Arc::new(Mutex::new(Appearance::new(
        Theme::System,
        ColorScheme::Light,
    )));
    let seen = Arc::new(Mutex::new(Vec::new()));
    {
        let (state, seen) = (state.clone(), seen.clone());
        forward_os_theme(&fake, move |event| {
            if let Some(os) = os_scheme_of(&event)
                && let Some(now) = state.lock().unwrap().set_os(os)
            {
                seen.lock().unwrap().push(now);
            }
        });
    }
    let report = |s| (fake.watcher.lock().unwrap().as_ref().unwrap())(s);
    report(ColorScheme::Light); // first read agrees with the default: no change
    report(ColorScheme::Dark);
    assert_eq!(*seen.lock().unwrap(), vec![ColorScheme::Dark]);
    assert_eq!(state.lock().unwrap().os(), ColorScheme::Dark);
}
