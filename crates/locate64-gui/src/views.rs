//! What the view switcher's views, the Preview pane, Saved searches, the
//! Start panel and the User menu show, as plain data for the window.

use crate::format::{SidebarLine, message_text, modified_text, size_text, source_line};
use crate::render::{HighlightRun, highlight_segments};
use locate64_core::EntryKind;
use locate64_core::search_window::{
    HitKey, MAX_PREVIEW_WIDTH, MAX_THUMBNAIL_SIZE, MIN_PREVIEW_WIDTH, MIN_THUMBNAIL_SIZE, Row,
    SavedSearch, SavedSearchKey, SavedSearchStore, SearchWindowEvent, StartPanel, ViewState,
};

/// What kind of Entry the Preview pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    File,
    Folder,
    Link,
}

/// The Preview pane's content for the focused Hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewCell {
    pub kind: PreviewKind,
    /// A placeholder until the thumbnail image exists (content-access/08).
    pub glyph: &'static str,
    pub name: String,
    /// The path as the Path column shows it (remapped).
    pub path: String,
    /// "2.0 KiB · modified", or "Folder · N Entries · Folder size".
    pub details: String,
}

const SEPARATOR: &str = " \u{b7} ";

/// The text under a folder's name: "Folder · 1234 Entries · 3.0 MiB". Totals
/// the Index does not have are left out.
// TODO(fluent)
fn folder_details(entries: Option<u64>, size: Option<u64>) -> String {
    let mut parts = vec!["Folder".to_string()];
    if let Some(n) = entries {
        parts.push(format!("{n} {}", if n == 1 { "Entry" } else { "Entries" }));
    }
    if size.is_some() {
        parts.push(size_text(size));
    }
    parts.join(SEPARATOR)
}

/// The Preview pane's content; `None` while the pane is closed or no Hit is focused.
pub fn preview_cell(view: &ViewState) -> Option<PreviewCell> {
    let row = view.preview_target.as_ref()?;
    let hit = &row.hit;
    let modified = modified_text(hit.mtime());
    let (kind, glyph, details) = match hit.kind() {
        EntryKind::Dir => (
            PreviewKind::Folder,
            "DIR",
            folder_details(hit.entry_count(), hit.folder_size()),
        ),
        EntryKind::Link => (
            PreviewKind::Link,
            "LINK",
            format!("Link{SEPARATOR}{modified}"),
        ),
        EntryKind::File => (
            PreviewKind::File,
            "FILE",
            format!("{}{SEPARATOR}{modified}", size_text(hit.size())),
        ),
    };
    Some(PreviewCell {
        kind,
        glyph,
        name: hit.name().to_string(),
        path: row.path.clone(),
        details,
    })
}

/// Width of a tile beyond the thumbnail itself (gap between tiles), pixels.
const TILE_GAP_PX: f32 = 12.0;
/// Height of a tile's name label, pixels.
const TILE_LABEL_PX: f32 = 36.0;

/// Width of one grid cell for thumbnails of `size` pixels.
pub fn tile_cell_width(size: u32) -> f32 {
    size as f32 + TILE_GAP_PX
}

/// Height of one grid row for thumbnails of `size` pixels.
pub fn tile_row_height(size: u32) -> f32 {
    size as f32 + TILE_LABEL_PX + TILE_GAP_PX
}

/// How many tiles fit side by side in `available_px`; at least one.
pub fn tile_columns(available_px: f32, size: u32) -> usize {
    ((available_px / tile_cell_width(size)).floor() as usize).max(1)
}

/// One tile of the Thumbnails view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileCell {
    pub name_segments: Vec<HighlightRun>,
    pub folder: bool,
    pub selected: bool,
    pub focused: bool,
    /// The Hit identity the window sends back: the Source ...
    pub source_id: String,
    /// ... and the Published path.
    pub published_path: String,
    /// The name a Folded match was found under; empty when none (the tile
    /// shows ≈ then).
    pub folded_name: String,
}

