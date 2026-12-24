//! The Error list of an Update (ADR-0020): the paths it could not read, each
//! with its message, as stored beside the Index.
//!
//! The file is zstd-compressed text: a header line
//! `locate64-errors 1 <index_version> <error_count>`, then one
//! [`format_path_error_line`] line per error. So that an error stays on one
//! line and splits where it was joined, `\`, newline and carriage return are
//! escaped as `\\`, `\n` and `\r`, and a `: ` in a message as `:\s`.

use crate::update_progress::parse_path_error_line;
use std::io::Read as _;

/// One path that could not be scanned, with the reason.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct PathError {
    /// The path (Scan path).
    pub path: String,
    /// The error message.
    pub message: String,
}

/// The stored Error list of a Database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorList {
    /// The Index version of the Update that met these errors.
    pub index_version: u64,
    pub errors: Vec<PathError>,
}

/// Why bytes could not be read as an Error list.
#[derive(Debug, PartialEq, Eq)]
pub enum ErrorListError {
    /// The format version is one this build does not know.
    UnknownVersion(String),
    /// Not an Error list, or a damaged one.
    Damaged,
}

impl std::fmt::Display for ErrorListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ErrorListError::UnknownVersion(v) => {
                write!(f, "unknown error list format version `{v}`")
            }
            ErrorListError::Damaged => write!(f, "the error list is damaged"),
        }
    }
}

impl std::error::Error for ErrorListError {}

const MAGIC: &str = "locate64-errors";
const FORMAT_VERSION: &str = "1";

/// The bytes of the Error list file.
#[cfg(feature = "native")]
pub(crate) fn encode_error_list(index_version: u64, errors: &[PathError]) -> Vec<u8> {
    let mut text = format!(
        "{MAGIC} {FORMAT_VERSION} {index_version} {}\n",
        errors.len()
    );
    for e in errors {
        let message = escape(&e.message).replace(": ", ":\\s");
        text.push_str(&crate::update_progress::format_path_error_line(
            &escape(&e.path),
            &message,
        ));
        text.push('\n');
    }
    ruzstd::encoding::compress_to_vec(text.as_bytes(), ruzstd::encoding::CompressionLevel::Fastest)
}

#[cfg(feature = "native")]
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape(s: &str) -> Result<String, ErrorListError> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next() {
            Some('\\') => '\\',
            Some('n') => '\n',
            Some('r') => '\r',
            Some('s') => ' ',
            _ => return Err(ErrorListError::Damaged),
        });
    }
    Ok(out)
}

/// Decodes the bytes of an Error list file.
pub fn read_error_list(bytes: &[u8]) -> Result<ErrorList, ErrorListError> {
    let mut text = String::new();
    ruzstd::decoding::StreamingDecoder::new(bytes)
        .map_err(|_| ErrorListError::Damaged)?
        .read_to_string(&mut text)
        .map_err(|_| ErrorListError::Damaged)?;
    let mut lines = text
        .strip_suffix('\n')
        .ok_or(ErrorListError::Damaged)?
        .split('\n');
    let mut header = lines.next().unwrap_or_default().split(' ');
    if header.next() != Some(MAGIC) {
        return Err(ErrorListError::Damaged);
    }
    match header.next() {
        Some(FORMAT_VERSION) => {}
        Some(other) => return Err(ErrorListError::UnknownVersion(other.into())),
        None => return Err(ErrorListError::Damaged),
    }
    let mut number = || {
        header
            .next()
            .and_then(|n| n.parse::<u64>().ok())
            .ok_or(ErrorListError::Damaged)
    };
    let (index_version, count) = (number()?, number()?);
    let errors = lines
        .map(|line| {
            let (path, message) = parse_path_error_line(line).ok_or(ErrorListError::Damaged)?;
            Ok(PathError {
                path: unescape(path)?,
                message: unescape(message)?,
            })
        })
        .collect::<Result<Vec<_>, ErrorListError>>()?;
    if errors.len() as u64 != count {
        return Err(ErrorListError::Damaged);
    }
    Ok(ErrorList {
        index_version,
        errors,
    })
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;

    #[test]
    fn what_the_encoder_escapes_reads_back_unchanged() {
        let text = "a: b\nc\\d\r: \\s".to_string();
        let errors = vec![PathError {
            path: format!("/{text}"),
            message: text,
        }];
        let list = read_error_list(&encode_error_list(9, &errors)).unwrap();
        assert_eq!(list.index_version, 9);
        assert_eq!(list.errors, errors);
    }
}
