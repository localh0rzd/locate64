//! Maps the search-window `ViewState` onto the Slint window's properties, and
//! remembers what was shown so that input forwarded by position or name maps
//! back to model identifiers. No decisions are made here.

use crate::{
    ActionData, CheatData, ChipData, ChipKind, ColumnWidthsData, FocusArea, HeaderData, MainWindow,
    RowData, SavedLineData, SegmentData, SidebarLineData, SortMark, TileData, TileRowData,
    ViewKind,
};
use locate64_core::EntryKind;
use locate64_core::search_window::{
    Action, Column, DEFAULT_THUMBNAIL_SIZE, Focus, HitKey, MAX_PREVIEW_WIDTH, MAX_THUMBNAIL_SIZE,
    MIN_PREVIEW_WIDTH, MIN_THUMBNAIL_SIZE, Row, SavedSearchKey, SavedSearchStore, SourceId,
    ViewMode, ViewState,
};
use locate64_gui::desktop::NativePlatform;
use locate64_gui::format::{
    SidebarLine, empty_state_text, message_text, notice_text, sidebar_lines,
};
use locate64_gui::icons::{IconImage, IconRequest, IconService, ROW_ICON_SIZE, icon_size_for};
use locate64_gui::input::{KeyContext, history_height};
use locate64_gui::render::{
    self, ChipCell, HighlightRun, QueryFieldUpdate, action_cells, addable_columns, chip_cells,
    has_sort_reset, header_cells, new_above_text, row_view, status_line,
};
use locate64_gui::row_window::RowWindow;
use locate64_gui::rows::strings;
use locate64_gui::tile_thumbs::{Answer, TileKey, TileResult, TileStore};
use locate64_gui::views::{
    PreviewContentCell, PreviewKind, SavedLine, TileGrid, preview_cell, save_target_labels,
    saved_keys, saved_lines, start_cells, tile_cell, tile_grid, tile_row_height,
};
use slint::ComponentHandle as _;
use slint::Model as _;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// What the window's list shows: the rows around the scroll position that the model sent. Rows
/// are built on demand from them, so the table is virtualised by the ListView: only visible rows
/// become widgets or `RowData`. A row outside them (the scrollbar jumped) is asked of the model
/// at once; the window the next event brings holds it.
struct RowsModel {
    notify: slint::ModelNotify,
    state: RefCell<RowsState>,
    /// A refresh of rows that could not be asked for is waiting.
    refresh_waits: Cell<bool>,
}

struct RowsState {
    rows: Rc<RowWindow>,
    columns: Vec<Column>,
    /// The keyboard cursor row.
    focused: Option<HitKey>,
}

/// The whole text of `runs`, for the elided label shown when they do not fit.
fn plain(runs: &[HighlightRun]) -> slint::SharedString {
    runs.iter()
        .map(|r| r.text.as_str())
        .collect::<String>()
        .into()
}

fn runs(runs: Vec<HighlightRun>) -> slint::ModelRc<SegmentData> {
    let data: Vec<SegmentData> = runs
        .into_iter()
        .map(|s| SegmentData {
            text: s.text.into(),
            highlighted: s.highlighted,
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(data))
}

impl RowsModel {
    fn new(rows: Rc<RowWindow>, columns: Vec<Column>, focused: Option<HitKey>) -> RowsModel {
        RowsModel {
            notify: slint::ModelNotify::default(),
            state: RefCell::new(RowsState {
                rows,
                columns,
                focused,
            }),
            refresh_waits: Cell::new(false),
        }
    }

    /// The model now holds `rows`: Slint is told what is different, not that everything is.
    /// `true` when anything shown changed.
    fn update(&self, rows: Rc<RowWindow>, columns: Vec<Column>, focused: Option<HitKey>) -> bool {
        let old = self.state.replace(RowsState {
            rows: rows.clone(),
            columns: columns.clone(),
            focused: focused.clone(),
        });
        if old.columns != columns {
            self.notify.reset();
            return true;
        }
        let changes = old
            .rows
            .changes(&rows, old.focused.as_ref(), focused.as_ref());
        changes.notify(&self.notify, old.rows.held().end >= old.rows.total())
    }

    /// The rows held read their icons again.
    fn refresh(&self) {
        for at in self.state.borrow().rows.held() {
            self.notify.row_changed(at);
        }
    }

    /// A row the model could not be asked for shows blank until now.
    fn refresh_later(&self) {
        if !self.refresh_waits.replace(true) {
            locate64_gui::input::defer_to_next_turn(|| {
                ROWS_MODEL.with(|m| {
                    if let Some(m) = m.borrow().as_ref() {
                        m.refresh_waits.set(false);
                        m.notify.reset();
                    }
                })
            });
        }
    }
}

/// What asking for a row came to.
pub enum Fetched<'a> {
    Held(&'a Row),
    Asked(Box<Row>),
    /// There is no such row.
    Missing,
    /// The model is in the middle of something and cannot be asked now.
    Busy,
}

/// Row `at` of the list: the held one, or the model's.
fn row_at(rows: &RowWindow, at: usize) -> Fetched<'_> {
    match rows.get(at) {
        Some(row) => Fetched::Held(row),
        None => crate::fetch_row(at),
    }
}

impl slint::Model for RowsModel {
    type Data = RowData;

    fn row_count(&self) -> usize {
        self.state.borrow().rows.total()
    }

