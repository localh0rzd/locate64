//! Small file helpers shared by the stores next to the config file.

use std::path::Path;

/// Replaces `path` with `bytes` atomically: written to a sibling temporary
/// file first, then renamed over it. Creates missing directories.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Whether `base` (lower case) is a name Windows reserves for devices.
fn is_reserved(base: &str) -> bool {
    matches!(base, "con" | "prn" | "aux" | "nul")
        || (base.len() == 4
            && (base.starts_with("com") || base.starts_with("lpt"))
            && base.as_bytes()[3].is_ascii_digit()
            && base.as_bytes()[3] != b'0')
}

/// A file name for `text`: only lower-case letters, digits, `-` and a dot
/// (not the first character) stay as they are; every other byte, upper-case
/// letters included, is written as `%XX`. Distinct texts never share a name,
/// also on a case-insensitive disk, and none can name another directory.
/// A name Windows reserves for a device (`con`, `nul`, `com1` ...) has its
/// first byte escaped too.
pub fn file_name_for(text: &str) -> String {
    let mut name = String::new();
    for (i, b) in text.bytes().enumerate() {
        if b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || (b == b'.' && i > 0) {
            name.push(b as char);
        } else {
            name.push_str(&format!("%{b:02X}"));
        }
    }
    let base = name.split('.').next().unwrap_or_default();
    if is_reserved(base) {
        let first = name.remove(0);
        name.insert_str(0, &format!("%{:02X}", first as u8));
    }
    name
}
