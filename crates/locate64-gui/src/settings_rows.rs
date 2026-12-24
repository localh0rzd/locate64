//! The Databases section of the Settings window as flat lines. A flat list
//! keeps text fields alive across edits (see `rows::sync_rows`); each line
//! remembers what it stands for, so a control on it becomes a model event.

use crate::format::{
    last_update_text, message_text, more_errors_text, transform_choice_labels, transform_index,
};
use crate::views::{StopStep, confirmed_stop_if, stop_decision};
use locate64_core::search_window::UpdateRowView;
use locate64_core::settings_window::{
    DatabaseRowId, ExcludePreset, FieldId, Message, RootRowId, SettingsWindowEvent as Ev,
    UpdateView, ViewState,
};
use locate64_core::{TransformPreset, UpdateField};

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// A Database's name field.
    DatabaseName = 0,
    /// A Root's Scan path field, with Browse and Remove.
    ScanPath = 1,
    /// A Root's Published path field, with its marker and help.
    PublishedPath = 2,
    /// One exclusion glob, with Remove.
    Exclude = 3,
    /// Adding an exclusion glob, and the presets.
    RootTools = 4,
    /// Add Root, "stay on one filesystem" and Remove Database.
    DatabaseTools = 5,
    /// The "Global exclusions" title and its hint.
    GlobalHeader = 6,
    /// One global exclusion pattern, with Remove.
    GlobalPattern = 7,
    /// Adding a global pattern, the preset and "Update all now".
    GlobalTools = 8,
    /// A Root's "Use global exclusions" switch.
    RootGlobal = 9,
    /// A Database's Update now / Stop and its Update progress.
    UpdateTools = 10,
    /// A Database's Transform choice, its custom ID and the notice.
    Transform = 11,
}

/// What a line stands for in the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowRef {
    DatabaseName(DatabaseRowId),
    ScanPath(RootRowId),
    PublishedPath(RootRowId),
    Exclude(RootRowId, usize),
    RootTools(RootRowId),
    DatabaseTools(DatabaseRowId),
    GlobalHeader,
    GlobalPattern(usize),
    GlobalTools,
    RootGlobal(RootRowId),
    UpdateTools(DatabaseRowId),
    Transform(DatabaseRowId),
}

/// The text of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    /// The field's content (the glob, the path, the name).
    pub text: String,
    /// The error under the field; empty when fine.
    pub error: String,
    /// The file's value of the field, when it changed there while the field was
    /// being edited (`Some("")`: the file has no value for it now).
    pub conflict: Option<String>,
    /// Help or warning text.
    pub note: String,
    /// On a Published path line: it still follows the Scan path.
    pub published_is_default: bool,
    /// On a Database tools line: "stay on one filesystem" is on.
    pub one_filesystem: bool,
    /// On a Root's global line: "Use global exclusions" is on.
    pub global_exclude: bool,
    /// On the global tools line: "Update all now" can be used.
    pub update_all_enabled: bool,
    /// On an Update line: the Database's Update controls and progress.
    pub update: Option<UpdateBlock>,
    /// On a Transform line: the index of the chosen preset in `presets`.
    pub choice: usize,
    /// On a Transform line: the Transforms the model offers, in order.
    pub presets: Vec<TransformPreset>,
    /// On a Transform line: their labels.
    pub choices: Vec<String>,
    /// On a Transform line: the custom ID field (in `text`) is shown.
    pub custom_id_shown: bool,
}

/// What the Update line of a Database shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateBlock {
    /// "Update now" is offered.
    pub can_start: bool,
    /// "Stop" is offered.
    pub can_stop: bool,
    /// Stop must be confirmed first.
    pub stop_needs_confirmation: bool,
    /// The compact line; empty while idle.
    pub line: String,
    /// The detailed progress as (label, value); empty while idle.
    pub fields: Vec<(String, String)>,
    /// The last finished Update, one line; empty if none is known.
    pub last: String,
    /// The paths it could not scan, one per line (the first few).
    pub last_errors: String,
    /// "Show all…" follows them: the Update's whole Error list can be opened.
    pub show_errors: bool,
    /// Why the last Update did not finish; empty if it did.
    pub failure: String,
}