    fn row_data(&self, i: usize) -> Option<RowData> {
        let state = self.state.borrow();
        match row_at(&state.rows, i) {
            Fetched::Held(row) => Some(row_data_of(row, &state)),
            Fetched::Asked(row) => Some(row_data_of(&row, &state)),
            Fetched::Missing => None,
            Fetched::Busy => {
                self.refresh_later();
                Some(RowData::default())
            }
        }
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }

    /// `set_rows` finds the model on show by this. Slint's default is `&()`: every render would
    /// then set a new model, making every row anew, also between the clicks of a double-click.
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn row_data_of(row: &Row, state: &RowsState) -> RowData {
    let focused = state.focused.as_ref() == Some(&row.key());
    let view = row_view(row, &state.columns);
    let icon = row_icon(row, ROW_ICON_SIZE);
    let extras: Vec<slint::SharedString> = view.extras.into_iter().map(Into::into).collect();
    RowData {
        name: plain(&view.name_segments),
        path: plain(&view.path_segments),
        name_segments: runs(view.name_segments),
        path_segments: runs(view.path_segments),
        size: view.cells.size.into(),
        modified: view.cells.modified.into(),
        source: view.cells.source.into(),
        extras: slint::ModelRc::new(slint::VecModel::from(extras)),
        path_tooltip: view.path_tooltip.into(),
        size_tooltip: view.size_tooltip.into(),
        size_label: view.size_label.into(),
        folded_name: view.folded_name.unwrap_or_default().into(),
        has_web_link: view.has_web_link,
        selected: view.selected,
        focused,
        source_id: view.source_id.into(),
        published_path: view.published_path.into(),
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        folder: row.hit.kind() == EntryKind::Dir,
    }
}

/// The Thumbnails view: the Hits cut into grid rows of `columns` tiles.
struct TilesModel {
    notify: slint::ModelNotify,
    /// The size the tile icons are looked up at.
    icon_size: u32,
    columns: usize,
    state: RefCell<TilesState>,
    refresh_waits: Cell<bool>,
    /// Each grid row's tiles, changed in place: a new list would make the row's tiles anew
    /// between the two clicks of a double-click, which then never arrives.
    tiles: locate64_gui::rows::NestedModels<TileData>,
}

struct TilesState {
    rows: Rc<RowWindow>,
    focused: Option<HitKey>,
}

impl TilesModel {
    /// The tile of `key` has a new thumbnail: its grid row redraws.
    fn tile_changed(&self, key: &TileKey) {
        let at = self.state.borrow().rows.position_of(|row| key.matches(row));
        if let Some(at) = at {
            self.notify.row_changed(at / self.columns.max(1));
        }
    }

    /// The model now holds `rows`: Slint is told which grid rows are different.
    /// `true` when anything shown changed.
    fn update(&self, rows: Rc<RowWindow>, focused: Option<HitKey>) -> bool {
        let old = self.state.replace(TilesState {
            rows: rows.clone(),
            focused: focused.clone(),
        });
        let changes = old
            .rows
            .changes(&rows, old.focused.as_ref(), focused.as_ref())
            .in_grid_rows(self.columns, old.rows.total(), rows.total());
        changes.notify(&self.notify, old.rows.held().end >= old.rows.total())
    }

    /// The grid rows held read their icons again.
    fn refresh(&self) {
        let held = self.state.borrow().rows.held();
        let columns = self.columns.max(1);
        if held.is_empty() {
            return;
        }
        for at in held.start / columns..=(held.end - 1) / columns {
            self.notify.row_changed(at);
        }
    }

    fn refresh_later(&self) {
        if !self.refresh_waits.replace(true) {
            locate64_gui::input::defer_to_next_turn(|| {
                TILES_MODEL.with(|m| {
                    if let Some(m) = m.borrow().as_ref() {
                        m.refresh_waits.set(false);
                        m.notify.reset();
                    }
                })
            });
        }
    }
}

impl slint::Model for TilesModel {
    type Data = TileRowData;

    fn row_count(&self) -> usize {
        self.state
            .borrow()
            .rows
            .total()
            .div_ceil(self.columns.max(1))
    }

    fn row_data(&self, i: usize) -> Option<TileRowData> {
        let columns = self.columns.max(1);
        let state = self.state.borrow();
        let total = state.rows.total();
        if i * columns >= total {
            return None;
        }
        let tiles: Vec<TileData> = (i * columns..((i + 1) * columns).min(total))
            .map(|at| {
                let fetched = row_at(&state.rows, at);
                let row = match &fetched {
                    Fetched::Held(row) => *row,
                    Fetched::Asked(row) => &**row,
                    Fetched::Missing => return TileData::default(),
                    Fetched::Busy => {
                        self.refresh_later();
                        return TileData::default();
                    }
                };
                let tile = tile_cell(row, state.focused.as_ref());
                let icon = row_icon(row, self.icon_size);
                let thumb = tile_thumb(&TileKey::of(row));
                TileData {
                    has_thumb: thumb.is_some(),
                    thumb: thumb.unwrap_or_default(),
                    has_icon: icon.is_some(),
                    icon: icon.unwrap_or_default(),
                    name: plain(&tile.name_segments),
                    name_segments: runs(tile.name_segments),
                    folder: tile.folder,
                    selected: tile.selected,
                    focused: tile.focused,
                    source_id: tile.source_id.into(),
                    published_path: tile.published_path.into(),
                    folded_name: tile.folded_name.into(),
                    has_web_link: tile.has_web_link,
                }
            })
            .collect();
        Some(TileRowData {
            tiles: self.tiles.model(i, tiles),
        })
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }

