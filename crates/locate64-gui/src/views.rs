//! What the view switcher's views, the Preview pane, Saved searches, the
//! Start panel and the User menu show, as plain data for the window.

use crate::format::{SidebarLine, message_text, modified_text, sidebar_lines, source_line};
use crate::preview::{Body, MediaKind, Notice};
use crate::render::{HighlightRun, highlight_segments};
use locate64_core::EntryKind;
use locate64_core::content::{Pixels, decode_rgba, mime_for};
use locate64_core::search_window::{
    HitKey, MAX_PREVIEW_WIDTH, MAX_THUMBNAIL_SIZE, MIN_PREVIEW_WIDTH, MIN_THUMBNAIL_SIZE, Row,
    SavedSearch, SavedSearchKey, SavedSearchStore, SearchWindowEvent, Sidebar, SourceHealth,
    SourceId, StartPanel, ViewState,
};
use locate64_core::size_text;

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

/// What the Preview pane shows below the details line for a Hit's content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewContentCell {
    /// Text (a file's first part, an archive listing, or a notice); empty when none.
    pub text: String,
    /// A line under the text: the encoding, or how many entries were left out.
    pub note: String,
    /// The type lines of a PDF or media file (its size and date are in the details line).
    pub meta: Vec<String>,
    /// The thumbnail or image, decoded.
    pub image: Option<Pixels>,
    /// Offer the Open button.
    pub can_open: bool,
}

// TODO(fluent)
fn notice_text(notice: Notice) -> String {
    let plain: &str = match notice {
        Notice::Binary => "Binary file; no preview",
        Notice::NoContentPermission => "No `content` Permission on this Database",
        Notice::FileMissing => "This file no longer exists on disk; the Index is out of date",
        Notice::ArchiveEncrypted => "This archive is encrypted; no listing",
        Notice::ArchiveCorrupt => "This archive is corrupt; no listing",
        Notice::ArchiveUnsupported => "This archive format cannot be listed",
        Notice::ArchiveLimit => "This archive is too large to list",
        Notice::ImageUnreadable => "This image cannot be shown",
        Notice::Unavailable => "The preview is not available",
        Notice::RateLimited { seconds } => {
            return format!("Too many requests, try again in {seconds} s");
        }
        Notice::SignInAgain => "You are not signed in to this Server: sign in again.",
    };
    plain.to_string()
}

// TODO(fluent)
fn media_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Pdf => "PDF document",
        MediaKind::Audio => "Audio",
        MediaKind::Video => "Video",
    }
}

/// The content of the Preview pane for a file called `name` whose [`Body`]
/// is `body`. `can_open` says the Hit has a file on this machine to open.
// TODO(fluent)
pub fn preview_content(name: &str, body: &Body, can_open: bool) -> PreviewContentCell {
    let mut cell = PreviewContentCell::default();
    match body {
        Body::Text {
            text,
            encoding,
            truncated,
        } => {
            cell.text = text.clone();
            cell.note = if *truncated {
                format!("{encoding}{SEPARATOR}first part only")
            } else {
                encoding.clone()
            };
        }
        Body::Image(bytes) => match decode_rgba(bytes) {
            Some(pixels) => cell.image = Some(pixels),
            None => cell.text = notice_text(Notice::ImageUnreadable),
        },
        Body::Archive {
            entries,
            remaining,
            remaining_exact,
        } => {
            cell.text = entries
                .iter()
                .map(|e| {
                    let mut parts = vec![e.name.clone()];
                    if !e.is_dir {
                        parts.push(size_text(Some(e.size)));
                    }
                    if let Some(t) = e.mtime {
                        parts.push(modified_text(t));
                    }
                    parts.join(SEPARATOR)
                })
                .collect::<Vec<_>>()
                .join("\n");
            cell.note = match (*remaining, *remaining_exact) {
                (0, true) => String::new(),
                (n, true) => format!("{n} more entries"),
                (n, false) => format!("at least {n} more entries"),
            };
        }
        Body::Media { kind, thumbnail } => {
            cell.image = thumbnail.as_deref().and_then(decode_rgba);
            cell.can_open = can_open;
            cell.meta.push(media_label(*kind).to_string());
            cell.meta.extend(mime_for(name, &[]).map(str::to_string));
        }
        Body::Notice(notice) => cell.text = notice_text(*notice),
        Body::None => {}
    }
    cell
}

