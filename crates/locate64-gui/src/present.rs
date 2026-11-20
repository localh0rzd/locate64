//! Maps the search-window `ViewState` onto the Slint window's properties, and
//! remembers what was shown so that input forwarded by position or name maps
//! back to model identifiers. No decisions are made here.

use crate::{
    ActionData, ChipData, ChipKind, HeaderData, MainWindow, RowData, SegmentData, SidebarLineData,
    SortMark,
};
use locate64_core::search_window::{Action, Column, HitKey, Row, SourceId, ViewState};
use locate64_gui::format::{empty_state_text, message_text, sidebar_lines};
use locate64_gui::render::{
    self, ChipCell, HighlightRun, QueryFieldUpdate, action_cells, addable_columns, chip_cells,
    first_selected_key, has_sort_reset, header_cells, row_view, status_line,
};
use std::rc::Rc;

/// Rows are built on demand from the model's Hits, so the table is virtualised
/// by the ListView: only visible rows become widgets or `RowData`.
struct RowsModel {
    rows: Vec<Row>,
    columns: Vec<Column>,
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

impl slint::Model for RowsModel {
    type Data = RowData;

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn row_data(&self, i: usize) -> Option<RowData> {
        let view = row_view(self.rows.get(i)?, &self.columns);
        let extras: Vec<slint::SharedString> = view.extras.into_iter().map(Into::into).collect();
        Some(RowData {
            name_segments: runs(view.name_segments),
            path_segments: runs(view.path_segments),
            size: view.cells.size.into(),
            modified: view.cells.modified.into(),
            source: view.cells.source.into(),
            extras: slint::ModelRc::new(slint::VecModel::from(extras)),
            path_tooltip: view.path_tooltip.into(),
            folded_name: view.folded_name.unwrap_or_default().into(),
            selected: view.selected,
            source_id: view.source_id.into(),
            published_path: view.published_path.into(),
        })
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

/// What the last render showed.
#[derive(Clone, Default)]
pub struct Shown {
    pub columns: Vec<Column>,
    pub addable: Vec<Column>,
    pub chips: Vec<ChipCell>,
    pub actions: Vec<Action>,
    pub context_actions: Vec<Action>,
    /// The Hit the context-menu key acts on.
    pub first_selected: Option<HitKey>,
}

impl Shown {
    pub fn of(view: &ViewState) -> Shown {
        Shown {
            columns: view.columns.clone(),
            addable: addable_columns(&view.columns),
            chips: chip_cells(&view.chips),
            actions: view.actions.iter().map(|a| a.action).collect(),
            context_actions: view.context_menu.iter().map(|a| a.action).collect(),
            first_selected: first_selected_key(&view.rows),
        }
    }

    /// The chip shown under `name`.
    pub fn chip(&self, name: &str) -> Option<&ChipCell> {
        self.chips.iter().find(|c| c.chip.as_str() == name)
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

fn action_data(items: Vec<render::ActionCell>) -> slint::ModelRc<ActionData> {
    let data: Vec<ActionData> = items
        .into_iter()
        .map(|a| ActionData {
            label: a.label.into(),
            enabled: a.enabled,
            tooltip: a.tooltip.into(),
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(data))
}

fn strings<S: Into<slint::SharedString>>(
    items: impl IntoIterator<Item = S>,
) -> slint::ModelRc<slint::SharedString> {
    let data: Vec<slint::SharedString> = items.into_iter().map(Into::into).collect();
    slint::ModelRc::new(slint::VecModel::from(data))
}

/// Shows `view`. `push` is the Query text and cursor to write into the field,
/// when the model changed them; `reset_chip_editing` closes the chip editor.
pub fn render(
    ui: &MainWindow,
    view: ViewState,
    shown: &Shown,
    push: Option<QueryFieldUpdate>,
    reset_chip_editing: bool,
) {
    let message = empty_state_text(&view);
    ui.set_show_message(message.is_some());
    ui.set_message(message.unwrap_or_default().into());
    ui.set_show_source_column(view.show_source_column);
    ui.set_sidebar_collapsed(view.sidebar.collapsed);
    let lines: Vec<SidebarLineData> = sidebar_lines(&view.sidebar)
        .into_iter()
        .map(|l| SidebarLineData {
            is_header: l.is_header,
            text: l.text.into(),
            source: l
                .source
                .map(|s| s.as_str().to_string())
                .unwrap_or_default()
                .into(),
            checked: l.checked,
            unreachable: l.unreachable,
            detail: l.detail.into(),
        })
        .collect();
    ui.set_sidebar(slint::ModelRc::from(Rc::new(slint::VecModel::from(lines))));
    ui.set_warning(
        view.warning
            .as_ref()
            .map(message_text)
            .unwrap_or_default()
            .into(),
    );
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
    ui.set_has_sort_reset(has_sort_reset(view.sort));
    ui.set_addable_columns(strings(
        shown.addable.iter().copied().map(render::column_label),
    ));
    let chips: Vec<ChipData> = shown
        .chips
        .iter()
        .map(|c| ChipData {
            name: c.chip.as_str().into(),
            text: c.text.clone().into(),
            value: c.value.clone().into(),
            kind: match c.kind {
                render::ChipKind::Unset => ChipKind::Unset,
                render::ChipKind::Set => ChipKind::Set,
                render::ChipKind::Custom => ChipKind::Custom,
            },
            toggle: c.toggle,
        })
        .collect();
    ui.set_chips(slint::ModelRc::new(slint::VecModel::from(chips)));
    if reset_chip_editing {
        ui.set_editing_chip("".into());
    }
    ui.set_filter_menu(strings(view.filter_menu.iter().map(|c| c.as_str())));
    ui.set_chip_notice(
        view.chip_notice
            .as_ref()
            .map(message_text)
            .unwrap_or_default()
            .into(),
    );
    ui.set_actions(action_data(action_cells(&view.actions)));
    ui.set_context_actions(action_data(action_cells(&view.context_menu)));
    let status = status_line(&view);
    ui.set_status_hits(status.hits.into());
    ui.set_status_marker(status.marker.into());
    ui.set_status_elapsed(status.elapsed.into());
    ui.set_status_selection(status.selection.into());
    ui.set_query_error(status.error.into());
    if let Some(update) = push {
        ui.set_query_text(update.text.into());
        ui.invoke_set_query_cursor(update.cursor_byte as i32);
    }
    ui.set_rows(slint::ModelRc::from(Rc::new(RowsModel {
        rows: view.rows,
        columns: view.columns,
    })));
}