    /// `set_tiles` finds the model on show by this, as `set_rows` does for `RowsModel`.
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// The OS file-type icons of the window: the lookups and which Sources are
/// local (only their Hits get per-file icons).
pub struct IconView {
    service: IconService,
    local_sources: RefCell<HashSet<SourceId>>,
    /// The Slint images made of the icons so far, by icon (the `Arc` is kept
    /// so that its address stays unique).
    images: RefCell<HashMap<*const IconImage, (Arc<IconImage>, slint::Image)>>,
}

thread_local! {
    static ICONS: RefCell<Option<Rc<IconView>>> = const { RefCell::new(None) };
    /// The models on show, to tell them that icons arrived. `render` and
    /// `set_tiles` are the only writers.
    static ROWS_MODEL: RefCell<Option<Rc<RowsModel>>> = const { RefCell::new(None) };
    static TILES_MODEL: RefCell<Option<Rc<TilesModel>>> = const { RefCell::new(None) };
}

/// Starts the OS icon lookups. `local_sources` are the ids of the local
/// Databases. `wake` is called from the lookup thread whenever an icon
/// arrived; it must get [`refresh_icons`] called on the UI thread. UI thread.
pub fn install_icons(local_sources: Vec<SourceId>, wake: impl Fn() + Send + Sync + 'static) {
    let view = IconView {
        service: IconService::new(NativePlatform::default, wake),
        local_sources: RefCell::new(local_sources.into_iter().collect()),
        images: RefCell::default(),
    };
    ICONS.with(|i| *i.borrow_mut() = Some(Rc::new(view)));
}

/// The local Databases are now `local_sources` (Settings or a config edit
/// added or removed some). UI thread.
pub fn set_local_sources(local_sources: Vec<SourceId>) {
    if let Some(view) = ICONS.with(|i| i.borrow().clone()) {
        *view.local_sources.borrow_mut() = local_sources.into_iter().collect();
    }
}

/// The most bytes of thumbnail pixels the tiles keep.
const TILE_THUMBS_BYTES: u64 = 64 << 20;
/// The most answers (images and refusals) the tiles keep.
const TILE_THUMBS_KEPT: usize = 4096;

thread_local! {
    static TILE_THUMBS: RefCell<TileStore<slint::Image>> =
        RefCell::new(TileStore::new(TILE_THUMBS_BYTES, TILE_THUMBS_KEPT));
}

fn tile_thumb(key: &TileKey) -> Option<slint::Image> {
    TILE_THUMBS.with(|t| t.borrow_mut().get(key).cloned())
}

/// Whether the tile of `key` has its answer already. UI thread.
pub fn tile_thumb_known(key: &TileKey) -> bool {
    TILE_THUMBS.with(|t| t.borrow().contains(key))
}

/// The size the tile thumbnails are wanted at. UI thread.
pub fn tile_thumbs_bucket() -> u32 {
    TILE_THUMBS.with(|t| t.borrow().bucket())
}

/// A thumbnail answer arrived: the tile of its Hit shows the image, or keeps
/// its icon for `None`. An answer made for another size is dropped. UI thread.
pub fn store_tile_thumb(result: TileResult) {
    let TileResult {
        key,
        bucket,
        answer,
    } = result;
    let (image, cost) = match answer {
        // not a final answer: nothing is kept, the tile is asked for again
        Answer::Unreachable => return,
        Answer::NoThumbnail => (None, 0),
        Answer::Image(p) => (
            Some(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
                slint::Rgba8Pixel,
            >::clone_from_slice(
                &p.rgba, p.width, p.height
            ))),
            u64::from(p.width) * u64::from(p.height) * 4,
        ),
    };
    let arrived = image.is_some();
    let kept = TILE_THUMBS.with(|t| t.borrow_mut().insert(key.clone(), bucket, image, cost));
    if kept && arrived {
        TILES_MODEL.with(|m| {
            if let Some(m) = m.borrow().as_ref() {
                m.tile_changed(&key);
            }
        });
    }
}

/// The shown rows and tiles read their icons again. UI thread.
pub fn refresh_icons() {
    ROWS_MODEL.with(|m| {
        if let Some(m) = m.borrow().as_ref() {
            m.refresh();
        }
    });
    TILES_MODEL.with(|m| {
        if let Some(m) = m.borrow().as_ref() {
            m.refresh();
        }
    });
}

/// The OS colour scheme changed: icons are looked up again for it. UI thread.
pub fn icons_scheme_changed(dark: bool) {
    ICONS.with(|i| {
        if let Some(view) = i.borrow().as_ref() {
            view.service.set_dark(dark);
            view.images.borrow_mut().clear();
        }
    });
    refresh_icons();
}

/// The OS icon of `row`, when it is ready.
fn row_icon(row: &Row, size: u32) -> Option<slint::Image> {
    let view = ICONS.with(|i| i.borrow().clone())?;
    let name = row.hit.name();
    let is_dir = row.hit.kind() == EntryKind::Dir;
    let request = if view.local_sources.borrow().contains(&row.source) {
        IconRequest::local(name, is_dir, PathBuf::from(&row.path), row.hit.mtime())
    } else {
        IconRequest::server(name, is_dir)
    };
    let icon = view.service.lookup(&request, size)?;
    let mut images = view.images.borrow_mut();
    // A scheme change or a long session may leave many; start over.
    if images.len() > 2048 {
        images.clear();
    }
    let (_, image) = images.entry(Arc::as_ptr(&icon)).or_insert_with(|| {
        let image = slint::Image::from_rgba8(
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &icon.rgba,
                icon.width,
                icon.height,
            ),
        );
        (icon.clone(), image)
    });
    Some(image.clone())
}