/// Width of a tile beyond the thumbnail itself (gap between tiles), pixels.
/// This is the `Spacing.m` token of `ui/pal.slint`, which the tile rows in
/// `ui/main.slint` use for their gap, left padding and (halved) top and
/// bottom padding; keep them in step.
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

/// The tiles (indexes into the Hits) of the grid rows a viewport shows:
/// `offset` is how far the grid is scrolled and `viewport` its visible height,
/// both in px; a row shows while any part of it does.
pub fn visible_tiles(
    offset: f32,
    viewport: f32,
    size: u32,
    columns: usize,
    total: usize,
) -> std::ops::Range<usize> {
    if viewport <= 0.0 || total == 0 {
        return 0..0;
    }
    let row_height = tile_row_height(size);
    let first = (offset.max(0.0) / row_height).floor() as usize;
    let end = ((offset.max(0.0) + viewport) / row_height).ceil() as usize;
    let columns = columns.max(1);
    let start = (first * columns).min(total);
    start..(end * columns).clamp(start, total)
}

/// How many tiles fit side by side in `available_px`; at least one.
pub fn tile_columns(available_px: f32, size: u32) -> usize {
    ((available_px / tile_cell_width(size)).floor() as usize).max(1)
}

/// The Thumbnails grid in `available_px`: how many tiles a row holds and how big they are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileGrid {
    pub columns: usize,
    /// The thumbnail's side, pixels.
    pub size: u32,
}

/// The grid for the slider's `kept` size: the kept size picks how many tiles a row holds, and they
/// then grow to fill it, so no room is left unused at the right of every row (a size between two
/// that change the count would only leave such room). Before the grid has a width, the kept size.
pub fn tile_grid(available_px: f32, kept: u32) -> TileGrid {
    let columns = tile_columns(available_px, kept);
    if available_px <= 0.0 {
        return TileGrid {
            columns,
            size: kept,
        };
    }
    let cell = (available_px / columns as f32).floor();
    TileGrid {
        columns,
        size: ((cell - TILE_GAP_PX) as u32).max(1),
    }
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
    /// The Hit has a Web link: the tile shows the globe.
    pub has_web_link: bool,
}

