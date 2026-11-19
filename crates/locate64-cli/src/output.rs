//! Rendering Hits: plain, NUL-separated, columns, JSON, NDJSON.
use locate64_core::Hit;
use std::io::{self, Write};

#[derive(Clone, Copy)]
pub enum Format {
    Plain,
    Nul,
    Columns,
    Json,
    Ndjson,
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
            let all: Vec<_> = hits.iter().map(Hit::json_view).collect();
            serde_json::to_writer(&mut *out, &all)?;
            writeln!(out)?;
        }
        Format::Ndjson => {
            for h in hits {
                serde_json::to_writer(&mut *out, &h.json_view())?;
                writeln!(out)?;
            }
        }
    }
    out.flush()
}