/// What the last render showed.
#[derive(Clone, Default)]
pub struct Shown {
    /// The Hits held (set by the app after a render hands them back).
    pub rows: Rc<RowWindow>,
    /// The sidebar's lines, by position.
    pub sidebar: Vec<SidebarLine>,
    /// The Saved searches of the sidebar, by position.
    pub saved: Vec<SavedSearchKey>,
    /// The Saved searches of the Start panel, by position.
    pub start_saved: Vec<SavedSearchKey>,
    /// The Start panel's History, by position.
    pub start_history: Vec<String>,
    /// Where the save dialog's choices store, by position.
    pub save_targets: Vec<SavedSearchStore>,
    pub columns: Vec<Column>,
    pub addable: Vec<Column>,
    pub chips: Vec<ChipCell>,
    pub actions: Vec<Action>,
    pub context_actions: Vec<Action>,
    /// The keyboard cursor Hit.
    pub focused: Option<HitKey>,
    /// What key routing needs of the view.
    pub keys: KeyContext,
}

impl Shown {
    pub fn of(view: &ViewState) -> Shown {
        Shown {
            rows: Rc::default(),
            sidebar: sidebar_lines(&view.sidebar),
            saved: saved_keys(&view.sidebar.saved_searches),
            start_saved: view
                .start_panel
                .as_ref()
                .map(|p| saved_keys(&p.saved_searches))
                .unwrap_or_default(),
            start_history: view
                .start_panel
                .as_ref()
                .map(|p| p.history.clone())
                .unwrap_or_default(),
            save_targets: view.save_targets.clone(),
            columns: view.columns.clone(),
            addable: addable_columns(&view.columns),
            chips: chip_cells(&view.chips),
            actions: view.actions.iter().map(|a| a.action).collect(),
            context_actions: view.context_menu.iter().map(|a| a.action).collect(),
            focused: view.focused_hit.clone(),
            keys: KeyContext::of(view),
        }
    }

    /// The chip shown under `name`.
    pub fn chip(&self, name: &str) -> Option<&ChipCell> {
        self.chips.iter().find(|c| c.chip.as_str() == name)
    }
}

/// The window's focus area for the model's focus.
pub fn area_of(focus: Focus) -> FocusArea {
    match focus {
        Focus::Query => FocusArea::Query,
        Focus::Results => FocusArea::Results,
        Focus::Panel => FocusArea::Sidebar,
    }
}

/// The model's focus for the window's focus area.
pub fn focus_of(area: FocusArea) -> Focus {
    match area {
        FocusArea::Query => Focus::Query,
        FocusArea::Results => Focus::Results,
        FocusArea::Sidebar => Focus::Panel,
    }
}

/// The switcher button for the model's view mode.
pub fn kind_of(mode: ViewMode) -> ViewKind {
    match mode {
        ViewMode::Details => ViewKind::Details,
        ViewMode::List => ViewKind::List,
        ViewMode::Thumbnails => ViewKind::Thumbnails,
    }
}

/// The model's view mode for a switcher button.
pub fn mode_of(kind: ViewKind) -> ViewMode {
    match kind {
        ViewKind::Details => ViewMode::Details,
        ViewKind::List => ViewMode::List,
        ViewKind::Thumbnails => ViewMode::Thumbnails,
    }
}

/// The item at the Slint list position `i` of `list`.
pub fn at<T: Copy>(list: &[T], i: i32) -> Option<T> {
    usize::try_from(i).ok().and_then(|i| list.get(i)).copied()
}

/// The Hit identity of a clicked row.
pub fn hit_key(source: &str, path: &str) -> HitKey {
    HitKey::new(SourceId::new(source), path)
}

/// The cursor of the Query field as a byte offset.
pub fn cursor_byte(ui: &MainWindow) -> usize {
    usize::try_from(ui.get_query_cursor_byte()).unwrap_or(0)
}

fn action_data(
    current: &slint::ModelRc<ActionData>,
    items: Vec<render::ActionCell>,
) -> slint::ModelRc<ActionData> {
    let data: Vec<ActionData> = items
        .into_iter()
        .map(|a| ActionData {
            label: a.label.into(),
            enabled: a.enabled,
            tooltip: a.tooltip.into(),
        })
        .collect();
    locate64_gui::rows::sync_model(current, data)
}

/// The Saved searches list for `lines`, updated in place: a hovered row must outlive a render, or
/// its hover never ends and its hint sticks.
fn saved_data(
    current: &slint::ModelRc<SavedLineData>,
    lines: Vec<SavedLine>,
) -> slint::ModelRc<SavedLineData> {
    let data: Vec<SavedLineData> = lines
        .into_iter()
        .map(|l| SavedLineData {
            text: l.text.into(),
            tooltip: l.tooltip.into(),
            store: l.store.into(),
            active: l.active,
        })
        .collect();
    locate64_gui::rows::sync_model(current, data)
}