/// The tile for `row`; `focused` is the keyboard cursor Hit.
pub fn tile_cell(row: &Row, focused: Option<&HitKey>) -> TileCell {
    TileCell {
        name_segments: highlight_segments(row.hit.name(), row.hit.name_match_ranges()),
        folder: row.hit.kind() == EntryKind::Dir,
        has_web_link: row.has_web_link,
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
pub fn start_cells(panel: &StartPanel, sidebar: &Sidebar) -> StartCells {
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
        sources: panel
            .sources
            .iter()
            .map(source_line)
            // a Server that does not answer and has no Sources has no row
            .chain(
                sidebar_lines(sidebar)
                    .into_iter()
                    .filter(|l| l.is_header && !l.detail.is_empty()),
            )
            .collect(),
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

/// What choosing "Stop" does, in either window: `T` names the Update and
/// `E` is the model event that stops it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopStep<T, E> {
    /// Stop now: the Update is queued or young.
    Now(E),
    /// Ask first (the Update ran for over a minute); the stop event follows
    /// if the user confirms.
    Confirm { target: T, name: String },
    /// There is nothing to stop.
    Nothing,
}

/// The one rule of Stop: absent without `can_stop`, asked first when the
/// model says the Update ran long, else at once.
pub fn stop_decision<T, E>(
    can_stop: bool,
    needs_confirmation: bool,
    target: T,
    name: &str,
    stop: E,
) -> StopStep<T, E> {
    if !can_stop {
        StopStep::Nothing
    } else if needs_confirmation {
        StopStep::Confirm {
            target,
            name: name.to_string(),
        }
    } else {
        StopStep::Now(stop)
    }
}

/// `stop` for an answered confirmation, only while the Update is still the
/// long one that was asked about (`stop_decision` still says Confirm): a
/// dialog that outlives its Update must never stop a newer one.
pub fn confirmed_stop_if<E>(can_stop: bool, needs_confirmation: bool, stop: E) -> Option<E> {
    matches!(
        stop_decision(can_stop, needs_confirmation, (), "", ()),
        StopStep::Confirm { .. }
    )
    .then_some(stop)
}

/// `events` without the "reachable" ones for Sources already shown as
/// reachable: those change nothing, but sending them would render the window
/// again. A Source not shown yet keeps its event.
pub fn needed_health_events(
    events: Vec<SearchWindowEvent>,
    lines: &[SidebarLine],
) -> Vec<SearchWindowEvent> {
    events
        .into_iter()
        .filter(|event| {
            let SearchWindowEvent::SourceHealthChanged {
                source,
                health: SourceHealth::Reachable,
            } = event
            else {
                return true;
            };
            lines
                .iter()
                .find(|l| l.source.as_ref() == Some(source))
                .is_none_or(|l| l.unreachable)
        })
        .collect()
}

/// The event for "Update now" on sidebar line `line`, if it offers it.
pub fn update_start_event(lines: &[SidebarLine], line: usize) -> Option<SearchWindowEvent> {
    let line = lines.get(line).filter(|l| l.can_start)?;
    Some(SearchWindowEvent::UpdateRequested {
        source: line.source.clone()?,
    })
}

/// The event for "Sync now" on sidebar line `line`, if it offers it.
pub fn sync_now_event(lines: &[SidebarLine], line: usize) -> Option<SearchWindowEvent> {
    let line = lines.get(line).filter(|l| l.can_sync_now)?;
    Some(SearchWindowEvent::SyncNowRequested {
        source: line.source.clone()?,
    })
}

/// The event for "Update all" on the local header, if it offers it.
pub fn update_all_event(lines: &[SidebarLine]) -> Option<SearchWindowEvent> {
    lines
        .iter()
        .any(|l| l.is_header && l.can_update_all)
        .then_some(SearchWindowEvent::UpdateAllRequested)
}

/// What "Stop" on sidebar line `line` does.
pub fn update_stop_step(
    lines: &[SidebarLine],
    line: usize,
) -> StopStep<SourceId, SearchWindowEvent> {
    let Some((l, source)) = lines.get(line).and_then(|l| Some((l, l.source.clone()?))) else {
        return StopStep::Nothing;
    };
    stop_decision(
        l.can_stop,
        l.stop_needs_confirmation,
        source.clone(),
        &l.text,
        SearchWindowEvent::UpdateStopRequested { source },
    )
}

/// The stop event for an answered confirmation of `source`'s Update.
pub fn confirmed_stop_event(lines: &[SidebarLine], source: &SourceId) -> Option<SearchWindowEvent> {
    let l = lines.iter().find(|l| l.source.as_ref() == Some(source))?;
    confirmed_stop_if(
        l.can_stop,
        l.stop_needs_confirmation,
        SearchWindowEvent::UpdateStopRequested {
            source: source.clone(),
        },
    )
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

/// The size to apply while the thumbnail slider is dragged to `value` in a grid `available_px` wide
/// that shows `columns` tiles a row: only one that changes that count. The tiles fill the row, so
/// any other size looks the same, and every applied size is stored.
pub fn thumbnail_drag_size(available_px: f32, columns: usize, value: f32) -> Option<u32> {
    let size = thumbnail_size_px(value);
    (tile_columns(available_px, size) != columns).then_some(size)
}
