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
    let t = locate64_core::civil_from_unix(secs);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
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
                let size = h.display_size().map_or("-".to_string(), |s| s.to_string());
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
