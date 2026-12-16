//! What the search window draws, as plain data: highlight segments, header and
//! chip cells, action items and the status line. No window code, so it is
//! testable headless.

use crate::format::{RowCells, message_text, modified_text, row_cells};
use locate64_core::Hit;
use locate64_core::search_window::{
    Action, ActionItem, Chip, ChipState, ChipView, ClickModifier, Column, Mode, Row,
    SearchWindowEvent, ViewState,
};

use locate64_core::{Direction, Order};
use std::ops::Range;

/// A run of text, highlighted or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightRun {
    pub text: String,
    pub highlighted: bool,
}

/// Splits `text` into runs at the edges of `ranges` (byte ranges). Overlapping
/// ranges merge; ranges that do not slice `text` are ignored.
pub fn highlight_segments(text: &str, ranges: &[Range<usize>]) -> Vec<HighlightRun> {
    let mut valid: Vec<Range<usize>> = ranges
        .iter()
        .filter(|r| {
            r.start < r.end
                && r.end <= text.len()
                && text.is_char_boundary(r.start)
                && text.is_char_boundary(r.end)
        })
        .cloned()
        .collect();
    valid.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in valid {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    let mut segments = Vec::new();
    let mut at = 0;
    let mut push = |s: &str, highlighted: bool| {
        if !s.is_empty() {
            segments.push(HighlightRun {
                text: s.to_string(),
                highlighted,
            });
        }
    };
    for r in merged {
        push(&text[at..r.start], false);
        push(&text[r.start..r.end], true);
        at = r.end;
    }
    push(&text[at..], false);
    segments
}

/// The character offset of byte offset `byte` in `text` (clamped to the end).
pub fn byte_to_char(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(i, _)| *i < byte).count()
}

/// The byte offset of character offset `chars` in `text` (clamped to the end).
pub fn char_to_byte(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i)
}

/// The sort mark of a header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMark {
    None,
    Ascending,
    Descending,
}

/// One Details header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderCell {
    pub column: Column,
    pub label: &'static str,
    /// Clicking the header sorts by the column.
    pub sortable: bool,
    /// The column can be removed from Details.
    pub removable: bool,
    pub mark: SortMark,
}

/// The English name of a column.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn column_label(column: Column) -> &'static str {
    match column {
        Column::Name => "Name",
        Column::Path => "Path",
        Column::Size => "Size",
        Column::Modified => "Modified",
        Column::Created => "Created",
        Column::Ext => "Ext",
        Column::Type => "Type",
        Column::Flags => "Flags",
    }
}

/// The headers of `columns`, marking the one `sort` orders by.
pub fn header_cells(columns: &[Column], sort: Order) -> Vec<HeaderCell> {
    columns
        .iter()
        .map(|&column| {
            let mark = match (sort, column.sort_key()) {
                (Order::By(key, direction), Some(k)) if key == k => match direction {
                    Direction::Ascending => SortMark::Ascending,
                    Direction::Descending => SortMark::Descending,
                },
                _ => SortMark::None,
            };
            HeaderCell {
                column,
                label: column_label(column),
                sortable: column.sort_key().is_some(),
                removable: !column.is_default(),
                mark,
            }
        })
        .collect()
}

/// The widths of the Details columns, in pixels, shared by the header and
/// every row. `name` and `path` share what the fixed columns leave over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnWidths {
    pub name: f32,
    pub path: f32,
    pub size: f32,
    pub modified: f32,
    pub source: f32,
    /// One extra column (Created, Ext, Type, Flags).
    pub extra: f32,
}