/// The window's Sources list for `lines`, updated in place: a popup in a row lives only as long as
/// the row, so the model must not be replaced by an equal one on every render. A popup acts by
/// its line's index, which stays right because a window's Sources are fixed for its life.
fn sidebar_data(
    current: &slint::ModelRc<SidebarLineData>,
    lines: Vec<SidebarLine>,
) -> slint::ModelRc<SidebarLineData> {
    let data: Vec<SidebarLineData> = lines
        .into_iter()
        .map(|l| SidebarLineData {
            is_header: l.is_header,
            is_server: l.server.is_some(),
            has_menu: !l.user_menu.is_empty(),
            menu_labels: strings(l.user_menu.iter().map(|e| e.label)),
            text: l.text.into(),
            source: l
                .source
                .map(|s| s.as_str().to_string())
                .unwrap_or_default()
                .into(),
            checked: l.checked,
            unreachable: l.unreachable,
            detail: l.detail.into(),
            has_row_menu: l.has_row_menu,
            has_update_items: l.has_update_items,
            can_sync_now: l.can_sync_now,
            can_start: l.can_start,
            can_stop: l.can_stop,
            has_update_all: l.has_update_all,
            can_update_all: l.can_update_all,
        })
        .collect();
    locate64_gui::rows::sync_model_keeping(current, data, |old, new| {
        new.menu_labels = locate64_gui::rows::same_strings(&old.menu_labels, &new.menu_labels);
    })
}

/// Shows the grid of the Thumbnails view for the window's current width. The grid's model stays
/// while the columns and the size do, and is told what changed, so that the scroll position stays.
pub fn set_tiles(ui: &MainWindow, rows: &Rc<RowWindow>, focused: Option<HitKey>, size: u32) {
    // The slider's size picks the columns; the tiles grow to fill the row.
    let TileGrid { columns, size } = tile_grid(ui.get_tiles_width(), size);
    // A new size makes the thumbnails again, at the bucket that holds the tile in physical pixels.
    TILE_THUMBS.with(|t| {
        t.borrow_mut()
            .set_bucket(locate64_core::thumbnail_bucket_for(
                (size as f32 * ui.window().scale_factor()).ceil() as u32,
            ))
    });
    ui.set_tile_columns(columns as i32);
    ui.set_tile_size(size as f32);
    ui.set_tile_row_height(tile_row_height(size));
    // Drawn at 0.6 of the tile.
    let icon_size = icon_size_for(size * 6 / 10);
    let shown = ui.get_tile_rows();
    let current = TILES_MODEL.with(|m| m.borrow().clone()).filter(|m| {
        m.columns == columns
            && m.icon_size == icon_size
            && rows.total() >= m.state.borrow().rows.total()
            && shown
                .as_any()
                .downcast_ref::<TilesModel>()
                .is_some_and(|s| std::ptr::eq(s, Rc::as_ptr(m)))
    });
    if let Some(model) = current {
        if model.update(rows.clone(), focused) {
            ui.set_row_hint(Default::default());
        }
        return;
    }
    let model = Rc::new(TilesModel {
        notify: slint::ModelNotify::default(),
        icon_size,
        columns,
        state: RefCell::new(TilesState {
            rows: rows.clone(),
            focused,
        }),
        refresh_waits: Cell::new(false),
        tiles: Default::default(),
    });
    TILES_MODEL.with(|m| *m.borrow_mut() = Some(model.clone()));
    ui.set_tile_rows(slint::ModelRc::from(model));
}

/// Shows the rows of the list: the list's model stays, and is told what changed. Fewer rows get a
/// new model, here and in `set_tiles`: a ListView scrolled past the end of a model that shrinks
/// draws the rows left too low (Slint 1.19 keeps the place of its old first row).
fn set_rows(ui: &MainWindow, rows: Rc<RowWindow>, columns: Vec<Column>, focused: Option<HitKey>) {
    let shown = ui.get_rows();
    let current = ROWS_MODEL.with(|m| m.borrow().clone()).filter(|m| {
        rows.total() >= m.state.borrow().rows.total()
            && shown
                .as_any()
                .downcast_ref::<RowsModel>()
                .is_some_and(|s| std::ptr::eq(s, Rc::as_ptr(m)))
    });
    if let Some(model) = current {
        if model.update(rows, columns, focused) {
            // the hint described a row that may be another one now
            ui.set_row_hint(Default::default());
        }
        return;
    }
    let model = Rc::new(RowsModel::new(rows, columns, focused));
    ROWS_MODEL.with(|m| *m.borrow_mut() = Some(model.clone()));
    ui.set_rows(slint::ModelRc::from(model));
}

/// `strings`, but in the window's current model when it has one: see `sidebar_data`.
fn synced_strings<S: Into<slint::SharedString>>(
    current: &slint::ModelRc<slint::SharedString>,
    items: impl IntoIterator<Item = S>,
) -> slint::ModelRc<slint::SharedString> {
    locate64_gui::rows::sync_model(current, items.into_iter().map(Into::into).collect())
}

/// Shows the content of the Preview pane's Hit: `None` clears it (the Hit
/// changed and the content is being loaded, or there is none).
pub fn show_preview_content(ui: &MainWindow, cell: Option<PreviewContentCell>) {
    let cell = cell.unwrap_or_default();
    ui.set_preview_text(cell.text.into());
    ui.set_preview_note(cell.note.into());
    ui.set_preview_meta(cell.meta.join("\n").into());
    ui.set_preview_can_open(cell.can_open);
    ui.set_preview_has_image(cell.image.is_some());
    ui.set_preview_image(cell.image.map_or_else(slint::Image::default, |p| {
        slint::Image::from_rgba8(
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &p.rgba, p.width, p.height,
            ),
        )
    }));
}