/// What "Stop" on `row` does, given its line.
pub fn stop_step(row: RowRef, line: &Line) -> StopStep<DatabaseRowId, Ev> {
    let (RowRef::UpdateTools(database), Some(u)) = (row, &line.update) else {
        return StopStep::Nothing;
    };
    match row.update_stop() {
        Some(stop) => stop_decision(
            u.can_stop,
            u.stop_needs_confirmation,
            database,
            &line.text,
            stop,
        ),
        None => StopStep::Nothing,
    }
}

/// The stop event for an answered confirmation of Database `id`'s Update.
pub fn confirmed_stop(shown: &[(RowRef, Line)], id: DatabaseRowId) -> Option<Ev> {
    let (row, line) = shown.iter().find(|(r, _)| *r == RowRef::UpdateTools(id))?;
    let u = line.update.as_ref()?;
    confirmed_stop_if(u.can_stop, u.stop_needs_confirmation, row.update_stop()?)
}

/// At most this many per-path errors are listed.
const SHOWN_PATH_ERRORS: usize = 5;

/// The last finished Update of a Database, local or on a Server.
pub struct LastUpdate {
    pub finished_at: u64,
    /// `None` when the host did not say.
    pub entries: Option<u64>,
    pub duration_ms: u64,
    /// All the paths it could not scan, listed or not.
    pub error_count: usize,
    /// Directories its Exclusions skipped (0 when not known).
    pub excluded_dirs: usize,
    /// The ones that are listed, as (path, message).
    pub errors: Vec<(String, String)>,
}

/// The Update block of a Database: one builder for both sections, so their
/// wording and limits cannot drift apart.
pub fn build_update_block(
    row: &UpdateRowView,
    details: &[UpdateField],
    last: Option<&LastUpdate>,
    failure: Option<&Message>,
) -> UpdateBlock {
    let mut errors: Vec<String> = last
        .iter()
        .flat_map(|r| &r.errors)
        .take(SHOWN_PATH_ERRORS)
        .map(|(path, message)| format!("{path}: {message}"))
        .collect();
    let more = last.map_or(0, |r| r.error_count.saturating_sub(SHOWN_PATH_ERRORS));
    if more > 0 {
        errors.push(more_errors_text(more));
    }
    UpdateBlock {
        can_start: row.can_start,
        can_stop: row.can_stop,
        stop_needs_confirmation: row.stop_needs_confirmation,
        line: row.line.as_ref().map(message_text).unwrap_or_default(),
        fields: details
            .iter()
            .map(|f| (message_text(&f.label), message_text(&f.value)))
            .collect(),
        last: last
            .map(|r| {
                last_update_text(
                    r.finished_at,
                    r.entries,
                    r.duration_ms,
                    r.error_count,
                    r.excluded_dirs,
                )
            })
            .unwrap_or_default(),
        last_errors: errors.join("\n"),
        show_errors: false,
        failure: failure.map(message_text).unwrap_or_default(),
    }
}

fn update_block(update: &UpdateView) -> UpdateBlock {
    let last = update.last.as_ref().map(|r| LastUpdate {
        finished_at: r.finished_at,
        entries: Some(r.entries),
        duration_ms: r.duration_ms,
        error_count: r.error_count(),
        excluded_dirs: 0,
        errors: r
            .errors
            .iter()
            .map(|e| (e.path.clone(), e.message.clone()))
            .collect(),
    });
    build_update_block(
        &update.row,
        &update.details,
        last.as_ref(),
        update.failure.as_ref(),
    )
}

fn line(kind: LineKind) -> Line {
    Line {
        kind,
        text: String::new(),
        error: String::new(),
        conflict: None,
        note: String::new(),
        published_is_default: false,
        one_filesystem: false,
        global_exclude: false,
        update_all_enabled: false,
        update: None,
        choice: 0,
        presets: Vec::new(),
        choices: Vec::new(),
        custom_id_shown: false,
    }
}