/// The tile for `row`; `focused` is the keyboard cursor Hit.
pub fn tile_cell(row: &Row, focused: Option<&HitKey>) -> TileCell {
    TileCell {
        name_segments: highlight_segments(row.hit.name(), row.hit.name_match_ranges()),
        folder: row.hit.kind() == EntryKind::Dir,
        selected: row.selected,
        focused: focused == Some(&row.key()),
        source_id: row.source.as_str().to_string(),
        published_path: row.hit.published_path().to_string(),
        folded_name: row.hit.folded_name().unwrap_or_default().to_string(),
    }
}

/// One Saved search in the sidebar or Start panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedLine {
    pub text: String,
    /// Its Query, shown as a hint.
    pub tooltip: String,
    /// The Server it is stored on; empty for a local one.
    pub store: String,
    /// It is the one in use.
    pub active: bool,
}

/// The lines for `searches`; `active` is the one in use.
pub fn saved_lines(searches: &[SavedSearch], active: Option<&SavedSearchKey>) -> Vec<SavedLine> {
    searches
        .iter()
        .map(|s| SavedLine {
            text: s.name.clone(),
            tooltip: s.query.clone(),
            store: match &s.store {
                SavedSearchStore::Local => String::new(),
                SavedSearchStore::Account { server } => server.clone(),
            },
            active: active == Some(&s.key()),
        })
        .collect()
}

/// The keys of `searches`, in line order: what a click on line `i` sends.
pub fn saved_keys(searches: &[SavedSearch]) -> Vec<SavedSearchKey> {
    searches.iter().map(SavedSearch::key).collect()
}

/// The save dialog's choices of where to store.
// TODO(fluent)
pub fn save_target_labels(targets: &[SavedSearchStore]) -> Vec<String> {
    targets
        .iter()
        .map(|t| match t {
            SavedSearchStore::Local => "This computer".to_string(),
            SavedSearchStore::Account { server } => server.clone(),
        })
        .collect()
}

/// One line of the syntax cheat sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheatLine {
    pub syntax: String,
    pub text: String,
}

/// The Start panel's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartCells {
    pub history: Vec<String>,
    pub saved: Vec<SavedLine>,
    pub cheat: Vec<CheatLine>,
    pub sources: Vec<SidebarLine>,
}

/// The Start panel's content as lines.
pub fn start_cells(panel: &StartPanel) -> StartCells {
    StartCells {
        history: panel.history.clone(),
        saved: saved_lines(&panel.saved_searches, None),
        cheat: panel
            .cheat_sheet
            .iter()
            .map(|e| CheatLine {
                syntax: e.syntax.to_string(),
                text: message_text(&e.message),
            })
            .collect(),
        sources: panel.sources.iter().map(source_line).collect(),
    }
}

/// The event for choosing item `item` of the ⋯ menu on sidebar line `line`.
pub fn user_menu_event(
    lines: &[SidebarLine],
    line: usize,
    item: usize,
) -> Option<SearchWindowEvent> {
    let line = lines.get(line)?;
    Some(SearchWindowEvent::UserMenuItemChosen {
        item: line.user_menu.get(item)?.item,
        server: Some(line.server.clone()?),
    })
}

/// `value` as whole pixels within `min..=max`; NaN is `min`.
fn clamp_px(value: f32, min: u32, max: u32) -> u32 {
    if value.is_nan() {
        return min;
    }
    (value.round().max(0.0) as u32).clamp(min, max)
}

/// A dragged Preview pane width as whole pixels within the allowed range.
pub fn preview_width_px(width: f32) -> u32 {
    clamp_px(width, MIN_PREVIEW_WIDTH, MAX_PREVIEW_WIDTH)
}

/// A thumbnail slider value as whole pixels within the allowed range.
pub fn thumbnail_size_px(value: f32) -> u32 {
    clamp_px(value, MIN_THUMBNAIL_SIZE, MAX_THUMBNAIL_SIZE)
}
