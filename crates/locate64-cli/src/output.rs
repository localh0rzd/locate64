//! Rendering Hits: plain, NUL-separated, columns, JSON, NDJSON.
use locate64_core::{EntryKind, Hit, RankClass};
use serde::Serialize;
use std::io::{self, Write};
use std::ops::Range;

#[derive(Clone, Copy)]
pub enum Format {
    Plain,
    Nul,
    Columns,
    Json,
    Ndjson,
}

/// Every Hit field, as the CLI's JSON shape.
#[derive(Serialize)]
struct HitJson<'a> {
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

fn to_json(h: &Hit) -> HitJson<'_> {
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

/// `YYYY-MM-DD HH:MM:SS` in UTC.
fn format_time(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

pub fn write_hits(out: &mut dyn Write, hits: &[Hit], format: Format) -> io::Result<()> {
    match format {
        Format::Plain | Format::Nul => {
            let sep: &[u8] = if matches!(format, Format::Nul) {
                b"\0"
            } else {
                b"\n"
            };
            for h in hits {
                out.write_all(h.published_path().as_bytes())?;
                out.write_all(sep)?;
            }
        }
        Format::Columns => {
            for h in hits {
                let size = h
                    .size()
                    .or(h.folder_size())
                    .map_or("-".to_string(), |s| s.to_string());
                writeln!(
                    out,
                    "{size:>14}  {}  {}",
                    format_time(h.mtime()),
                    h.published_path()
                )?;
            }
        }
        Format::Json => {
            let all: Vec<HitJson<'_>> = hits.iter().map(to_json).collect();
            serde_json::to_writer(&mut *out, &all)?;
            writeln!(out)?;
        }
        Format::Ndjson => {
            for h in hits {
                serde_json::to_writer(&mut *out, &to_json(h))?;
                writeln!(out)?;
            }
        }
    }
    out.flush()
}
