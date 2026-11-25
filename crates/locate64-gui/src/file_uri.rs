//! `file://` URIs of local paths.

/// The `file://` URI of an absolute path, percent-encoded the way GLib's
/// `g_filename_to_uri` does (what the programs that fill the cache use, and
/// the thumbnail's name is the MD5 of it): ASCII letters, digits and
/// `-_.~!$&'()*+,=:@/` stay (`;` is encoded, as GLib does), every other byte is `%XX` in upper case.
pub(crate) fn file_uri(path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    let mut uri = String::from("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~!$&'()*+,=:@/".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    Some(uri)
}