/// Room at the right of the list for the scrollbar and the "+" column button.
pub const LIST_GUTTER_PX: f32 = 24.0;
const WIDTH_SIZE: f32 = 92.0;
const WIDTH_MODIFIED: f32 = 136.0;
const WIDTH_SOURCE: f32 = 160.0;
const WIDTH_EXTRA: f32 = 100.0;
const MIN_NAME: f32 = 80.0;
const MIN_PATH: f32 = 50.0;
const MIN_SOURCE: f32 = 60.0;
const NAME_COMFORT: f32 = 200.0;
const PATH_COMFORT: f32 = 100.0;
/// Name and Path room (with Source at full width) below which Source starts
/// to shrink, so that Name and Path keep their comfortable widths.
const SOURCE_SHRINK_BELOW: f32 = NAME_COMFORT + PATH_COMFORT;

/// The column widths for `available` pixels. The columns never sum past it:
/// Source shrinks first (to `MIN_SOURCE`) so Name keeps its room; when the
/// fixed columns and the minimum Name and Path still do not fit, every
/// column shrinks in proportion. Widths change continuously with `available`.
pub fn column_widths(available: f32, show_source: bool, extras: usize) -> ColumnWidths {
    let available = available.max(0.0);
    let fixed = WIDTH_SIZE + WIDTH_MODIFIED + WIDTH_EXTRA * extras as f32;
    let source = if show_source {
        let room_at_full = available - fixed - WIDTH_SOURCE;
        let shrink = (SOURCE_SHRINK_BELOW - room_at_full).clamp(0.0, WIDTH_SOURCE - MIN_SOURCE);
        WIDTH_SOURCE - shrink
    } else {
        0.0
    };
    let flex = available - fixed - source;
    if flex >= MIN_NAME + MIN_PATH {
        let name = (flex * 0.42).max(NAME_COMFORT.min(flex - MIN_PATH));
        return ColumnWidths {
            name,
            path: flex - name,
            size: WIDTH_SIZE,
            modified: WIDTH_MODIFIED,
            source,
            extra: WIDTH_EXTRA,
        };
    }
    let k = available / (fixed + source + MIN_NAME + MIN_PATH);
    ColumnWidths {
        name: MIN_NAME * k,
        path: MIN_PATH * k,
        size: WIDTH_SIZE * k,
        modified: WIDTH_MODIFIED * k,
        source: source * k,
        extra: WIDTH_EXTRA * k,
    }
}

/// A Details column whose width can be dragged: one of the view's columns, or
/// Source (which is not a `Column`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthKey {
    Column(Column),
    Source,
}

impl WidthKey {
    /// The name the dragged width is stored under.
    pub fn as_str(self) -> &'static str {
        match self {
            WidthKey::Column(Column::Name) => "name",
            WidthKey::Column(Column::Path) => "path",
            WidthKey::Column(Column::Size) => "size",
            WidthKey::Column(Column::Modified) => "modified",
            WidthKey::Column(Column::Created) => "created",
            WidthKey::Column(Column::Ext) => "ext",
            WidthKey::Column(Column::Type) => "type",
            WidthKey::Column(Column::Flags) => "flags",
            WidthKey::Source => "source",
        }
    }
}

/// The widths the user dragged columns to, by `WidthKey::as_str`; a column
/// missing here has its automatic width.
pub type DraggedWidths = std::collections::BTreeMap<String, f32>;

/// The narrowest a column can be dragged to (Name and Path keep their own minimums).
pub const MIN_DRAGGED: f32 = 40.0;

/// The Details column widths with dragged ones: one width per extra column.
#[derive(Clone, Debug, PartialEq)]
pub struct FittedWidths {
    pub name: f32,
    pub path: f32,
    pub size: f32,
    pub modified: f32,
    pub source: f32,
    /// The extra columns' widths, in the order of `extras`.
    pub extras: Vec<f32>,
}

impl FittedWidths {
    fn total(&self) -> f32 {
        self.name
            + self.path
            + self.size
            + self.modified
            + self.source
            + self.extras.iter().sum::<f32>()
    }
}

fn min_width(key: WidthKey) -> f32 {
    match key {
        WidthKey::Column(Column::Name) => MIN_NAME,
        WidthKey::Column(Column::Path) => MIN_PATH,
        _ => MIN_DRAGGED,
    }
}