/// The lines of every Database, in display order.
pub fn lines(view: &ViewState) -> Vec<(RowRef, Line)> {
    let text = |m: &Option<locate64_core::settings_window::Message>| {
        m.as_ref().map(message_text).unwrap_or_default()
    };
    let mut out = Vec::new();
    let global = &view.global_exclusions;
    out.push((
        RowRef::GlobalHeader,
        Line {
            note: message_text(&global.hint),
            ..line(LineKind::GlobalHeader)
        },
    ));
    for (i, pattern) in global.patterns.iter().enumerate() {
        out.push((
            RowRef::GlobalPattern(i),
            Line {
                text: pattern.clone(),
                ..line(LineKind::GlobalPattern)
            },
        ));
    }
    out.push((
        RowRef::GlobalTools,
        Line {
            text: global.add_text.clone(),
            error: text(&global.error),
            update_all_enabled: global.update_all_enabled,
            ..line(LineKind::GlobalTools)
        },
    ));
    for db in &view.databases {
        out.push((
            RowRef::DatabaseName(db.id),
            Line {
                text: db.name.clone(),
                error: text(&db.error),
                conflict: db.name_conflict.clone(),
                ..line(LineKind::DatabaseName)
            },
        ));
        for root in &db.roots {
            out.push((
                RowRef::ScanPath(root.id),
                Line {
                    text: root.scan_path.clone(),
                    error: text(&root.scan_path_error),
                    conflict: root.scan_path_conflict.clone(),
                    ..line(LineKind::ScanPath)
                },
            ));
            out.push((
                RowRef::PublishedPath(root.id),
                Line {
                    text: root.published_path.clone(),
                    error: text(&root.published_path_error),
                    conflict: root.published_path_conflict.clone(),
                    note: message_text(&root.published_path_help),
                    published_is_default: root.published_is_default,
                    ..line(LineKind::PublishedPath)
                },
            ));
            out.push((
                RowRef::RootGlobal(root.id),
                Line {
                    global_exclude: root.global_exclude,
                    ..line(LineKind::RootGlobal)
                },
            ));
            for (i, glob) in root.exclude.iter().enumerate() {
                out.push((
                    RowRef::Exclude(root.id, i),
                    Line {
                        text: glob.glob.clone(),
                        error: text(&glob.error),
                        conflict: glob.conflict.clone(),
                        ..line(LineKind::Exclude)
                    },
                ));
            }
            out.push((
                RowRef::RootTools(root.id),
                Line {
                    text: root.add_text.clone(),
                    ..line(LineKind::RootTools)
                },
            ));
        }
        out.push((
            RowRef::Transform(db.id),
            Line {
                text: db.transform_custom_id.clone(),
                error: text(&db.transform_error),
                conflict: db.transform_custom_id_conflict.clone(),
                note: text(&db.transform_notice),
                choice: transform_index(&db.transform_choices, db.transform),
                presets: db.transform_choices.clone(),
                choices: transform_choice_labels(&db.transform_choices),
                custom_id_shown: db.transform == TransformPreset::Custom,
                ..line(LineKind::Transform)
            },
        ));
        out.push((
            RowRef::DatabaseTools(db.id),
            Line {
                note: text(&db.one_filesystem_warning),
                one_filesystem: db.one_filesystem,
                ..line(LineKind::DatabaseTools)
            },
        ));
        out.push((
            RowRef::UpdateTools(db.id),
            Line {
                text: db.name.clone(),
                update: Some(update_block(&db.update)),
                ..line(LineKind::UpdateTools)
            },
        ));
    }
    out
}

impl RowRef {
    /// The model field the text field on this line edits.
    fn field(self) -> Option<FieldId> {
        match self {
            RowRef::DatabaseName(d) => Some(FieldId::DatabaseName(d)),
            RowRef::ScanPath(r) => Some(FieldId::ScanPath(r)),
            RowRef::PublishedPath(r) => Some(FieldId::PublishedPath(r)),
            RowRef::Exclude(r, i) => Some(FieldId::Exclude(r, i)),
            RowRef::Transform(d) => Some(FieldId::TransformId(d)),
            _ => None,
        }
    }

    /// The text of the field on this line was edited.
    pub fn edited(self, value: String) -> Option<Ev> {
        if self == RowRef::GlobalTools {
            return Some(Ev::GlobalExcludeTextEdited { text: value });
        }
        if let RowRef::RootTools(root) = self {
            return Some(Ev::ExcludeTextEdited { root, text: value });
        }
        Some(Ev::FieldEdited {
            field: self.field()?,
            value,
        })
    }

    /// The user is done with the field on this line (Return, or the focus left).
    pub fn committed(self) -> Option<Ev> {
        Some(Ev::FieldCommitted {
            field: self.field()?,
        })
    }

    /// "Use the file's value" on this line's field.
    pub fn file_value_used(self) -> Option<Ev> {
        Some(Ev::FieldFileValueUsed {
            field: self.field()?,
        })
    }

