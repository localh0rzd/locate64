//! "Copy as file" on Linux: the clipboard offers the files as
//! `text/uri-list` (KDE, Xfce, most others) and `x-special/gnome-copied-files`
//! (GNOME Files and its forks), plus their paths as plain text.
//!
//! Wayland only, through `wl-clipboard-rs`, which needs the compositor's
//! `ext-data-control` or `wlr-data-control` protocol (GNOME's Mutter has
//! neither; there [`can_copy_files`] is false and the item is disabled). On
//! X11 this is not built: arboard serves text, HTML and images only, but
//! `x11rb` (already in the tree through arboard) could own the selection
//! with custom targets; that is a follow-up.
//!
//! The selection is served from a detached thread named `copy-as-file`. The
//! content disappears when the program exits unless a clipboard manager keeps
//! it, and errors while serving are dropped.

use super::PlatformError;
use crate::file_uri::file_uri;
use std::path::PathBuf;

/// `text/uri-list` (RFC 2483): one URI per line, each ended by CRLF.
pub(super) fn uri_list(paths: &[PathBuf]) -> Option<String> {
    let mut out = String::new();
    for path in paths {
        out.push_str(&file_uri(path.to_str()?)?);
        out.push_str("\r\n");
    }
    Some(out)
}

/// `x-special/gnome-copied-files`: the action, then one URI per line, no
/// trailing newline.
pub(super) fn gnome_copied_files(paths: &[PathBuf]) -> Option<String> {
    let mut out = String::from("copy");
    for path in paths {
        out.push('\n');
        out.push_str(&file_uri(path.to_str()?)?);
    }
    Some(out)
}

/// Whether a Wayland session is running.
pub(super) fn wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Whether "Copy as file" can work: a Wayland session whose compositor offers
/// a data-control protocol. Asked once per process.
pub(super) fn can_copy_files() -> bool {
    use wl_clipboard_rs::utils::is_primary_selection_supported;
    static CAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAN.get_or_init(|| {
        wayland_session()
            // `Ok(false)`: wlr-data-control version 1, which has no primary
            // selection but does have the clipboard. No seats: nothing to
            // copy to, so unsupported.
            && is_primary_selection_supported().is_ok()
    })
}

/// Offers `paths` as files on the clipboard.
pub(super) fn copy_files(paths: &[PathBuf]) -> Result<(), PlatformError> {
    use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};
    if paths.is_empty() || !can_copy_files() {
        return Err(PlatformError::Failed);
    }
    let uris = uri_list(paths).ok_or(PlatformError::Failed)?;
    let gnome = gnome_copied_files(paths).ok_or(PlatformError::Failed)?;
    let text = paths
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n");
    let source = |data: &str, mime: &str| MimeSource {
        source: Source::Bytes(data.as_bytes().into()),
        mime_type: MimeType::Specific(mime.to_string()),
    };
    // The library would offer the first text source (the URI list) as plain
    // text too; the paths are what a text field should get.
    let mut sources = vec![
        source(&uris, "text/uri-list"),
        source(&gnome, "x-special/gnome-copied-files"),
    ];
    for mime in [
        "text/plain;charset=utf-8",
        "text/plain",
        "UTF8_STRING",
        "STRING",
        "TEXT",
    ] {
        sources.push(source(&text, mime));
    }
    let mut options = Options::new();
    options
        .foreground(true)
        .omit_additional_text_mime_types(true);
    let prepared = options
        .prepare_copy_multi(sources)
        .map_err(|_| PlatformError::Failed)?;
    std::thread::Builder::new()
        .name("copy-as-file".into())
        .spawn(move || {
            let _ = prepared.serve();
        })
        .map_err(|_| PlatformError::Failed)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(p: &[&str]) -> Vec<PathBuf> {
        p.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn uri_list_is_crlf_terminated_percent_encoded_uris() {
        assert_eq!(
            uri_list(&paths(&["/home/a/My Docs/r#1.txt", "/b.txt"])).unwrap(),
            "file:///home/a/My%20Docs/r%231.txt\r\nfile:///b.txt\r\n"
        );
    }

    #[test]
    fn gnome_copied_files_names_the_action_first_and_has_no_trailing_newline() {
        assert_eq!(
            gnome_copied_files(&paths(&["/a b.txt", "/c.txt"])).unwrap(),
            "copy\nfile:///a%20b.txt\nfile:///c.txt"
        );
    }

    #[test]
    fn relative_paths_have_no_uri() {
        assert!(uri_list(&paths(&["a.txt"])).is_none());
        assert!(gnome_copied_files(&paths(&["a.txt"])).is_none());
    }

    /// Needs a Wayland compositor with data-control; skipped without one
    /// (CI runs under xvfb, which has none).
    #[test]
    fn copied_files_can_be_read_back_from_the_wayland_clipboard() {
        use std::io::Read;
        use wl_clipboard_rs::paste::{ClipboardType, MimeType, Seat, get_contents};
        if !can_copy_files() {
            eprintln!("skipped: no Wayland data-control");
            return;
        }
        copy_files(&paths(&["/tmp/a b.txt"])).expect("copy");
        let read = |mime: &'static str| {
            let (mut pipe, _) = get_contents(
                ClipboardType::Regular,
                Seat::Unspecified,
                MimeType::Specific(mime),
            )
            .unwrap_or_else(|e| panic!("clipboard offers {mime}: {e}"));
            let mut got = String::new();
            pipe.read_to_string(&mut got).unwrap();
            got
        };
        assert_eq!(read("text/uri-list"), "file:///tmp/a%20b.txt\r\n");
        assert_eq!(
            read("x-special/gnome-copied-files"),
            "copy\nfile:///tmp/a%20b.txt"
        );
        // A text field gets the path, not the URI.
        assert_eq!(read("text/plain"), "/tmp/a b.txt");
    }
}
