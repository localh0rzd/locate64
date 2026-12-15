//! The serializable view of a Hit shared by the CLI and the Server.
use crate::hit::{Hit, HitExtras, RankClass};
use crate::index::{Entry, EntryFlags, EntryKind, FolderTotals, last_segment};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Every Hit field in the JSON shape that the CLI prints and the Server
/// returns. Obtained from [`Hit::json_view`].
#[derive(Serialize)]
pub struct HitJson<'a> {
    database: Option<&'a str>,
    path: &'a str,
    name: &'a str,
    #[serde(rename = "type")]
    kind: EntryKind,
    flags: EntryFlags,
    size: Option<u64>,
    folder_size: Option<u64>,
    entry_count: Option<u64>,
    mtime: i64,
    btime: Option<i64>,
    name_match_ranges: Vec<[usize; 2]>,
    path_match_ranges: Vec<[usize; 2]>,
    matched_via_folded_name: bool,
    folded_name: Option<&'a str>,
    rank_class: RankClass,
    #[serde(skip_serializing_if = "Option::is_none")]
    web_link: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    web_folder_link: Option<&'a str>,
}

fn ranges(r: &[Range<usize>]) -> Vec<[usize; 2]> {
    r.iter().map(|r| [r.start, r.end]).collect()
}

impl Hit {
    /// This Hit as its JSON-serializable view.
    pub fn json_view(&self) -> HitJson<'_> {
        let h = self;
        HitJson {
            database: h.database(),
            path: h.published_path(),
            name: h.name(),
            kind: h.kind(),
            flags: h.flags(),
            size: h.size(),
            folder_size: h.folder_size(),
            entry_count: h.entry_count(),
            mtime: h.mtime(),
            btime: h.btime(),
            name_match_ranges: ranges(h.name_match_ranges()),
            path_match_ranges: ranges(h.path_match_ranges()),
            matched_via_folded_name: h.matched_only_via_folded_name(),
            folded_name: h.folded_name(),
            rank_class: h.rank_class(),
            web_link: h.web_link(),
            web_folder_link: h.web_folder_link(),
        }
    }
}

/// A Hit as received from a Server: the owned, deserializable counterpart of
/// [`HitJson`]. Convert it with `Hit::from`.
#[derive(Deserialize)]
pub struct WireHit {
    database: Option<String>,
    path: String,
    #[serde(rename = "type")]
    kind: EntryKind,
    #[serde(default)]
    flags: EntryFlags,
    size: Option<u64>,
    folder_size: Option<u64>,
    entry_count: Option<u64>,
    mtime: i64,
    btime: Option<i64>,
    #[serde(default)]
    name_match_ranges: Vec<[usize; 2]>,
    #[serde(default)]
    path_match_ranges: Vec<[usize; 2]>,
    #[serde(default)]
    folded_name: Option<String>,
    rank_class: RankClass,
    #[serde(default)]
    web_link: Option<String>,
    #[serde(default)]
    web_folder_link: Option<String>,
}

impl From<WireHit> for Hit {
    fn from(w: WireHit) -> Hit {
        let entry = Entry {
            published_path: w.path,
            kind: w.kind,
            size: w.size.unwrap_or(0),
            mtime: w.mtime,
            btime: w.btime,
            flags: w.flags,
        };
        let folder = w
            .folder_size
            .zip(w.entry_count)
            .map(|(size, entry_count)| FolderTotals { size, entry_count });
        // A Server's ranges are untrusted: keep only those that slice `text`.
        let ranges = |r: Vec<[usize; 2]>, text: &str| -> Vec<std::ops::Range<usize>> {
            r.into_iter()
                .filter(|&[a, b]| {
                    a <= b
                        && b <= text.len()
                        && text.is_char_boundary(a)
                        && text.is_char_boundary(b)
                })
                .map(|[a, b]| a..b)
                .collect()
        };
        let name_ranges = ranges(w.name_match_ranges, last_segment(&entry.published_path));
        let path_ranges = ranges(w.path_match_ranges, &entry.published_path);
        let extras = HitExtras {
            database: w.database,
            rank_class: w.rank_class,
            folded_name: w.folded_name,
            name_ranges,
            path_ranges,
            web_link: w.web_link,
            web_folder_link: w.web_folder_link,
        };
        Hit::new(entry, folder, extras)
    }
}

impl Serialize for Hit {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.json_view().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Hit {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Hit, D::Error> {
        WireHit::deserialize(deserializer).map(Hit::from)
    }
}