/// The column widths for `available` pixels when the user dragged some of
/// them, as in a file manager: a dragged column keeps its width, the others
/// keep their automatic one, and Name and Path, unless dragged, share what is
/// left. With nothing dragged this is `column_widths`. When the columns do not
/// fit (the window shrank), every column shrinks in proportion.
pub fn fitted_widths(
    available: f32,
    show_source: bool,
    extras: &[Column],
    dragged: &DraggedWidths,
) -> FittedWidths {
    let available = available.max(0.0);
    let auto = column_widths(available, show_source, extras.len());
    let pick =
        |key: WidthKey, automatic: f32| dragged.get(key.as_str()).copied().unwrap_or(automatic);
    let source = if show_source {
        pick(WidthKey::Source, auto.source)
    } else {
        0.0
    };
    let mut w = FittedWidths {
        name: auto.name,
        path: auto.path,
        size: pick(WidthKey::Column(Column::Size), auto.size),
        modified: pick(WidthKey::Column(Column::Modified), auto.modified),
        source,
        extras: extras
            .iter()
            .map(|c| pick(WidthKey::Column(*c), auto.extra))
            .collect(),
    };
    let relevant = [
        WidthKey::Column(Column::Name),
        WidthKey::Column(Column::Path),
        WidthKey::Column(Column::Size),
        WidthKey::Column(Column::Modified),
    ]
    .into_iter()
    .chain(show_source.then_some(WidthKey::Source))
    .chain(extras.iter().map(|c| WidthKey::Column(*c)))
    .any(|k| dragged.contains_key(k.as_str()));
    if !relevant {
        return w;
    }
    let fixed = w.size + w.modified + w.source + w.extras.iter().sum::<f32>();
    let name_dragged = dragged
        .get(WidthKey::Column(Column::Name).as_str())
        .copied();
    let path_dragged = dragged
        .get(WidthKey::Column(Column::Path).as_str())
        .copied();
    let flex = available - fixed;
    (w.name, w.path) = match (name_dragged, path_dragged) {
        (None, None) if flex >= MIN_NAME + MIN_PATH => {
            let name = (flex * 0.42).max(NAME_COMFORT.min(flex - MIN_PATH));
            (name, flex - name)
        }
        (None, None) => (MIN_NAME, MIN_PATH),
        (Some(n), None) => (n, (flex - n).max(MIN_PATH)),
        (None, Some(p)) => ((flex - p).max(MIN_NAME), p),
        (Some(n), Some(p)) => (n, p),
    };
    let total = w.total();
    if total > available && total > 0.0 {
        let k = available / total;
        for x in [
            &mut w.name,
            &mut w.path,
            &mut w.size,
            &mut w.modified,
            &mut w.source,
        ] {
            *x *= k;
        }
        for x in &mut w.extras {
            *x *= k;
        }
    }
    w
}

/// The width a drag of `key` to `wanted` pixels gives it: at least its
/// minimum, and no wider than leaves the other columns their room (Name and
/// Path, unless dragged, their minimums).
pub fn dragged_width(
    available: f32,
    show_source: bool,
    extras: &[Column],
    dragged: &DraggedWidths,
    key: WidthKey,
    wanted: f32,
) -> f32 {
    let min = min_width(key);
    let auto = column_widths(available.max(0.0), show_source, extras.len());
    let other = |k: WidthKey, automatic: f32| -> f32 {
        if k == key {
            return 0.0;
        }
        match (k, dragged.get(k.as_str())) {
            (_, Some(w)) => *w,
            (WidthKey::Column(Column::Name | Column::Path), None) => min_width(k),
            (_, None) => automatic,
        }
    };
    let mut others = other(WidthKey::Column(Column::Name), 0.0)
        + other(WidthKey::Column(Column::Path), 0.0)
        + other(WidthKey::Column(Column::Size), auto.size)
        + other(WidthKey::Column(Column::Modified), auto.modified);
    if show_source {
        others += other(WidthKey::Source, auto.source);
    }
    for c in extras {
        others += other(WidthKey::Column(*c), auto.extra);
    }
    let max = (available - others).max(min);
    wanted.clamp(min, max)
}

