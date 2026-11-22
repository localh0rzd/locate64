//! The XDG base directories shared by the freedesktop backends.

use std::path::PathBuf;

fn var(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// `$HOME`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn home() -> Option<PathBuf> {
    var("HOME").map(PathBuf::from)
}

/// `$XDG_DATA_HOME` (default `~/.local/share`).
pub fn data_home() -> Option<PathBuf> {
    var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".local/share")))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// `$XDG_CONFIG_HOME` (default `~/.config`).
pub fn config_home() -> Option<PathBuf> {
    var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".config")))
}

/// `$XDG_CACHE_HOME` (default `~/.cache`).
pub fn cache_home() -> Option<PathBuf> {
    var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".cache")))
}

/// The data directories, most preferred first: the data home, then
/// `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`).
pub fn data_dirs() -> Vec<PathBuf> {
    data_home()
        .into_iter()
        .chain(std::env::split_paths(
            &var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into()),
        ))
        .collect()
}
