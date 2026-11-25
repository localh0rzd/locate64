//! Content module: what a file is (`sniff`) and what its first bytes say
//! (`text_preview`), what an archive holds (`archive_listing`) and what a
//! picture looks like small (`thumbnail`). Shared by the Server and the native GUI so that a local
//! file previews the way a remote one does. It does no path resolution and
//! no access checks: callers hand it bytes.
use std::io::Read;

mod archive;
mod thumbnail;
pub use archive::{ArchiveEntry, ArchiveError, ArchiveLimits, ArchiveListing, archive_listing};
pub use thumbnail::{
    Pixels, THUMBNAIL_BUCKETS, Thumbnail, ThumbnailError, ThumbnailFormat, ThumbnailLimits,
    decode_rgba, svg_thumbnail, thumbnail,
};

/// What a file is, from its extension and magic bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    Text,
    Image,
    Svg,
    Pdf,
    Audio,
    Video,
    Archive,
    Other,
}

/// How a text preview was decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    /// The legacy fallback, read as Windows-1252 (Latin-1 with printable
    /// characters in 0x80-0x9F).
    Latin1,
}

impl TextEncoding {
    /// The label a client shows.
    pub fn label(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "utf-8",
            TextEncoding::Utf16Le => "utf-16le",
            TextEncoding::Utf16Be => "utf-16be",
            TextEncoding::Latin1 => "latin-1",
        }
    }
}

/// Decoded text from the start of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextPreview {
    pub text: String,
    pub encoding: TextEncoding,
    /// The file has more bytes than the limit allowed.
    pub truncated: bool,
}

/// The start of a file is read for `sniff` from this many bytes.
pub const SNIFF_BYTES: usize = 512;

/// The kind of a file with this `name` whose first bytes are `head`. Magic
/// bytes win over the extension; an unrecognised file is `Other` (a caller
/// may still try `text_preview`).
pub fn sniff(name: &str, head: &[u8]) -> ContentKind {
    let by_name = by_extension(name);
    match by_magic(head) {
        // a few bytes of magic can start an ordinary text file ("BZh", "ID3",
        // "OggS"), so a text extension outranks those
        Some((_, Strength::Weak)) if by_name == ContentKind::Text => ContentKind::Text,
        Some((kind, _)) => kind,
        None => by_name,
    }
}

/// How much a magic number says: a short one is weak.
#[derive(PartialEq, Eq)]
enum Strength {
    Strong,
    Weak,
}

fn by_magic(head: &[u8]) -> Option<(ContentKind, Strength)> {
    magic(head).map(|(kind, strength, _)| (kind, strength))
}

/// The magic number table: kind, how much it says, and the MIME type.
fn magic(head: &[u8]) -> Option<(ContentKind, Strength, &'static str)> {
    use ContentKind::*;
    use Strength::*;
    let starts = |m: &[u8]| head.starts_with(m);
    let at = |offset: usize, m: &[u8]| head.get(offset..offset + m.len()) == Some(m);
    Some(if starts(b"\x89PNG\r\n\x1a\n") {
        (Image, Strong, "image/png")
    } else if starts(b"\xff\xd8\xff") {
        (Image, Strong, "image/jpeg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        (Image, Strong, "image/gif")
    } else if starts(b"RIFF") && at(8, b"WEBP") {
        (Image, Strong, "image/webp")
    } else if starts(b"BM") && head.len() > 14 && head[6..10] == [0; 4] {
        (Image, Weak, "image/bmp")
    } else if starts(b"%PDF-") {
        (Pdf, Strong, "application/pdf")
    } else if starts(b"PK\x03\x04") {
        (Archive, Strong, "application/zip")
    } else if starts(b"7z\xbc\xaf\x27\x1c") {
        (Archive, Strong, "application/x-7z-compressed")
    } else if starts(b"\xfd7zXZ\0") {
        (Archive, Strong, "application/x-xz")
    } else if starts(b"\x28\xb5\x2f\xfd") {
        (Archive, Strong, "application/zstd")
    } else if starts(b"Rar!\x1a\x07") {
        (Archive, Strong, "application/vnd.rar")
    } else if at(257, b"ustar") {
        (Archive, Strong, "application/x-tar")
    } else if starts(b"\x1f\x8b") {
        (Archive, Weak, "application/gzip")
    } else if starts(b"BZh") {
        (Archive, Weak, "application/x-bzip2")
    } else if starts(b"RIFF") && at(8, b"WAVE") {
        (Audio, Strong, "audio/x-wav")
    } else if starts(b"ID3") {
        (Audio, Weak, "audio/mpeg")
    } else if starts(b"OggS") {
        (Audio, Weak, "audio/ogg")
    } else if starts(b"fLaC") {
        (Audio, Weak, "audio/flac")
    } else if at(4, b"ftyp") {
        // one container for video, photos and audio: the brand tells which
        // (the kind stays Video, as `sniff` has always said)
        let mime = match head.get(8..12) {
            Some(b"heic" | b"heix" | b"mif1" | b"msf1") => "image/heif",
            Some(b"avif") => "image/avif",
            Some(b"qt  ") => "video/quicktime",
            Some(b"M4A ") => "audio/mp4",
            _ => "video/mp4",
        };
        (Video, Strong, mime)
    } else if starts(b"\x1a\x45\xdf\xa3") {
        (Video, Strong, "video/x-matroska")
    } else if starts(b"RIFF") && at(8, b"AVI ") {
        (Video, Strong, "video/x-msvideo")
    } else {
        return None;
    })
}

/// The MIME type of a file with this `name` whose first bytes are `head`:
/// from the magic number when there is one, else a fixed table of
/// extensions (the common image, document, audio, video and font types).
/// `None` when neither knows it.
pub fn mime_for(name: &str, head: &[u8]) -> Option<&'static str> {
    if let Some((_, _, mime)) = magic(head) {
        return Some(mime);
    }
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    Some(match ext.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "heic" | "heif" => "image/heif",
        "jxl" => "image/jxl",
        "ico" => "image/vnd.microsoft.icon",
        "pdf" => "application/pdf",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/x-wav",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => return None,
    })
}

