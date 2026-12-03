//! Reading the OS locale and light/dark preference, shared by the platforms:
//! locale environment variables and a polling watcher for the platforms that
//! have no change notification we use.

use locate64_core::settings_window::ColorScheme;
use std::time::Duration;

/// The UI language code from locale environment variables, in POSIX
/// precedence (`LC_ALL`, `LC_MESSAGES`, `LANG`), without encoding or modifier
/// (`de_DE.UTF-8@euro` gives `de_DE`). `C` and `POSIX` mean no language.
pub fn locale_from_vars(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(get)
        .map(|v| v.split(['.', '@']).next().unwrap_or("").to_string())
        .find(|v| !v.is_empty())
        .filter(|v| v != "C" && v != "POSIX")
}

/// [`locale_from_vars`] over the process environment.
pub fn locale_from_env() -> Option<String> {
    locale_from_vars(|name| std::env::var(name).ok())
}

/// The portal's `org.freedesktop.appearance color-scheme` value: 1 is dark,
/// 0 (no preference) and 2 (light) are light.
pub fn scheme_from_portal(value: u32) -> ColorScheme {
    if value == 1 {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// On a background thread: reads at once, then every `every` while
/// `still_wanted()`, and calls `on_change` for the first read and each
/// different one after. `read` returning `None` keeps the last scheme.
pub fn poll_theme(
    every: Duration,
    still_wanted: impl Fn() -> bool + Send + 'static,
    read: impl Fn() -> Option<ColorScheme> + Send + 'static,
    on_change: Box<dyn Fn(ColorScheme) + Send>,
) {
    std::thread::spawn(move || {
        let mut last = None;
        while still_wanted() {
            if let Some(now) = read()
                && last != Some(now)
            {
                last = Some(now);
                on_change(now);
            }
            std::thread::sleep(every);
        }
    });
}

/// macOS: `defaults read -g AppleInterfaceStyle` prints `Dark` in dark mode
/// and fails when the style is light.
pub fn scheme_from_apple_style(stdout: &str) -> ColorScheme {
    if stdout.trim().eq_ignore_ascii_case("dark") {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

/// Windows: `reg query ...Themes\Personalize /v AppsUseLightTheme` prints a
/// line ending in `0x0` for dark and `0x1` for light.
pub fn scheme_from_apps_use_light_theme(stdout: &str) -> Option<ColorScheme> {
    let value = stdout
        .lines()
        .find(|l| l.contains("AppsUseLightTheme"))?
        .split_whitespace()
        .last()?;
    match value {
        "0x0" => Some(ColorScheme::Dark),
        "0x1" => Some(ColorScheme::Light),
        _ => None,
    }
}

/// Windows and macOS theme and locale through the OS's own command line
/// tools (no extra dependencies). Not compiled on Linux and untested there.
#[cfg(any(windows, target_os = "macos"))]
pub mod command_line {
    use super::*;
    use std::process::Command;

    /// Follows the OS theme by polling the command line tool every 2 s.
    // TODO(desktop-integration/10): polling is a stopgap. Windows:
    // RegNotifyChangeKeyValue on the Personalize key (or WM_SETTINGCHANGE);
    // macOS: observe AppleInterfaceThemeChangedNotification.
    pub fn watch_theme(on_change: Box<dyn Fn(ColorScheme) + Send>) {
        poll_theme(Duration::from_secs(2), || true, theme, on_change);
    }

    fn stdout(program: &str, args: &[&str]) -> Option<String> {
        let mut command = Command::new(program);
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window flashing up for each poll.
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let out = command.output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The OS's current preference.
    #[cfg(windows)]
    pub fn theme() -> Option<ColorScheme> {
        let out = stdout(
            "reg",
            &[
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ],
        )?;
        scheme_from_apps_use_light_theme(&out)
    }

    /// The OS's current preference.
    #[cfg(target_os = "macos")]
    pub fn theme() -> Option<ColorScheme> {
        // The command fails while the style is light.
        Some(scheme_from_apple_style(
            &stdout("defaults", &["read", "-g", "AppleInterfaceStyle"]).unwrap_or_default(),
        ))
    }

    /// The OS UI language code.
    #[cfg(target_os = "macos")]
    pub fn locale() -> Option<String> {
        stdout("defaults", &["read", "-g", "AppleLocale"])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(locale_from_env)
    }

    /// The user's locale name (`de-DE`), from `GetUserDefaultLocaleName`.
    #[cfg(windows)]
    pub fn locale() -> Option<String> {
        use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
        // SAFETY: `buf` is writable for the `buf.len()` units passed.
        let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn the_locale_drops_encoding_and_modifier() {
        assert_eq!(
            locale_from_vars(env(&[("LANG", "de_DE.UTF-8@euro")])),
            Some("de_DE".into())
        );
    }

    #[test]
    fn lc_all_beats_lc_messages_beats_lang() {
        let vars = env(&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "de_AT.UTF-8")]);
        assert_eq!(locale_from_vars(vars), Some("de_AT".into()));
        let vars = env(&[("LC_ALL", "fr_FR"), ("LC_MESSAGES", "de_AT")]);
        assert_eq!(locale_from_vars(vars), Some("fr_FR".into()));
    }

    #[test]
    fn empty_c_and_posix_locales_mean_none() {
        assert_eq!(locale_from_vars(env(&[("LANG", "C")])), None);
        assert_eq!(locale_from_vars(env(&[("LANG", "POSIX")])), None);
        assert_eq!(
            locale_from_vars(env(&[("LC_ALL", ""), ("LANG", "de")])),
            Some("de".into())
        );
        assert_eq!(locale_from_vars(env(&[])), None);
    }

    #[test]
    fn the_portal_value_one_is_dark() {
        assert_eq!(scheme_from_portal(1), ColorScheme::Dark);
        assert_eq!(scheme_from_portal(2), ColorScheme::Light);
        assert_eq!(scheme_from_portal(0), ColorScheme::Light);
    }

    #[test]
    fn apple_style_dark_is_dark_and_anything_else_is_light() {
        assert_eq!(scheme_from_apple_style("Dark\n"), ColorScheme::Dark);
        assert_eq!(scheme_from_apple_style(""), ColorScheme::Light);
    }

    #[test]
    fn the_windows_registry_value_decides() {
        let out =
            "\nHKEY_CURRENT_USER\\...\\Personalize\n    AppsUseLightTheme    REG_DWORD    0x0\n\n";
        assert_eq!(
            scheme_from_apps_use_light_theme(out),
            Some(ColorScheme::Dark)
        );
        assert_eq!(
            scheme_from_apps_use_light_theme("    AppsUseLightTheme    REG_DWORD    0x1"),
            Some(ColorScheme::Light)
        );
        assert_eq!(scheme_from_apps_use_light_theme("ERROR: not found"), None);
    }

    #[test]
    fn the_first_read_and_each_change_are_reported_once_and_polling_can_stop() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex, mpsc};
        let reads = Arc::new(Mutex::new(vec![
            ColorScheme::Light,
            ColorScheme::Light,
            ColorScheme::Dark,
        ]));
        let running = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel();
        let flag = running.clone();
        poll_theme(
            Duration::from_millis(1),
            move || flag.load(Ordering::SeqCst),
            move || {
                let mut r = reads.lock().unwrap();
                (!r.is_empty()).then(|| r.remove(0))
            },
            Box::new(move |s| tx.send(s).unwrap()),
        );
        let got: Vec<_> = (0..2)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        assert_eq!(got, vec![ColorScheme::Light, ColorScheme::Dark]);
        running.store(false, Ordering::SeqCst);
    }
}