/// The optional columns the picker can still add.
pub fn addable_columns(shown: &[Column]) -> Vec<Column> {
    [Column::Created, Column::Ext, Column::Type, Column::Flags]
        .into_iter()
        .filter(|c| !shown.contains(c))
        .collect()
}

/// How a chip looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipKind {
    Unset,
    Set,
    /// The Query holds a modifier the chip cannot represent; edit it there.
    Custom,
}

/// One chip of the chip row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipCell {
    pub chip: Chip,
    /// `type`, `size: >1mb`, `case`, `ext: custom`.
    pub text: String,
    /// The value to start editing from; empty unless set.
    pub value: String,
    pub kind: ChipKind,
    /// Clicking flips it; there is no value to type (`Case`, `Fold`).
    pub toggle: bool,
}

/// The chip row's cells.
pub fn chip_cells(chips: &[ChipView]) -> Vec<ChipCell> {
    chips
        .iter()
        .map(|view| {
            let name = view.chip.as_str();
            let (text, value, kind) = match &view.state {
                ChipState::Unset => (name.to_string(), String::new(), ChipKind::Unset),
                ChipState::Set(v) if v.is_empty() => {
                    (name.to_string(), String::new(), ChipKind::Set)
                }
                ChipState::Set(v) => (format!("{name}: {v}"), v.clone(), ChipKind::Set),
                ChipState::Custom => (format!("{name}: custom"), String::new(), ChipKind::Custom),
            };
            ChipCell {
                chip: view.chip,
                text,
                value,
                kind,
                toggle: matches!(view.chip, Chip::Case | Chip::Fold),
            }
        })
        .collect()
}

/// A chip's text as it is shown: capitalised (`type` becomes `Type`).
pub fn chip_label(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The chip whose modifier name is `name`.
pub fn chip_by_name(name: &str) -> Option<Chip> {
    Chip::ALL.into_iter().find(|c| c.as_str() == name)
}

/// Whether the "back to Ranked" control shows.
pub fn has_sort_reset(sort: Order) -> bool {
    sort != Order::Ranked
}

/// One result row, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    /// The text cells (the Path cell is the remapped path).
    pub cells: RowCells,
    /// The name with its match ranges highlighted.
    pub name_segments: Vec<HighlightRun>,
    /// The Path cell with its match ranges highlighted.
    pub path_segments: Vec<HighlightRun>,
    /// The Published path, shown as the Path cell's tooltip.
    pub path_tooltip: String,
    /// The Size cell's tooltip: "indexed size" for a folder, empty for a file.
    pub size_tooltip: String,
    /// The Size cell's accessible label: "Size: 3.0 MiB indexed size".
    pub size_label: String,
    /// The Folded name, when the Hit has one: a ≈ marker with this tooltip.
    pub folded_name: Option<String>,
    /// Texts of the optional columns, in the order of the shown columns.
    pub extras: Vec<String>,
    /// The Hit has a Web link: the globe marker.
    pub has_web_link: bool,
    pub selected: bool,
    /// The Hit identity (`HitKey`) the GUI sends back: the Source ...
    pub source_id: String,
    /// ... and the Published path.
    pub published_path: String,
}

fn extra_cell(hit: &Hit, column: Column) -> String {
    match column {
        Column::Created => hit.btime().map(modified_text).unwrap_or_default(),
        Column::Ext => hit.ext().unwrap_or_default().to_string(),
        // TODO(fluent): Type and Flags names.
        Column::Type => locate64_core::hit_type_text(hit).to_string(),
        Column::Flags => locate64_core::hit_flags_text(hit),
        Column::Name | Column::Path | Column::Size | Column::Modified => String::new(),
    }
}

