//! The texts and sizes every client shows the same way: byte sizes,
//! durations, a Hit's type and flags cells, and the thumbnail sizes the
//! Server offers. The GUI and the browser (through `locate64-wasm`) call
//! these, so neither repeats them.
//!
//! TODO(fluent): these are English strings, not message ids, as native's
//! other cells are; the shared Fluent catalogs will take over the words.
use crate::hit::Hit;
use crate::index::EntryKind;

/// A size such as `1.5 KiB`; empty when there is none.
pub fn size_text(size: Option<u64>) -> String {
    let Some(bytes) = size else {
        return String::new();
    };
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB"] {
        value /= 1024.0;
        unit = next;
        if value < 1024.0 {
            break;
        }
    }
    format!("{value:.1} {unit}")
}

/// `42` as `42 s`, `185` as `3 min 05 s`, `3720` as `1 h 02 min`.
pub fn duration_text(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds < 3600 {
        format!("{} min {:02} s", seconds / 60, seconds % 60)
    } else {
        format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60)
    }
}

/// A duration in milliseconds: tenths of a second under a minute (`3.2 s`),
/// else as [`duration_text`].
pub fn duration_ms_text(ms: u64) -> String {
    if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.0)
    } else {
        duration_text(ms / 1000)
    }
}

/// The Type cell of a Hit: `file`, `folder` or `link`.
pub fn hit_type_text(hit: &Hit) -> &'static str {
    match hit.kind() {
        EntryKind::File => "file",
        EntryKind::Dir => "folder",
        EntryKind::Link => "link",
    }
}

/// The Flags cell of a Hit: the names of the flags that are set, `, `-joined.
pub fn hit_flags_text(hit: &Hit) -> String {
    let f = hit.flags();
    [
        (f.hidden, "hidden"),
        (f.system, "system"),
        (f.readonly, "readonly"),
        (f.symlink, "symlink"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect::<Vec<_>>()
    .join(", ")
}

/// The sizes a thumbnail may be asked for: the longest side in pixels. This is
/// the Server's thumbnail contract (its endpoint answers 400 to any other),
/// kept here, ungated, so the GUI and the wasm build (which has no `content`
/// module) pick the same size; `content::thumbnail` re-exports it.
pub const THUMBNAIL_BUCKETS: [u32; 3] = [128, 256, 512];

/// The smallest thumbnail size that holds `wanted` pixels, else the largest.
pub fn thumbnail_bucket_for(wanted: u32) -> u32 {
    THUMBNAIL_BUCKETS
        .into_iter()
        .find(|b| *b >= wanted)
        .unwrap_or(THUMBNAIL_BUCKETS[THUMBNAIL_BUCKETS.len() - 1])
}
