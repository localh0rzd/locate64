//! What the results table and empty state show, as plain text.

use locate64_core::civil_from_unix;
use locate64_core::search_window::{
    Message, MessageArg, Mode, Row, Sidebar, SourceHealth, SourceId, ViewState,
};

/// The text cells of one result row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowCells {
    pub name: String,
    pub path: String,
    pub size: String,
    pub modified: String,
    /// The Source column's text.
    pub source: String,
}

/// The cells the table shows for a row.
pub fn row_cells(row: &Row) -> RowCells {
    RowCells {
        name: row.hit.name().to_string(),
        path: row.hit.published_path().to_string(),
        size: size_text(row.hit.display_size()),
        modified: modified_text(row.hit.mtime()),
        source: row.source_name.to_string(),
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

/// One line of the Sources sidebar: a group header or a Source row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarLine {
    /// A header names a group (local Databases or one Server); it has no checkbox.
    pub is_header: bool,
    /// The group name or the Source's Database name.
    pub text: String,
    /// The Source a row's checkbox toggles; `None` for headers.
    pub source: Option<SourceId>,
    pub checked: bool,
    /// Shows the unreachable icon.
    pub unreachable: bool,
    /// "synced 2 hours ago, updating 40%"; empty when neither applies.
    pub detail: String,
}

/// The sidebar's groups flattened into lines: a header per group, then its rows.
pub fn sidebar_lines(sidebar: &Sidebar) -> Vec<SidebarLine> {
    let mut lines = Vec::new();
    for group in &sidebar.groups {
        lines.push(SidebarLine {
            is_header: true,
            text: group.server.clone().unwrap_or_else(|| "Local".to_string()),
            source: None,
            checked: false,
            unreachable: false,
            detail: String::new(),
        });
        for row in &group.rows {
            let mut detail = Vec::new();
            if let Some(m) = &row.last_synced {
                detail.push(message_text(m));
            }
            if let Some(p) = row.update_progress {
                detail.push(format!("updating {p}%"));
            }
            lines.push(SidebarLine {
                is_header: false,
                text: row.display_name.clone(),
                source: Some(row.source.clone()),
                checked: row.checked,
                unreachable: row.health == SourceHealth::Unreachable,
                detail: detail.join(", "),
            });
        }
    }
    lines
}

fn arg_text(args: &[(&'static str, MessageArg)], name: &str) -> String {
    match args.iter().find(|(n, _)| *n == name) {
        Some((_, MessageArg::Number(n))) => n.to_string(),
        Some((_, MessageArg::Text(t))) => t.clone(),
        None => String::new(),
    }
}

/// English text of a model message.
// TODO(search-window/16 later pass): replace with the shared Fluent catalogs.
pub fn message_text(message: &Message) -> String {
    let count = arg_text(&message.args, "count");
    let sources = if count == "1" { "Source" } else { "Sources" };
    let age = arg_text(&message.args, "age");
    let unit = arg_text(&message.args, "age_unit");
    let unit = if age == "1" {
        unit.trim_end_matches('s')
    } else {
        &unit
    };
    match message.id {
        "warning-sources-unreachable" => format!("{count} {sources} unreachable"),
        "warning-sources-unreachable-synced" => {
            format!(
                "{count} {sources} unreachable \u{2014} showing Synced index from {age} {unit} ago"
            )
        }
        "sidebar-last-synced" => format!("synced {age} {unit} ago"),
        other => other.to_string(),
    }
}