/// What to draw for `row` under the shown `columns`.
pub fn row_view(row: &Row, columns: &[Column]) -> RowView {
    let cells = row_cells(row);
    // TODO(fluent): the "Size" label and the "indexed size" hint.
    // Only a Hit that carries a Folder size has the hint.
    let size_tooltip = if row.hit.folder_size().is_some() {
        "indexed size"
    } else {
        ""
    };
    let mut size_label = String::from("Size:");
    for part in [cells.size.as_str(), size_tooltip] {
        if !part.is_empty() {
            size_label.push(' ');
            size_label.push_str(part);
        }
    }
    RowView {
        cells,
        size_tooltip: size_tooltip.to_string(),
        size_label,
        name_segments: highlight_segments(row.hit.name(), row.hit.name_match_ranges()),
        path_segments: highlight_segments(&row.path, &row.path_ranges),
        path_tooltip: row.hit.published_path().to_string(),
        folded_name: row.hit.folded_name().map(str::to_string),
        extras: columns
            .iter()
            .filter(|c| !c.is_default())
            .map(|&c| extra_cell(&row.hit, c))
            .collect(),
        has_web_link: row.has_web_link,
        selected: row.selected,
        source_id: row.source.as_str().to_string(),
        published_path: row.hit.published_path().to_string(),
    }
}

/// The status bar's texts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusLine {
    /// "1,234 Hits" or "10k+ Hits - refine your Query"; "Ready" on the Start
    /// panel; empty while a result is pending.
    pub hits: String,
    /// "..." while the result is not complete (pending or capped), from `ViewState::complete`.
    pub marker: String,
    /// "12 ms", the search time; empty while no result is shown.
    pub elapsed: String,
    /// "3 selected (1.5 KiB)"; empty when nothing is selected.
    pub selection: String,
    /// The inline Query error; empty when the Query is well-formed.
    pub error: String,
    /// The Streaming progress text while a stream runs (the Cancel button
    /// shows with it); empty otherwise.
    pub streaming: String,
    /// `hits`, `marker` and `elapsed` joined with " · ", only the parts that
    /// exist; the marker is left out while `streaming` shows.
    pub summary: String,
}

/// The status bar for `view`.
pub fn status_line(view: &ViewState) -> StatusLine {
    let mut line = status_parts(view);
    let marker = if line.streaming.is_empty() {
        line.marker.as_str()
    } else {
        ""
    };
    line.summary = [line.hits.as_str(), marker, line.elapsed.as_str()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    line
}

fn status_parts(view: &ViewState) -> StatusLine {
    StatusLine {
        summary: String::new(),
        hits: match (&view.status, view.mode) {
            (Some(status), _) => message_text(status),
            // TODO(fluent)
            (None, Mode::StartPanel) => "Ready".to_string(),
            (None, Mode::Results) => String::new(),
        },
        // Only a search that is running or capped has a marker, not the Start panel.
        marker: if view.complete || view.mode != Mode::Results {
            String::new()
        } else {
            "\u{2026}".to_string()
        },
        elapsed: view
            .elapsed_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_default(),
        selection: view
            .selection_status
            .as_ref()
            .map(message_text)
            .unwrap_or_default(),
        error: view
            .query_error
            .as_ref()
            .map(message_text)
            .unwrap_or_default(),
        streaming: view
            .streaming
            .as_ref()
            .map(|s| message_text(&s.progress))
            .unwrap_or_default(),
    }
}

/// The "N new above" pill's text; empty while nothing arrived above.
// TODO(fluent)
pub fn new_above_text(count: u64) -> String {
    if count == 0 {
        String::new()
    } else {
        format!("\u{2191} {count} new above")
    }
}

/// One Action bar or context-menu item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionCell {
    pub action: Action,
    pub label: &'static str,
    pub enabled: bool,
    /// Why it is disabled; empty when enabled.
    pub tooltip: String,
}