thread_local! {
    /// The Details columns of the view on show.
    static COLUMNS: RefCell<Vec<Column>> = const { RefCell::new(Vec::new()) };
    /// The widths the user dragged columns to.
    static DRAGGED: RefCell<render::DraggedWidths> = const { RefCell::new(render::DraggedWidths::new()) };
    /// The widths last given to the window.
    static LAST_WIDTHS: RefCell<Option<render::FittedWidths>> = const { RefCell::new(None) };
}

/// The extra (non-default) columns on show, the room for the columns and
/// whether Source shows.
fn width_inputs(ui: &MainWindow) -> (Vec<Column>, f32, bool) {
    let extras = COLUMNS.with(|c| {
        c.borrow()
            .iter()
            .copied()
            .filter(|c| !c.is_default())
            .collect()
    });
    (
        extras,
        ui.get_list_width() - render::LIST_GUTTER_PX,
        ui.get_show_source_column(),
    )
}

/// Gives the Details header and rows their column widths for the room the
/// list has now; does nothing when they did not change.
pub fn set_column_widths(ui: &MainWindow) {
    let (extras, available, show_source) = width_inputs(ui);
    let w = DRAGGED.with(|d| render::fitted_widths(available, show_source, &extras, &d.borrow()));
    if LAST_WIDTHS.with(|l| l.borrow().as_ref() == Some(&w)) {
        return;
    }
    ui.set_col_widths(ColumnWidthsData {
        name: w.name,
        path: w.path,
        size: w.size,
        modified: w.modified,
        source: w.source,
        extras: slint::ModelRc::new(slint::VecModel::from(w.extras.clone())),
    });
    LAST_WIDTHS.with(|l| *l.borrow_mut() = Some(w));
}

/// The column of Details header `index`; -1 is Source.
fn width_key(index: i32) -> Option<render::WidthKey> {
    if index == -1 {
        return Some(render::WidthKey::Source);
    }
    let index = usize::try_from(index).ok()?;
    COLUMNS
        .with(|c| c.borrow().get(index).copied())
        .map(render::WidthKey::Column)
}

/// The column of Details header `index` (-1: Source) was dragged to `width` pixels.
pub fn column_dragged(ui: &MainWindow, index: i32, width: f32) {
    let Some(key) = width_key(index) else { return };
    let (extras, available, show_source) = width_inputs(ui);
    DRAGGED.with(|d| {
        let mut d = d.borrow_mut();
        let width = render::dragged_width(available, show_source, &extras, &d, key, width);
        d.insert(key.as_str().to_owned(), width);
    });
    set_column_widths(ui);
}

/// The column of Details header `index` (-1: Source) goes back to its automatic width.
pub fn column_width_reset(ui: &MainWindow, index: i32) {
    let Some(key) = width_key(index) else { return };
    DRAGGED.with(|d| d.borrow_mut().remove(key.as_str()));
    set_column_widths(ui);
}

/// The widths the user dragged columns to.
pub fn dragged_widths() -> render::DraggedWidths {
    DRAGGED.with(|d| d.borrow().clone())
}

/// Starts from the widths remembered from an earlier run.
pub fn set_dragged_widths(widths: render::DraggedWidths) {
    DRAGGED.with(|d| *d.borrow_mut() = widths);
}

