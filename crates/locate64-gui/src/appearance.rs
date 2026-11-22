//! The colours the GUI's windows use: the configured theme resolved against
//! the OS's light/dark preference.

use locate64_core::settings_window::{ColorScheme, SettingsWindowEvent, Theme};

/// The configured theme and the OS preference, and what they make.
#[derive(Clone, Copy, Debug)]
pub struct Appearance {
    theme: Theme,
    os: ColorScheme,
}

impl Appearance {
    /// Starts from the configured `theme` and the OS preference `os`.
    pub const fn new(theme: Theme, os: ColorScheme) -> Appearance {
        Appearance { theme, os }
    }

    /// What the OS prefers, as last reported.
    pub fn os(&self) -> ColorScheme {
        self.os
    }

    /// The colours in use.
    pub fn scheme(&self) -> ColorScheme {
        self.theme.resolve(self.os)
    }

    /// The OS preference changed; the new colours if they differ.
    pub fn set_os(&mut self, os: ColorScheme) -> Option<ColorScheme> {
        self.change(|a| a.os = os)
    }

    /// The configured theme changed; the new colours if they differ.
    pub fn set_theme(&mut self, theme: Theme) -> Option<ColorScheme> {
        self.change(|a| a.theme = theme)
    }

    fn change(&mut self, edit: impl FnOnce(&mut Appearance)) -> Option<ColorScheme> {
        let before = self.scheme();
        edit(self);
        (self.scheme() != before).then(|| self.scheme())
    }
}

/// The OS colour scheme an event from [`crate::desktop::forward_os_theme`] carries.
pub fn os_scheme_of(event: &SettingsWindowEvent) -> Option<ColorScheme> {
    match event {
        SettingsWindowEvent::OsColorSchemeChanged(scheme) => Some(*scheme),
        _ => None,
    }
}
