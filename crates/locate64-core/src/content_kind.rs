//! What a file is by its extension: shared by the content module (Server and
//! native GUI) and the search window (the Viewer), and built without the
//! `content` feature so that the web build has it too.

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

/// The kind a file name's extension says (`Other` when it has none).
pub(crate) fn by_extension(name: &str) -> ContentKind {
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