/// Shows `view`. `push` is the Query text and cursor to write into the field,
/// when the model changed them; `reset_chip_editing` closes the chip editor;
/// `history_highlight` is the History entry the arrow keys are on.
pub fn render(
    ui: &MainWindow,
    view: ViewState,
    shown: &Shown,
    push: Option<QueryFieldUpdate>,
    reset_chip_editing: bool,
    history_highlight: Option<usize>,
) {
    let message = empty_state_text(&view);
    ui.set_show_message(message.is_some());
    ui.set_message(message.unwrap_or_default().into());
    ui.set_show_source_column(view.show_source_column);
    COLUMNS.with(|c| c.borrow_mut().clone_from(&view.columns));
    ui.set_sidebar_collapsed(view.sidebar.collapsed);
    ui.set_sidebar(sidebar_data(&ui.get_sidebar(), shown.sidebar.clone()));
    ui.set_saved_lines(saved_data(
        &ui.get_saved_lines(),
        saved_lines(
            &view.sidebar.saved_searches,
            view.active_saved_search.as_ref(),
        ),
    ));
    ui.set_saved_notice(
        view.saved_search_notice
            .as_ref()
            .map(message_text)
            .unwrap_or_default()
            .into(),
    );
    ui.set_can_save(view.can_save);
    ui.set_save_targets(synced_strings(
        &ui.get_save_targets(),
        save_target_labels(&view.save_targets),
    ));
    match view
        .start_panel
        .as_ref()
        .map(|panel| start_cells(panel, &view.sidebar))
    {
        Some(cells) => {
            ui.set_show_start(true);
            ui.set_start_history(strings(cells.history));
            ui.set_start_saved(saved_data(&ui.get_start_saved(), cells.saved));
            ui.set_start_cheat(slint::ModelRc::new(slint::VecModel::from(
                cells
                    .cheat
                    .into_iter()
                    .map(|c| CheatData {
                        syntax: c.syntax.into(),
                        text: c.text.into(),
                    })
                    .collect::<Vec<_>>(),
            )));
            ui.set_start_sources(sidebar_data(&ui.get_start_sources(), cells.sources));
        }
        None => ui.set_show_start(false),
    }
    ui.set_preview_open(view.preview_open);
    ui.set_preview_width(view.preview_width as f32);
    ui.set_preview_min_width(MIN_PREVIEW_WIDTH as f32);
    ui.set_preview_max_width(MAX_PREVIEW_WIDTH as f32);
    match preview_cell(&view) {
        Some(cell) => {
            ui.set_preview_has_target(true);
            ui.set_preview_name(cell.name.into());
            ui.set_preview_path(cell.path.into());
            ui.set_preview_details(cell.details.into());
            // TODO(content-access/08): the thumbnail image itself.
            ui.set_preview_glyph(cell.glyph.into());
            let icon = view
                .preview_target
                .as_ref()
                .and_then(|row| row_icon(row, icon_size_for(64)));
            ui.set_preview_has_icon(icon.is_some());
            ui.set_preview_icon(icon.unwrap_or_default());
            ui.set_preview_folder(cell.kind == PreviewKind::Folder);
        }
        None => ui.set_preview_has_target(false),
    }
    ui.set_show_thumb_slider(view.thumbnail_size.is_some());
    ui.set_thumb_min(MIN_THUMBNAIL_SIZE as f32);
    ui.set_thumb_max(MAX_THUMBNAIL_SIZE as f32);
    let thumb = view.thumbnail_size.unwrap_or(DEFAULT_THUMBNAIL_SIZE);
    ui.set_thumb_size(thumb as f32);
    ui.set_warning(notice_text(&view).into());
    let headers: Vec<HeaderData> = header_cells(&view.columns, view.sort)
        .into_iter()
        .map(|h| HeaderData {
            label: h.label.into(),
            sortable: h.sortable,
            removable: h.removable,
            mark: match h.mark {
                render::SortMark::None => SortMark::None,
                render::SortMark::Ascending => SortMark::Ascending,
                render::SortMark::Descending => SortMark::Descending,
            },
        })
        .collect();
    ui.set_headers(slint::ModelRc::new(slint::VecModel::from(headers)));
    ui.set_ranked(!has_sort_reset(view.sort));
    ui.set_can_history(view.history_requestable);
    ui.set_addable_columns(synced_strings(
        &ui.get_addable_columns(),
        shown.addable.iter().copied().map(render::column_label),
    ));
    let chips: Vec<ChipData> = shown
        .chips
        .iter()
        .map(|c| ChipData {
            name: c.chip.as_str().into(),
            text: render::chip_label(&c.text).into(),
            value: c.value.clone().into(),
            kind: match c.kind {
                render::ChipKind::Unset => ChipKind::Unset,
                render::ChipKind::Set => ChipKind::Set,
                render::ChipKind::Custom => ChipKind::Custom,
            },
            toggle: c.toggle,
            placeholder: c.chip.example().into(),
        })
        .collect();
    // updated in place: a new model would rebuild the chips, and with them an open editor and its text
    ui.set_chips(locate64_gui::rows::sync_model(&ui.get_chips(), chips));
    if reset_chip_editing {
        ui.set_editing_chip("".into());
    }
    ui.set_filter_menu(synced_strings(
        &ui.get_filter_menu(),
        view.filter_menu.iter().map(|c| c.as_str()),
    ));
    ui.set_chip_notice(
        view.chip_notice
            .as_ref()
            .map(message_text)
            .unwrap_or_default()
            .into(),
    );
    ui.set_actions(action_data(&ui.get_actions(), action_cells(&view.actions)));
    ui.set_context_actions(action_data(
        &ui.get_context_actions(),
        action_cells(&view.context_menu),
    ));
    let status = status_line(&view);
    ui.set_status_summary(status.summary.into());
    ui.set_status_selection(status.selection.into());
    ui.set_query_error(status.error.into());
    ui.set_status_streaming(status.streaming.into());
    ui.set_new_above_text(new_above_text(view.new_above).into());
    ui.set_streaming(view.streaming.is_some());
    ui.set_searching(view.searching);
    ui.set_view_mode(kind_of(view.view_mode));
    ui.set_suggestions(strings(view.suggestions.iter().map(String::as_str)));
    ui.set_history_open(view.history.is_some());
    let history = shown.keys.history.as_deref().unwrap_or_default();
    ui.set_history_entries(strings(history.iter().map(String::as_str)));
    ui.set_history_height(history_height(history.len()));
    ui.set_history_highlight(history_highlight.map_or(-1, |i| i as i32));
    if let Some(update) = push {
        ui.set_query_text(update.text.into());
        ui.invoke_set_query_cursor(update.cursor_byte as i32);
    }
    let rows = shown.rows.clone();
    if view.view_mode == ViewMode::Thumbnails {
        set_tiles(ui, &rows, view.focused_hit.clone(), thumb);
    }
    set_rows(ui, rows, view.columns, view.focused_hit);
    set_column_widths(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use locate64_core::search_window::{Platform, SearchWindow, SearchWindowEvent as Ev, Source};
    use locate64_core::{Entry, Index, IndexBuilder, Query};
    use slint::platform::software_renderer::{MinimalSoftwareWindow, Rgb565Pixel};
    use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent};

    thread_local! {
        static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
        static NOW_MS: Cell<u64> = const { Cell::new(0) };
    }

    struct Headless;

    impl slint::platform::Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            let window = MinimalSoftwareWindow::new(Default::default());
            WINDOW.with(|w| *w.borrow_mut() = Some(window.clone()));
            Ok(window)
        }

        fn duration_since_start(&self) -> std::time::Duration {
            std::time::Duration::from_millis(NOW_MS.get())
        }
    }

    fn draw() -> Vec<Rgb565Pixel> {
        let window = WINDOW.with(|w| w.borrow().clone()).unwrap();
        window.request_redraw();
        let mut buf = vec![Rgb565Pixel(0); 1200 * 750];
        window.draw_if_needed(|r| {
            r.render(&mut buf, 1200);
        });
        buf
    }

    /// The Hits of a search for 60 images.
    fn hits() -> Vec<Row> {
        let mut builder = IndexBuilder::new();
        let entry = |path: String, kind| Entry {
            published_path: path,
            kind,
            size: 1,
            mtime: 1,
            btime: None,
            flags: Default::default(),
        };
        builder.add(entry("/d".into(), EntryKind::Dir));
        for i in 0..60 {
            builder.add(entry(format!("/d/img-{i:02}.jpg"), EntryKind::File));
        }
        let index = Index::load(builder.build().unwrap()).unwrap();
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged("img".into()));
        w.send(Ev::DebounceElapsed { generation: 1 });
        w.send(Ev::LocalHitsReceived {
            generation: 1,
            source: SourceId::new("home"),
            hits: index.search(&Query::parse("img").unwrap()),
            capped: false,
        });
        w.view().rows
    }

    /// What `render` does with the rows: the Hit at `selected` is selected and focused.
    fn show(ui: &MainWindow, view: ViewKind, hits: &[Row], selected: &str) {
        let mut hits = hits.to_vec();
        for row in &mut hits {
            row.selected = row.hit.published_path() == selected;
        }
        let focused = hits.iter().find(|r| r.selected).map(Row::key);
        let rows = Rc::new(RowWindow::new(0, hits.len(), hits));
        if view == ViewKind::Thumbnails {
            set_tiles(ui, &rows, focused.clone(), 160);
        }
        set_rows(ui, rows, vec![Column::Name, Column::Path], focused);
    }

    /// Double-clicks a Hit of `view`, the window shown again at every press as the host does:
    /// the Hits clicked and the Hits opened.
    fn double_click(view: ViewKind) -> (Vec<String>, Vec<String>) {
        let _ = slint::platform::set_platform(Box::new(Headless));
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(1200, 750));
        ui.show().unwrap();
        ui.set_show_start(false);
        ui.set_view_mode(view);
        let hits = Rc::new(hits());
        // The grid knows its width only once it was drawn.
        for _ in 0..2 {
            show(&ui, view, &hits, "");
            draw();
        }
        let clicked = Rc::new(RefCell::new(Vec::new()));
        let opened = Rc::new(RefCell::new(Vec::new()));
        {
            let (window, hits, clicked) = (ui.as_weak(), hits.clone(), clicked.clone());
            ui.on_row_clicked(move |_, path, _, _| {
                clicked.borrow_mut().push(path.to_string());
                show(&window.unwrap(), view, &hits, &path);
            });
            let opened = opened.clone();
            ui.on_row_double_clicked(move |_, path| opened.borrow_mut().push(path.to_string()));
        }
        let position = slint::LogicalPosition::new(500.0, 300.0);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        for _ in 0..2 {
            ui.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            draw();
            ui.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            draw();
            NOW_MS.set(NOW_MS.get() + 80);
            slint::platform::update_timers_and_animations();
        }
        (clicked.take(), opened.take())
    }

    #[track_caller]
    fn opens_on_double_click(view: ViewKind) {
        let (clicked, opened) = double_click(view);
        assert_eq!(clicked.len(), 2, "both presses are on a Hit: {clicked:?}");
        assert_eq!(opened, clicked[..1], "the double-click opens it");
    }

    /// A new search with fewer Hits than `view` was scrolled past draws as in a window that never
    /// showed the old ones.
    #[track_caller]
    fn fewer_hits_start_at_the_top(view: ViewKind) {
        let drawn = |scrolled: bool| {
            let _ = slint::platform::set_platform(Box::new(Headless));
            let ui = MainWindow::new().unwrap();
            ui.window().set_size(slint::PhysicalSize::new(1200, 750));
            ui.show().unwrap();
            ui.set_show_start(false);
            ui.set_view_mode(view);
            let scroll_to = |y: f32| {
                ui.set_list_content_y(y);
                ui.set_tiles_scroll_target(y);
                ui.set_tiles_scroll_gen(ui.get_tiles_scroll_gen() + 1);
                slint::platform::update_timers_and_animations();
            };
            let hits = hits();
            // The grid knows its width only once it was drawn.
            for _ in 0..2 {
                show(&ui, view, &hits, "");
                draw();
            }
            let top = draw();
            if scrolled {
                scroll_to(-600.0);
                assert!(draw() != top, "the view scrolls");
            }
            show(&ui, view, &hits[10..20], "");
            scroll_to(0.0);
            draw();
            draw()
        };
        assert!(drawn(true) == drawn(false), "the Hits are not at the top");
    }

    #[test]
    fn fewer_hits_start_at_the_top_of_thumbnails() {
        fewer_hits_start_at_the_top(ViewKind::Thumbnails);
    }

    #[test]
    fn fewer_hits_start_at_the_top_of_details() {
        fewer_hits_start_at_the_top(ViewKind::Details);
    }

    #[test]
    fn fewer_hits_start_at_the_top_of_the_list() {
        fewer_hits_start_at_the_top(ViewKind::List);
    }

    #[test]
    fn a_double_click_in_thumbnails_opens_the_hit() {
        opens_on_double_click(ViewKind::Thumbnails);
    }

    #[test]
    fn a_double_click_in_details_opens_the_hit() {
        opens_on_double_click(ViewKind::Details);
    }

    #[test]
    fn a_double_click_in_the_list_opens_the_hit() {
        opens_on_double_click(ViewKind::List);
    }
}