    /// "Keep mine" on this line's field.
    pub fn mine_kept(self) -> Option<Ev> {
        Some(Ev::FieldMineKept {
            field: self.field()?,
        })
    }

    /// Browse for the Root's folder.
    pub fn browse(self) -> Option<Ev> {
        match self {
            RowRef::ScanPath(root) => Some(Ev::PickFolderRequested { root }),
            _ => None,
        }
    }

    /// Remove the Root.
    pub fn remove_root(self) -> Option<Ev> {
        match self {
            RowRef::ScanPath(root) => Some(Ev::RemoveRoot { root }),
            _ => None,
        }
    }

    /// Remove this exclusion glob.
    pub fn exclude_removed(self) -> Option<Ev> {
        match self {
            RowRef::Exclude(root, index) => Some(Ev::ExcludeRemoved { root, index }),
            _ => None,
        }
    }

    /// Add an exclusion glob to the Root.
    pub fn exclude_added(self, glob: String) -> Option<Ev> {
        match self {
            RowRef::RootTools(root) => Some(Ev::ExcludeAdded { root, glob }),
            _ => None,
        }
    }

    /// Add a preset to the Root.
    pub fn preset_added(self, preset: ExcludePreset) -> Option<Ev> {
        match self {
            RowRef::RootTools(root) => Some(Ev::ExcludePresetAdded { root, preset }),
            _ => None,
        }
    }

    /// Remove this global pattern.
    pub fn global_removed(self) -> Option<Ev> {
        match self {
            RowRef::GlobalPattern(index) => Some(Ev::GlobalExcludeRemoved { index }),
            _ => None,
        }
    }

    /// Add a global pattern.
    pub fn global_added(self, pattern: String) -> Option<Ev> {
        match self {
            RowRef::GlobalTools => Some(Ev::GlobalExcludeAdded { pattern }),
            _ => None,
        }
    }

    /// "Add common development folders".
    pub fn global_preset(self) -> Option<Ev> {
        match self {
            RowRef::GlobalTools => Some(Ev::GlobalExcludePresetAdded),
            _ => None,
        }
    }

    /// "Update all now".
    pub fn global_update_all(self) -> Option<Ev> {
        match self {
            RowRef::GlobalTools => Some(Ev::GlobalExcludeUpdateAllRequested),
            _ => None,
        }
    }

    /// "Update now" on a Database's Update line.
    pub fn update_now(self) -> Option<Ev> {
        match self {
            RowRef::UpdateTools(database) => Some(Ev::UpdateNowRequested { database }),
            _ => None,
        }
    }

    /// "Stop" on a Database's Update line, asked or not.
    pub fn update_stop(self) -> Option<Ev> {
        match self {
            RowRef::UpdateTools(database) => Some(Ev::UpdateStopRequested { database }),
            _ => None,
        }
    }

    /// Set "Use global exclusions" on the Root.
    pub fn root_global(self, value: bool) -> Option<Ev> {
        match self {
            RowRef::RootGlobal(root) => Some(Ev::RootGlobalExcludeSet { root, value }),
            _ => None,
        }
    }

    /// Add a Root to the Database, empty or by picking its folder.
    pub fn add_root(self, by_picking: bool) -> Option<Ev> {
        match self {
            RowRef::DatabaseTools(database) if by_picking => {
                Some(Ev::AddRootByPickingRequested { database })
            }
            RowRef::DatabaseTools(database) => Some(Ev::AddRoot { database }),
            _ => None,
        }
    }

    /// The `index`th Transform choice was picked on a Transform `line`: one of the
    /// presets the model offered there.
    pub fn transform_chosen(self, line: &Line, index: usize) -> Option<Ev> {
        match self {
            RowRef::Transform(database) => Some(Ev::TransformChosen {
                database,
                choice: *line.presets.get(index)?,
            }),
            _ => None,
        }
    }

    /// Set "stay on one filesystem".
    pub fn one_filesystem(self, value: bool) -> Option<Ev> {
        match self {
            RowRef::DatabaseTools(database) => Some(Ev::OneFilesystemSet { database, value }),
            _ => None,
        }
    }

    /// Ask to remove the Database.
    pub fn remove_database(self) -> Option<Ev> {
        match self {
            RowRef::DatabaseTools(database) => Some(Ev::RemoveDatabaseRequested { database }),
            _ => None,
        }
    }
}