fn by_extension(name: &str) -> ContentKind {
    use ContentKind::*;
    let ext = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => return Other,
    };
    match ext.as_str() {
        "txt" | "log" | "md" | "markdown" | "rst" | "csv" | "tsv" | "json" | "yaml" | "yml"
        | "toml" | "ini" | "cfg" | "conf" | "xml" | "html" | "htm" | "css" | "js" | "ts" | "rs"
        | "py" | "c" | "h" | "cpp" | "hpp" | "java" | "go" | "rb" | "sh" | "sql" | "tex" => Text,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "avif" => Image,
        "svg" => Svg,
        "pdf" => Pdf,
        "zip" | "rar" | "tar" | "gz" | "tgz" | "xz" | "txz" | "zst" | "bz2" | "tbz2" | "7z" => {
            Archive
        }
        "mp3" | "ogg" | "oga" | "wav" | "flac" | "m4a" | "aac" | "opus" => Audio,
        "mp4" | "m4v" | "webm" | "mkv" | "avi" | "mov" => Video,
        _ => Other,
    }
}

/// The first `max_bytes` of what `reader` yields, decoded as text, or `None`
/// when it is binary. UTF-16 is recognised by its byte order mark, UTF-8 by
/// validity, and anything else falls back to Latin-1. The limit never
/// splits a character.
pub fn text_preview(reader: impl Read, max_bytes: usize) -> std::io::Result<Option<TextPreview>> {
    let mut bytes = Vec::new();
    reader
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > max_bytes;
    bytes.truncate(max_bytes);

    let utf16 = |bytes: &[u8], big_endian: bool| {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| {
                if big_endian {
                    u16::from_be_bytes(*p)
                } else {
                    u16::from_le_bytes(*p)
                }
            })
            .collect();
        // a surrogate pair cut by the limit leaves a lone high surrogate
        let end = match units.last() {
            Some(u) if truncated && (0xD800..0xDC00).contains(u) => units.len() - 1,
            _ => units.len(),
        };
        String::from_utf16_lossy(&units[..end])
    };
    let bom_utf16 = |bom: [u8; 2]| bytes.starts_with(&bom);
    let (text, encoding) = if bom_utf16([0xFF, 0xFE]) || bom_utf16([0xFE, 0xFF]) {
        let big_endian = bytes[0] == 0xFE;
        let text = utf16(&bytes[2..], big_endian);
        // lone surrogates decode to U+FFFD: too many of them is not text
        if text_looks_binary(&text) {
            return Ok(None);
        }
        let encoding = if big_endian {
            TextEncoding::Utf16Be
        } else {
            TextEncoding::Utf16Le
        };
        (text, encoding)
    } else if looks_binary(&bytes) {
        return Ok(None);
    } else {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        match std::str::from_utf8(body) {
            Ok(text) => (text.to_string(), TextEncoding::Utf8),
            // an incomplete character at the cut is the limit, not Latin-1
            Err(e) if truncated && e.error_len().is_none() => (
                String::from_utf8_lossy(&body[..e.valid_up_to()]).into_owned(),
                TextEncoding::Utf8,
            ),
            Err(_) => (
                body.iter().map(|&b| cp1252(b)).collect(),
                TextEncoding::Latin1,
            ),
        }
    };
    Ok(Some(TextPreview {
        text,
        encoding,
        truncated,
    }))
}

