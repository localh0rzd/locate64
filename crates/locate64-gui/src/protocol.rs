//! Registering the `locate64://` scheme with the OS, per user (no admin
//! rights): Linux writes a `.desktop` file and the default-handler entry;
//! Windows (registry `HKCU\Software\Classes\locate64`) and macOS
//! (`CFBundleURLTypes`, delivered by `kAEGetURL`) are not written yet.

use std::io;
use std::path::Path;

/// Removes the file; one that is not there is fine.
#[cfg_attr(not(unix), allow(dead_code))] // its callers (desktop file, socket) are unix only
pub(crate) fn remove_if_exists(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The MIME type freedesktop uses for a URL scheme handler.
pub const SCHEME_MIME: &str = "x-scheme-handler/locate64";

/// Why registering or unregistering failed.
#[derive(Debug)]
pub enum RegistrationError {
    /// The program path cannot be written into the entry (control characters).
    UnusableProgramPath,
    /// No per-user directory to write to.
    NoProfile,
    /// Writing or removing a file failed.
    Io(std::io::Error),
}

impl std::fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegistrationError::UnusableProgramPath => f.write_str("the program path is unusable"),
            RegistrationError::NoProfile => f.write_str("no per-user data or config directory"),
            RegistrationError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RegistrationError {}

impl From<std::io::Error> for RegistrationError {
    fn from(e: std::io::Error) -> Self {
        RegistrationError::Io(e)
    }
}

/// Linux: a `.desktop` file under the data home and `mimeapps.list` under the
/// config home, written with `xdg-mime` where it is installed.
#[cfg(target_os = "linux")]
pub mod freedesktop {
    use super::{RegistrationError, SCHEME_MIME};
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// The desktop file's id, which `mimeapps.list` names.
    pub const DESKTOP_ID: &str = "locate64-gui-url.desktop";

    /// The per-user directories registration writes to.
    #[derive(Clone, Debug)]
    pub struct Profile {
        /// `$XDG_DATA_HOME`: the `applications` directory is under it.
        pub data_home: PathBuf,
        /// `$XDG_CONFIG_HOME`: `mimeapps.list` is in it.
        pub config_home: PathBuf,
        /// Changes to the environment `xdg-mime` runs in (`None` removes the
        /// variable); empty: it inherits ours. Desktop-specific variables
        /// make it run other tools (`kbuildsycoca` under KDE), so tests set
        /// them.
        pub xdg_mime_env: Vec<(OsString, Option<OsString>)>,
    }

    impl Profile {
        /// The running session's directories.
        pub fn from_env() -> Result<Profile, RegistrationError> {
            Ok(Profile {
                data_home: crate::xdg::data_home().ok_or(RegistrationError::NoProfile)?,
                config_home: crate::xdg::config_home().ok_or(RegistrationError::NoProfile)?,
                xdg_mime_env: Vec::new(),
            })
        }

        /// A profile entirely under `root` (for tests): `data`, `config`,
        /// `cache` and `home`, and an `xdg-mime` that sees no desktop
        /// session variables.
        #[doc(hidden)]
        pub fn sandboxed(root: &Path) -> Profile {
            let set = |k: &str, v: PathBuf| (OsString::from(k), Some(v.into_os_string()));
            let clear = |k: &str| (OsString::from(k), None);
            Profile {
                data_home: root.join("data"),
                config_home: root.join("config"),
                xdg_mime_env: vec![
                    set("HOME", root.join("home")),
                    set("XDG_CACHE_HOME", root.join("cache")),
                    clear("XDG_CURRENT_DESKTOP"),
                    clear("KDE_FULL_SESSION"),
                    clear("KDE_SESSION_VERSION"),
                    clear("DESKTOP_SESSION"),
                    clear("GNOME_DESKTOP_SESSION_ID"),
                ],
            }
        }

        /// Sets `command`'s environment to this profile's: its directories
        /// and [`Profile::xdg_mime_env`].
        pub fn apply_env(&self, command: &mut Command) {
            command
                .env("XDG_DATA_HOME", &self.data_home)
                .env("XDG_CONFIG_HOME", &self.config_home);
            for (name, value) in &self.xdg_mime_env {
                match value {
                    Some(v) => command.env(name, v),
                    None => command.env_remove(name),
                };
            }
        }

        fn desktop_file(&self) -> PathBuf {
            self.data_home.join("applications").join(DESKTOP_ID)
        }

        fn mimeapps(&self) -> PathBuf {
            self.config_home.join("mimeapps.list")
        }

        /// Makes `exe` (called with the link as its argument) the handler of
        /// `locate64://` links, replacing an earlier registration.
        pub fn register(&self, exe: &Path) -> Result<(), RegistrationError> {
            let exec = exec_line(exe)?;
            let file = self.desktop_file();
            std::fs::create_dir_all(file.parent().expect("under the data home"))?;
            std::fs::write(
                &file,
                format!(
                    "[Desktop Entry]\nType=Application\nName=locate64\n\
                     Comment=Opens locate64:// links\nExec={exec}\n\
                     MimeType={SCHEME_MIME};\nNoDisplay=true\nTerminal=false\n"
                ),
            )?;
            std::fs::create_dir_all(&self.config_home)?;
            if !self.xdg_mime_default() {
                // No xdg-mime (or it failed): write the entry itself.
                let text = std::fs::read_to_string(self.mimeapps()).unwrap_or_default();
                std::fs::write(self.mimeapps(), with_default(&text))?;
            }
            Ok(())
        }

        fn xdg_mime_default(&self) -> bool {
            let mut command = Command::new("xdg-mime");
            command.args(["default", DESKTOP_ID, SCHEME_MIME]);
            self.apply_env(&mut command);
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
                // Trust it only if the entry is there.
                && self.default_entry_is_ours()
        }

        fn default_entry_is_ours(&self) -> bool {
            std::fs::read_to_string(self.mimeapps())
                .is_ok_and(|t| t.lines().any(|l| l.trim() == default_line()))
        }

        /// Removes what [`Profile::register`] wrote. Another program's claim
        /// on the scheme is left alone. Succeeds when nothing is registered.
        pub fn unregister(&self) -> Result<(), RegistrationError> {
            super::remove_if_exists(&self.desktop_file())?;
            if let Ok(text) = std::fs::read_to_string(self.mimeapps()) {
                let kept = without_ours(&text);
                if kept != text {
                    std::fs::write(self.mimeapps(), kept)?;
                }
            }
            Ok(())
        }

        /// Whether this program's entry is the registered handler.
        pub fn is_registered(&self) -> bool {
            self.desktop_file().is_file() && self.default_entry_is_ours()
        }
    }

    /// `text` (a `mimeapps.list`) without this program in the scheme's
    /// `;`-separated lists, in any section; a list left empty is dropped and
    /// other programs' items stay.
    fn without_ours(text: &str) -> String {
        let mut out = String::new();
        for line in text.lines() {
            let ours = line
                .split_once('=')
                .filter(|(k, _)| k.trim() == SCHEME_MIME);
            let Some((key, value)) = ours else {
                out.push_str(line);
                out.push('\n');
                continue;
            };
            let others: Vec<&str> = value
                .split(';')
                .map(str::trim)
                .filter(|v| !v.is_empty() && *v != DESKTOP_ID)
                .collect();
            if !others.is_empty() {
                let joined: String = others.iter().flat_map(|v| [*v, ";"]).collect();
                out.push_str(&format!("{}={joined}\n", key.trim()));
            }
        }
        out
    }

    fn default_line() -> String {
        format!("{SCHEME_MIME}={DESKTOP_ID}")
    }

    /// `text` (a `mimeapps.list`) with this program as the scheme's default.
    fn with_default(text: &str) -> String {
        let prefix = format!("{SCHEME_MIME}=");
        let mut out = String::new();
        let mut in_defaults = false;
        let mut done = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && in_defaults && !done {
                out.push_str(&default_line());
                out.push('\n');
                done = true;
            }
            if trimmed.starts_with('[') {
                in_defaults = trimmed == "[Default Applications]";
            }
            if in_defaults && trimmed.starts_with(&prefix) {
                if !done {
                    out.push_str(&default_line());
                    out.push('\n');
                    done = true;
                }
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        if !done {
            if !in_defaults {
                out.push_str("[Default Applications]\n");
            }
            out.push_str(&default_line());
            out.push('\n');
        }
        out
    }

    /// The `Exec` value that runs `exe` with the link (`%u`): the program is
    /// quoted, and `"`, `` ` ``, `$` and `\` escaped (desktop entry spec),
    /// the backslashes doubled again for the key file's own escaping, and `%`
    /// written `%%` (a lone `%` starts a field code).
    fn exec_line(exe: &Path) -> Result<String, RegistrationError> {
        let s = exe.to_str().ok_or(RegistrationError::UnusableProgramPath)?;
        if s.chars().any(char::is_control) {
            return Err(RegistrationError::UnusableProgramPath);
        }
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '%' => out.push_str("%%"),
                '"' | '`' | '$' => {
                    out.push_str("\\\\");
                    out.push(c);
                }
                '\\' => out.push_str("\\\\\\\\"),
                c => out.push(c),
            }
        }
        out.push_str("\" %u");
        Ok(out)
    }
}

/// The Settings model's answer to a protocol command, run on `platform` with
/// `exe` as the program to register; `None` for any other command.
pub fn answer_settings_command<P: crate::desktop::DesktopPlatform + ?Sized>(
    platform: &P,
    exe: &std::path::Path,
    command: &locate64_core::settings_window::SettingsWindowCommand,
) -> Option<locate64_core::settings_window::SettingsWindowEvent> {
    use locate64_core::settings_window::{SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev};
    let failed = match command {
        Cmd::CheckProtocolRegistration => false,
        Cmd::SetProtocolRegistration { register: true } => platform.register_protocol(exe).is_err(),
        Cmd::SetProtocolRegistration { register: false } => platform.unregister_protocol().is_err(),
        _ => return None,
    };
    Some(Ev::ProtocolRegistrationReported {
        registered: platform.protocol_registered(),
        failed,
    })
}
