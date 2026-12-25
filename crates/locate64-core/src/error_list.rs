//! The Error list of an Update (ADR-0020): the paths it could not read, each
//! with its message, as stored beside the Index.
//!
//! The file is zstd-compressed text: a header line
//! `locate64-errors 1 <index_version> <error_count>`, then one
//! [`format_path_error_line`] line per error. So that an error stays on one
//! line and splits where it was joined, `\`, newline and carriage return are
//! escaped as `\\`, `\n` and `\r`, and a `: ` in a message as `:\s`.

mod model;
pub use model::{ErrorListEvent, ErrorListModel, ErrorRow, ErrorRowKind};

use crate::update_progress::parse_path_error_line;
use std::borrow::Cow;
use std::io::{BufRead as _, Read as _};

/// One path that could not be scanned, with the reason.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct PathError {
    /// The path (Scan path).
    pub path: String,
    /// The error message.
    pub message: String,
}

/// `path: message` on one line, as `locate64 errors` and "Copy all" write it:
/// a newline or carriage return in either is written `\n` or `\r`.
impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (path, message) = (one_line(&self.path), one_line(&self.message));
        write!(f, "{path}: {message}")
    }
}

/// `text` as one line: a newline or carriage return is written `\n` or `\r`.
fn one_line(text: &str) -> Cow<'_, str> {
    if text.contains(['\n', '\r']) {
        Cow::Owned(text.replace('\n', "\\n").replace('\r', "\\r"))
    } else {
        Cow::Borrowed(text)
    }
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
    /// Its text is longer than [`MAX_ERROR_LIST_TEXT`].
    TooLarge,
}

impl std::fmt::Display for ErrorListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ErrorListError::UnknownVersion(v) => {
                write!(f, "unknown error list format version `{v}`")
            }
            ErrorListError::Damaged => write!(f, "the error list is damaged"),
            ErrorListError::TooLarge => write!(f, "the error list is too large to read"),
        }
    }
}

impl std::error::Error for ErrorListError {}

const MAGIC: &str = "locate64-errors";
const FORMAT_VERSION: &str = "1";

/// The most text a reader decompresses: far above real lists (200,000 errors
/// are a few tens of MiB), so that a hostile reply of a few bytes cannot
/// exhaust memory.
const MAX_ERROR_LIST_TEXT: u64 = 512 << 20;
/// The largest window a frame may declare, which the decoder allocates.
const MAX_WINDOW: u64 = 8 << 20;

type Decoder<R> = ruzstd::decoding::StreamingDecoder<R, ruzstd::decoding::FrameDecoder>;

fn decoder<R: std::io::Read>(source: R) -> Result<Decoder<R>, ErrorListError> {
    ruzstd::decoding::StreamingDecoder::new_with_max_window_size(source, MAX_WINDOW)
        .map_err(|_| ErrorListError::Damaged)
}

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

/// The Index version and error count a header line states.
fn parse_header(line: &str) -> Result<(u64, u64), ErrorListError> {
    let mut header = line.split(' ');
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
    Ok((number()?, number()?))
}

/// Longer than any header line: two numbers of at most 20 digits each.
const MAX_HEADER: u64 = 128;

/// What the first line of an Error list file states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ErrorListHeader {
    /// The Index version of the Update that met the errors.
    pub index_version: u64,
    pub error_count: u64,
}

/// The header of an Error list file, decoding only its start, so that it
/// costs the same however long the list is. The rest is not checked.
pub fn read_error_list_header(
    source: impl std::io::Read,
) -> Result<ErrorListHeader, ErrorListError> {
    let mut line = String::new();
    std::io::BufReader::with_capacity(MAX_HEADER as usize, decoder(source)?)
        .take(MAX_HEADER)
        .read_line(&mut line)
        .map_err(|_| ErrorListError::Damaged)?;
    let line = line.strip_suffix('\n').ok_or(ErrorListError::Damaged)?;
    parse_header(line).map(|(index_version, error_count)| ErrorListHeader {
        index_version,
        error_count,
    })
}

/// The Index version in [`read_error_list_header`].
pub fn read_error_list_index_version(source: impl std::io::Read) -> Result<u64, ErrorListError> {
    read_error_list_header(source).map(|header| header.index_version)
}

