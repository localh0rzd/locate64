//! Server URLs and where their API tokens are kept on disk.

use std::path::{Path, PathBuf};

/// Validates a Server URL typed by a user; see [`normal_url`] for the
/// infallible key form.
///
/// `http`/`https` URL with a host (lowercased) and no user info, without
/// trailing slashes; `None` if it is not one.
pub fn normalise_server_url(input: &str) -> Option<String> {
    let input = input.trim();
    let (scheme, rest) = input.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    if host.is_empty()
        || host.starts_with(':')
        || host.contains('@')
        || rest.chars().any(char::is_whitespace)
    {
        return None;
    }
    let url = format!(
        "{scheme}://{}{}",
        host.to_ascii_lowercase(),
        &rest[host_end..]
    );
    Some(url.trim_end_matches('/').to_string())
}

/// A Server's URL as a stable key (Source ids, token files, per-Server
/// stores): [`normalise_server_url`]'s result, or the input without trailing
/// slashes when that refuses it. Use this where a value is always needed, and
/// `normalise_server_url` to validate user input.
pub fn normal_url(url: &str) -> String {
    normalise_server_url(url).unwrap_or_else(|| url.trim_end_matches('/').to_string())
}

/// The `0600` token file for the Server at `url` (any spelling `normalise_server_url`
/// accepts): `<config_dir>/tokens/<url with every byte outside `[A-Za-z0-9.-]`
/// written as `%XX`>`. Distinct URLs never share a file.
pub fn token_file_path(config_dir: &Path, url: &str) -> PathBuf {
    let url = normal_url(url);
    let mut name = String::new();
    for b in url.bytes() {
        if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' {
            name.push(b as char);
        } else {
            name.push_str(&format!("%{b:02X}"));
        }
    }
    config_dir.join("tokens").join(name)
}
