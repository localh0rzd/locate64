//! The serializable view of a Hit shared by the CLI and the Server.
use crate::hit::{Hit, RankClass};
use crate::index::EntryKind;
use serde::Serialize;
use std::ops::Range;

/// Every Hit field in the JSON shape that the CLI prints and the Server
/// returns. Obtained from [`Hit::json_view`].
#[derive(Serialize)]
pub struct HitJson<'a> {
    database: Option<&'a str>,
    path: &'a str,
    name: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    flags: FlagsJson,
    size: Option<u64>,
    folder_size: Option<u64>,
    entry_count: Option<u64>,
    mtime: i64,
    btime: Option<i64>,
    name_match_ranges: Vec<[usize; 2]>,
    path_match_ranges: Vec<[usize; 2]>,
    matched_via_folded_name: bool,
    folded_name: Option<&'a str>,
    rank_class: &'static str,
}

#[derive(Serialize)]
struct FlagsJson {
    hidden: bool,
    system: bool,
    readonly: bool,
    symlink: bool,
}

fn ranges(r: &[Range<usize>]) -> Vec<[usize; 2]> {
    r.iter().map(|r| [r.start, r.end]).collect()
}

impl Hit {
    /// This Hit as its JSON-serializable view.
    pub fn json_view(&self) -> HitJson<'_> {
        let h = self;
        let flags = h.flags();
        HitJson {
            database: h.database(),
            path: h.published_path(),
            name: h.name(),
            kind: match h.kind() {
                EntryKind::File => "file",
                EntryKind::Dir => "dir",
                EntryKind::Link => "link",
            },
            flags: FlagsJson {
                hidden: flags.hidden,
                system: flags.system,
                readonly: flags.readonly,
                symlink: flags.symlink,
            },
            size: h.size(),
            folder_size: h.folder_size(),
            entry_count: h.entry_count(),
            mtime: h.mtime(),
            btime: h.btime(),
            name_match_ranges: ranges(h.name_match_ranges()),
            path_match_ranges: ranges(h.path_match_ranges()),
            matched_via_folded_name: h.matched_only_via_folded_name(),
            folded_name: h.folded_name(),
            rank_class: match h.rank_class() {
                RankClass::Exact => "exact",
                RankClass::Prefix => "prefix",
                RankClass::Substring => "substring",
            },
        }
    }
}