/// Decodes the bytes of an Error list file.
pub fn read_error_list(bytes: &[u8]) -> Result<ErrorList, ErrorListError> {
    read_error_list_within(bytes, MAX_ERROR_LIST_TEXT)
}

/// [`read_error_list`], refusing more than `max_text` bytes of text.
fn read_error_list_within(bytes: &[u8], max_text: u64) -> Result<ErrorList, ErrorListError> {
    let mut text = Vec::new();
    decoder(bytes)?
        .take(max_text.saturating_add(1))
        .read_to_end(&mut text)
        .map_err(|_| ErrorListError::Damaged)?;
    if text.len() as u64 > max_text {
        return Err(ErrorListError::TooLarge);
    }
    let text = String::from_utf8(text).map_err(|_| ErrorListError::Damaged)?;
    let mut lines = text
        .strip_suffix('\n')
        .ok_or(ErrorListError::Damaged)?
        .split('\n');
    let (index_version, count) = parse_header(lines.next().unwrap_or_default())?;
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

    #[test]
    fn the_index_version_is_read_from_the_start_of_the_file_alone() {
        let errors: Vec<PathError> = (0..200_000u64)
            .map(|i| PathError {
                path: format!("/{}", i.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
                message: "Permission denied".into(),
            })
            .collect();
        let bytes = encode_error_list(u64::MAX, &errors);
        let start = &bytes[..bytes.len() / 2];
        assert!(read_error_list(start).is_err());
        assert_eq!(read_error_list_index_version(start), Ok(u64::MAX));
    }

    #[test]
    fn the_header_states_the_index_version_and_the_count() {
        let errors = vec![
            PathError {
                path: "/a".into(),
                message: "denied".into(),
            };
            3
        ];
        let header = read_error_list_header(&encode_error_list(7, &errors)[..]).unwrap();
        assert_eq!((header.index_version, header.error_count), (7, 3));
    }

    #[test]
    fn no_index_version_is_read_from_what_is_not_an_error_list() {
        let unknown = ruzstd::encoding::compress_to_vec(
            "locate64-errors 2 9 0\n".as_bytes(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        assert_eq!(
            read_error_list_index_version(&unknown[..]),
            Err(ErrorListError::UnknownVersion("2".into()))
        );
        assert_eq!(
            read_error_list_index_version(&b"text"[..]),
            Err(ErrorListError::Damaged)
        );
    }

    #[test]
    fn a_list_whose_text_is_longer_than_the_limit_is_refused() {
        let errors = vec![
            PathError {
                path: "/a".repeat(100),
                message: "denied".into(),
            };
            1000
        ];
        let bytes = encode_error_list(9, &errors);
        let text = ruzstd_text_len(&bytes);
        // a few bytes on the wire stand for far more text
        assert!((bytes.len() as u64) < text / 20);
        assert_eq!(
            read_error_list_within(&bytes, text - 1),
            Err(ErrorListError::TooLarge)
        );
        assert_eq!(read_error_list_within(&bytes, text).unwrap().errors, errors);
    }

    fn ruzstd_text_len(bytes: &[u8]) -> u64 {
        let mut text = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(bytes)
            .unwrap()
            .read_to_end(&mut text)
            .unwrap();
        text.len() as u64
    }

    #[test]
    fn a_frame_declaring_a_huge_window_is_refused_by_both_readers() {
        // zstd magic, frame header (window descriptor only), one empty last raw block
        let frame = |window_descriptor| [0x28, 0xB5, 0x2F, 0xFD, 0, window_descriptor, 1, 0, 0];
        // 8 MiB, the cap
        assert!(decoder(&frame(0x68)[..]).is_ok());
        for window_descriptor in [0x70u8, 0xF8] {
            let frame = frame(window_descriptor);
            assert!(decoder(&frame[..]).is_err(), "{window_descriptor:#x}");
            assert_eq!(read_error_list(&frame), Err(ErrorListError::Damaged));
            assert_eq!(
                read_error_list_index_version(&frame[..]),
                Err(ErrorListError::Damaged)
            );
        }
    }
}