/// The items to draw; empty while nothing is selected.
pub fn action_cells(items: &[ActionItem]) -> Vec<ActionCell> {
    items
        .iter()
        .map(|item| ActionCell {
            action: item.action,
            // TODO(fluent): label catalogs.
            label: match item.action {
                Action::Open => "Open",
                Action::OpenFolder => "Open folder",
                Action::CopyPath => "Copy path",
                // U+203A, not U+25B8: Segoe UI has no U+25B8, and the GUI's renderer
                // falls back to no other font
                Action::OpenWith => "Open with \u{203a}",
                Action::CopyAsFile => "Copy as file",
                Action::ExplorerMenu => "Explorer menu",
                Action::Download => "Download",
                Action::CopyLink => "Copy link",
                Action::OpenWebLink => "Open in browser",
                Action::CopyWebLink => "Copy web link",
                Action::OpenWebFolderLink => "Open web folder in browser",
                Action::CopyWebFolderLink => "Copy web folder link",
                Action::AddWebLink => "Add a web link for me\u{2026}",
            },
            enabled: item.enabled,
            tooltip: item
                .disabled_reason
                .as_ref()
                .map(message_text)
                .unwrap_or_default(),
        })
        .collect()
}

/// The event a click on a toggle chip (`Case`, `Fold`) sends: set when it
/// is not set, clear when it is.
pub fn chip_toggle_event(cell: &ChipCell) -> SearchWindowEvent {
    match cell.kind {
        ChipKind::Set => SearchWindowEvent::ChipCleared(cell.chip),
        ChipKind::Unset | ChipKind::Custom => SearchWindowEvent::ChipSet {
            chip: cell.chip,
            value: String::new(),
        },
    }
}

/// The click kind for the modifier keys held during a click. `command` is
/// Ctrl, or Cmd on macOS.
pub fn click_modifier(command: bool, shift: bool) -> ClickModifier {
    match (command, shift) {
        (_, true) => ClickModifier::Range,
        (true, false) => ClickModifier::Toggle,
        (false, false) => ClickModifier::Plain,
    }
}

/// What to put into the Query field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryFieldUpdate {
    pub text: String,
    /// The cursor as a byte offset (what Slint takes).
    pub cursor_byte: usize,
}

/// Remembers the (text, cursor) the model last had pushed into, or adopted
/// from, the Query field, so that the field is written only when the model
/// itself changed them. It never compares with the field: a queued result must
/// not undo what the user did to the field since.
#[derive(Default)]
pub struct QuerySync {
    last: Option<(String, usize)>,
}

impl QuerySync {
    /// The model now has `text` and `cursor` (characters): what to write into
    /// the field, if they differ from the last pair seen.
    pub fn push(&mut self, text: &str, cursor: usize) -> Option<QueryFieldUpdate> {
        if self
            .last
            .as_ref()
            .is_some_and(|(t, c)| t == text && *c == cursor)
        {
            return None;
        }
        self.adopt(text, cursor);
        Some(QueryFieldUpdate {
            text: text.to_string(),
            cursor_byte: char_to_byte(text, cursor),
        })
    }

    /// The field itself produced `text` and `cursor` (characters), which the
    /// model now has too: nothing to write back.
    pub fn adopt(&mut self, text: &str, cursor: usize) {
        self.last = Some((text.to_string(), cursor));
    }
}

/// The question of the "open many" confirmation.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn open_many_prompt(count: usize) -> String {
    format!("Open {count} items at once?")
}

/// The Open with ▸ list entry for a handler: its name, the default marked.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn handler_label(handler: &crate::desktop::Handler) -> String {
    if handler.is_default {
        format!("{} (default)", handler.name)
    } else {
        handler.name.clone()
    }
}

/// What the Open with ▸ window says when no application is registered.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn open_with_none_text() -> &'static str {
    "No applications are registered for these files."
}

/// The Open with ▸ window's button for the OS's application picker.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn open_with_other_text() -> &'static str {
    "Choose another app\u{2026}"
}

/// The Open with ▸ window's cancel button.
// TODO(search-window/16 later pass): Fluent catalogs.
pub fn open_with_cancel_text() -> &'static str {
    "Cancel"
}
