//! What the results table and empty state show, as plain text.

use locate64_core::civil_from_unix;
use locate64_core::search_window::{Mode, Row, ViewState};

/// The text cells of one result row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowCells {
    pub name: String,
    pub path: String,
    pub size: String,
    pub modified: String,
}

/// The cells the table shows for a row.
pub fn row_cells(row: &Row) -> RowCells {
    RowCells {
        name: row.hit.name().to_string(),
        path: row.hit.published_path().to_string(),
        size: size_text(row.hit.display_size()),
        modified: modified_text(row.hit.mtime()),
    }
}

/// The message shown in place of the table, if any. "No Hits" only appears
/// once the current search has returned; a Config without Databases says so.
// TODO(search-window/02): "No Databases configured" moves into the model.
// TODO(search-window/02,14): this text moves into a model message.
pub fn empty_state_text(view: &ViewState, source_count: usize) -> Option<&'static str> {
    match view.mode {
        Mode::StartPanel => Some("Type to search"),
        Mode::Results if source_count == 0 => Some("No Databases configured"),
        Mode::Results if view.rows.is_empty() && view.status.is_some() => Some("No Hits"),
        Mode::Results => None,
    }
}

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

/// A Unix timestamp as `YYYY-MM-DD HH:MM` in UTC.
pub fn modified_text(unix_seconds: i64) -> String {
    let t = civil_from_unix(unix_seconds);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute
    )
}