/// The character of a byte in Windows-1252; the five bytes it leaves
/// undefined keep their Latin-1 value.
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[usize::from(b - 0x80)],
        _ => b as char,
    }
}

/// Whether decoded text is not text: a NUL, replacement characters from
/// invalid UTF-16, or control characters, a tenth or more of the characters.
fn text_looks_binary(text: &str) -> bool {
    let odd = text
        .chars()
        .filter(|&c| {
            c == '\0'
                || c == '\u{FFFD}'
                || (c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{c}' | '\u{1b}'))
        })
        .count();
    odd > 0 && (text.contains('\0') || odd * 10 >= text.chars().count().max(1))
}

/// Whether bytes without a UTF-16 byte order mark are not text: a NUL, or
/// control characters making up a tenth or more of them.
fn looks_binary(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return true;
    }
    let controls = bytes
        .iter()
        .filter(|&&b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)) || b == 0x7f)
        .count();
    controls * 10 >= bytes.len().max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(bytes: &[u8], max: usize) -> Option<TextPreview> {
        text_preview(bytes, max).unwrap()
    }

    #[test]
    fn utf8_text_decodes_whole_when_under_the_limit() {
        let p = preview("héllo wörld\n".as_bytes(), 1024).unwrap();
        assert_eq!(p.text, "héllo wörld\n");
        assert_eq!(p.encoding, TextEncoding::Utf8);
        assert!(!p.truncated);
    }

    #[test]
    fn utf16_with_a_byte_order_mark_decodes_either_way_round() {
        let units: Vec<u16> = "añb€".encode_utf16().collect();
        let mut le = vec![0xFF, 0xFE];
        le.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        let mut be = vec![0xFE, 0xFF];
        be.extend(units.iter().flat_map(|u| u.to_be_bytes()));
        let p = preview(&le, 1024).unwrap();
        assert_eq!(
            (p.text.as_str(), p.encoding),
            ("añb€", TextEncoding::Utf16Le)
        );
        let p = preview(&be, 1024).unwrap();
        assert_eq!(
            (p.text.as_str(), p.encoding),
            ("añb€", TextEncoding::Utf16Be)
        );
    }

    #[test]
    fn bytes_that_are_not_utf8_fall_back_to_latin_1() {
        // "café" with a Latin-1 é (0xE9)
        let p = preview(b"caf\xe9 au lait", 1024).unwrap();
        assert_eq!(p.text, "café au lait");
        assert_eq!(p.encoding, TextEncoding::Latin1);
    }

    #[test]
    fn binary_content_is_detected() {
        assert_eq!(preview(b"\x00\x01\x02\x03binary", 1024), None);
        assert_eq!(
            preview(&[1u8, 2, 3, 4, 5, 6, 7, 8, 9, 14, 15, 16], 1024),
            None
        );
        assert_eq!(preview(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR", 1024), None);
    }

    #[test]
    fn the_limit_sets_the_truncated_flag_and_never_splits_a_character() {
        let p = preview(b"abcdef", 6).unwrap();
        assert_eq!((p.text.as_str(), p.truncated), ("abcdef", false));
        let p = preview(b"abcdefg", 6).unwrap();
        assert_eq!((p.text.as_str(), p.truncated), ("abcdef", true));
        // "é" is two bytes; a limit of 2 would cut it in half
        let p = preview("aéb".as_bytes(), 2).unwrap();
        assert_eq!(
            (p.text.as_str(), p.encoding, p.truncated),
            ("a", TextEncoding::Utf8, true)
        );
        // a surrogate pair cut in half
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("a😀".encode_utf16().flat_map(|u| u.to_le_bytes()));
        let p = preview(&bytes, 4).unwrap();
        assert_eq!((p.text.as_str(), p.truncated), ("a", true));
    }

    #[test]
    fn utf16_that_is_really_binary_is_detected_after_decoding() {
        // a BOM followed by NULs and lone surrogates
        assert_eq!(preview(&[0xFF, 0xFE, 0, 0, 0x41, 0], 1024), None);
        assert_eq!(
            preview(&[0xFF, 0xFE, 0x00, 0xD8, 0x00, 0xD8, 0x41, 0], 1024),
            None
        );
        let mut ok = vec![0xFF, 0xFE];
        ok.extend("tab\there\n".encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert!(preview(&ok, 1024).is_some());
    }

    #[test]
    fn the_legacy_fallback_reads_windows_1252_punctuation() {
        // 0x93 0x94 are curly quotes, 0x80 the euro sign, 0x81 stays U+0081
        let p = preview(b"\x93hi\x94 \x80 caf\xe9", 1024).unwrap();
        assert_eq!(p.text, "\u{201c}hi\u{201d} \u{20ac} café");
        assert_eq!(p.encoding, TextEncoding::Latin1);
        assert_eq!(preview(b"a\x81b\xe9", 1024).unwrap().text, "a\u{81}bé");
    }

    #[test]
    fn a_text_extension_outranks_a_short_magic_number() {
        assert_eq!(sniff("notes.txt", b"ID3 tags are fun"), ContentKind::Text);
        assert_eq!(sniff("a.md", b"BZh9 is a prefix"), ContentKind::Text);
        assert_eq!(sniff("a.log", b"OggS happens"), ContentKind::Text);
        assert_eq!(sniff("a.txt", b"fLaC"), ContentKind::Text);
        // a long magic still wins
        assert_eq!(sniff("a.txt", b"%PDF-1.4"), ContentKind::Pdf);
        // and without a text extension the short one decides
        assert_eq!(sniff("a.dat", b"ID3\x03"), ContentKind::Audio);
    }

    #[test]
    fn mime_for_prefers_magic_then_the_extension() {
        assert_eq!(mime_for("x.bin", b"%PDF-1.7"), Some("application/pdf"));
        assert_eq!(mime_for("x.jpg", b"\x89PNG\r\n\x1a\n"), Some("image/png"));
        assert_eq!(mime_for("a.GIF", b"GIF89a"), Some("image/gif"));
        // GIF needs the full signature, as in sniff
        assert_eq!(mime_for("noext", b"GIF8zz"), None);
        assert_eq!(mime_for("clip.MKV", b"zz"), Some("video/x-matroska"));
        assert_eq!(mime_for("x.unknown", b"zz"), None);
        // ISO-BMFF: the brand decides
        assert_eq!(mime_for("a.bin", b"\0\0\0\x18ftypheic"), Some("image/heif"));
        assert_eq!(mime_for("a.bin", b"\0\0\0\x18ftypmif1"), Some("image/heif"));
        assert_eq!(mime_for("a.bin", b"\0\0\0\x1cftypavif"), Some("image/avif"));
        assert_eq!(
            mime_for("a.bin", b"\0\0\0\x14ftypqt  "),
            Some("video/quicktime")
        );
        assert_eq!(mime_for("a.bin", b"\0\0\0\x20ftypM4A "), Some("audio/mp4"));
        assert_eq!(mime_for("a.bin", b"\0\0\0\x18ftypmp42"), Some("video/mp4"));
        assert_eq!(mime_for("a.bin", b"\0\0\0\x18ftyp"), Some("video/mp4"));
        assert_eq!(sniff("a.heic", b"\0\0\0\x18ftypheic"), ContentKind::Video);
        assert_eq!(mime_for(".png", b"zz"), None);
    }

    #[test]
    fn sniff_uses_magic_bytes_then_the_extension() {
        assert_eq!(sniff("x.txt", b"\x89PNG\r\n\x1a\n"), ContentKind::Image);
        assert_eq!(sniff("a.PDF", b""), ContentKind::Pdf);
        assert_eq!(sniff("a.pdf", b"%PDF-1.7"), ContentKind::Pdf);
        assert_eq!(sniff("a.bin", b"PK\x03\x04"), ContentKind::Archive);
        // listed as an archive that cannot be listed, not as a binary file
        assert_eq!(sniff("a.bin", b"Rar!\x1a\x07\0"), ContentKind::Archive);
        assert_eq!(sniff("old.rar", b""), ContentKind::Archive);
        assert_eq!(sniff("a.svg", b"<svg/>"), ContentKind::Svg);
        assert_eq!(sniff("song.mp3", b""), ContentKind::Audio);
        assert_eq!(sniff("a.bin", b"RIFF\0\0\0\0WAVEfmt "), ContentKind::Audio);
        assert_eq!(sniff("clip.mp4", b"\0\0\0\x18ftypmp42"), ContentKind::Video);
        assert_eq!(sniff("notes.rs", b"fn main"), ContentKind::Text);
        assert_eq!(sniff(".txt", b""), ContentKind::Other);
        assert_eq!(sniff("mystery", b"hello"), ContentKind::Other);
    }
}
