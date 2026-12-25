//! The Admin → Databases part of the Settings window as flat lines (one
//! list for every administered Server), and what each control on them does:
//! a model event, or an edit of the Database form that the window keeps. A
//! flat list keeps text fields alive across edits (see `rows::sync_rows`).

use crate::format::{
    UPDATE_HISTORY_LOADING, UPDATE_HISTORY_NONE, database_form_title, message_text, modified_text,
    more_errors_text, server_database_delete_prompt, server_database_detail, stop_prompt,
    transform_choice_labels, transform_index, update_history_title, update_record_errors_text,
    update_record_excluded_text, update_record_result_text, update_trigger_text,
};
use crate::settings_rows::{LastUpdate, UpdateBlock, build_update_block};
use crate::views::{StopStep, confirmed_stop_if, stop_decision};
use locate64_core::TransformPreset;
use locate64_core::settings_window::MessageArg;
use locate64_core::settings_window::{
    AdminCall, AdminServerView, FolderWizardTarget, Message, SaveMark, SavedKey,
    ServerDatabaseAction, ServerDatabaseForm, ServerDatabaseSpec, ServerDatabaseView,
    ServerDatabasesView, ServerFieldProblem, ServerRootSpec, ServerUpdateRecordView,
    SettingsWindowEvent as Ev, TRANSFORM_CHOICES, ViewState,
};
use std::collections::{HashMap, HashSet};

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminKind {
    /// A Server's title, Refresh and the section's error.
    Server = 0,
    /// The "Global exclusions" title, its hint and why it is read-only.
    GlobalHeader = 1,
    /// One global pattern, with Remove.
    GlobalPattern = 2,
    /// Adding a pattern, the preset and "Update all now".
    GlobalTools = 3,
    /// A Database's name, state, and Edit / Delete.
    Database = 4,
    /// "Delete this Database?" with its answers.
    DeleteConfirm = 5,
    /// A Database's Update now / Stop and its progress.
    Update = 6,
    /// The "New Database" button.
    NewDatabase = 7,
    /// The form's title.
    FormHeader = 8,
    /// The form's name field.
    FormName = 9,
    /// The form's schedule field.
    FormSchedule = 10,
    /// The form's "stay on one filesystem" switch.
    FormOneFilesystem = 11,
    /// A Root's Scan path, with Remove Root.
    FormScan = 12,
    /// A Root's Published path.
    FormPublished = 13,
    /// A Root's "Use global exclusions" switch.
    FormGlobal = 14,
    /// One exclusion glob of a Root, with Remove.
    FormExclude = 15,
    /// Adding an exclusion glob to a Root.
    FormRootTools = 16,
    /// Add Root, Save and Cancel.
    FormTools = 17,
    /// The form's Transform choice and custom ID.
    FormTransform = 18,
    /// A Database's Update history panel: its summary, and when open its Updates.
    History = 19,
    /// A Root of a Database: its Scan path, with Edit in the wizard.
    Root = 20,
    /// The Server's Public URL field, its hint, warning and error.
    PublicUrl = 21,
}

/// What a line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminRow {
    Server,
    GlobalHeader,
    GlobalPattern(usize),
    GlobalTools,
    Database(String),
    Root(String, usize),
    DeleteConfirm(String),
    Update(String),
    History(String),
    NewDatabase,
    FormHeader,
    FormName,
    FormSchedule,
    FormOneFilesystem,
    FormTransform,
    FormScan(usize),
    FormPublished(usize),
    FormGlobal(usize),
    FormExclude(usize, usize),
    FormRootTools(usize),
    FormTools,
    PublicUrl,
}

/// A line and the Server it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminRef {
    pub server: String,
    pub row: AdminRow,
}

/// The text of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminLine {
    pub kind: AdminKind,
    /// The field's content, or the line's title.
    pub text: String,
    /// The error under the field; empty when fine.
    pub error: String,
    /// Help, hint or detail text.
    pub note: String,
    /// Why the line is read-only (the seed file or an environment variable).
    pub reason: String,
    /// A switch is on.
    pub checked: bool,
    /// On a Server line: its Databases are being listed.
    pub busy: bool,
    /// On an Update line: Stop awaits its confirmation, with `prompt`.
    pub asking: bool,
    /// The question of a confirmation.
    pub prompt: String,
    /// On the Transform line: the index of the choice in `TRANSFORM_CHOICES`.
    pub choice: usize,
    /// On the Transform line: the labels of the choices.
    pub choices: Vec<String>,
    /// On the Transform line: the custom ID field is shown.
    pub custom_id_shown: bool,
    /// The line's main controls can be used.
    pub enabled: bool,
    /// A second control can be used: "Update all now", a Database's Edit.
    pub enabled_extra: bool,
    /// On an Update line: the Database's Update controls and progress.
    pub update: Option<UpdateBlock>,
    /// On a History line: the Updates shown, newest first (empty while closed).
    pub history: Vec<HistoryEntry>,
}

fn line(kind: AdminKind) -> AdminLine {
    AdminLine {
        kind,
        text: String::new(),
        error: String::new(),
        note: String::new(),
        reason: String::new(),
        checked: false,
        busy: false,
        asking: false,
        prompt: String::new(),
        choice: 0,
        choices: Vec::new(),
        custom_id_shown: false,
        enabled: true,
        enabled_extra: false,
        update: None,
        history: Vec::new(),
    }
}

/// One Update of the history panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    /// When, what started it and how it ended (the failure, if it failed).
    pub head: String,
    /// Excluded directories, the error count and the first paths that could not be read.
    pub detail: String,
    /// The Update failed.
    pub failed: bool,
    /// "Show all…" follows the detail: the stored Error list is this Update's.
    pub show_errors: bool,
}

/// What a control does. A control sends only what its line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// The text of the field was edited.
    Edited(String),
    /// A switch was set.
    Toggled(bool),
    /// A Remove button (a pattern, a glob, a Root).
    Remove,
    /// An Add button with the text of its field.
    Add(String),
    /// "Add common development folders".
    Preset,
    /// "Update all now".
    UpdateAll,
    /// "Update now".
    UpdateNow,
    /// "Stop".
    Stop,
    /// Refresh the Server's Databases.
    Refresh,
    /// "Add a folder…": the wizard on a new folder.
    AddFolder,
    /// A Root's "Edit…": the wizard on that folder.
    EditFolder,
    /// "New Database".
    New,
    /// A Database's Edit.
    Edit,
    /// A Database's Delete.
    Delete,
    /// The question of a confirmation was answered yes.
    Confirm,
    /// The question of a confirmation was answered no.
    Keep,
    /// A choice of a list was made (the index).
    Chosen(usize),
    /// "Add Root".
    AddRoot,
    /// Save the form.
    Save,
    /// Open or close a Database's Update history panel.
    ToggleHistory,
    /// Close the form.
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DraftRoot {
    scan_path: String,
    published_path: String,
    exclude: Vec<String>,
    /// What was typed in the Root's add-exclusion field.
    add_text: String,
    global_exclude: bool,
}

impl DraftRoot {
    fn empty() -> DraftRoot {
        DraftRoot {
            scan_path: String::new(),
            published_path: String::new(),
            exclude: Vec::new(),
            add_text: String::new(),
            global_exclude: true,
        }
    }
}

/// The Database form: a new Database, or the definition of a listed one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminDraft {
    server: String,
    /// The Database being edited; its name cannot change.
    editing: Option<String>,
    name: String,
    schedule: String,
    transform: TransformPreset,
    /// The custom Transform ID (used while the choice is `Custom`).
    transform_custom: String,
    one_filesystem: bool,
    roots: Vec<DraftRoot>,
    /// The Server manages the definition: only the schedule can change.
    locked: bool,
    /// The schedule is managed too.
    schedule_locked: bool,
    /// Why the schedule is read-only.
    schedule_reason: String,
    /// Saved, and the answer is not in yet.
    saving: bool,
    /// `ServerDatabasesView::saved` when it was saved.
    saved_base: u64,
    /// The form as it was opened: a report of it says nothing was typed.
    opened_as: Option<ServerDatabaseForm>,
}

impl AdminDraft {
    fn new(server: &str) -> AdminDraft {
        AdminDraft {
            server: server.to_string(),
            editing: None,
            name: String::new(),
            schedule: String::new(),
            transform: TransformPreset::None,
            transform_custom: String::new(),
            one_filesystem: true,
            roots: vec![DraftRoot::empty()],
            locked: false,
            schedule_locked: false,
            schedule_reason: String::new(),
            saving: false,
            saved_base: 0,
            opened_as: None,
        }
        .opened()
    }

    fn edit(server: &str, db: &ServerDatabaseView) -> AdminDraft {
        AdminDraft {
            server: server.to_string(),
            editing: Some(db.spec.name.clone()),
            name: db.spec.name.clone(),
            schedule: db.spec.schedule.clone().unwrap_or_default(),
            transform: match db.spec.transform.as_deref() {
                None => TransformPreset::None,
                Some(id) if Some(id) == TransformPreset::AccentFolding.id() => {
                    TransformPreset::AccentFolding
                }
                Some(_) => TransformPreset::Custom,
            },
            transform_custom: match db.spec.transform.as_deref() {
                Some(id) if Some(id) != TransformPreset::AccentFolding.id() => id.to_string(),
                _ => String::new(),
            },
            one_filesystem: db.spec.one_filesystem,
            roots: db
                .spec
                .roots
                .iter()
                .map(|r| DraftRoot {
                    scan_path: r.scan_path.clone(),
                    published_path: r.published_path.clone(),
                    exclude: r.exclude.clone(),
                    add_text: String::new(),
                    global_exclude: r.global_exclude,
                })
                .collect(),
            locked: db.read_only,
            schedule_locked: db.schedule_read_only,
            schedule_reason: db
                .schedule_managed_reason
                .as_ref()
                .map(message_text)
                .unwrap_or_default(),
            saving: false,
            saved_base: 0,
            opened_as: None,
        }
        .opened()
    }

    fn opened(mut self) -> AdminDraft {
        self.opened_as = Some(self.form());
        self
    }

    /// The form as the model holds it.
    fn form(&self) -> ServerDatabaseForm {
        ServerDatabaseForm {
            replaces: self.editing.is_some(),
            spec: self.spec(),
        }
    }

    /// The definition to send. An empty Published path follows the Scan path.
    pub fn spec(&self) -> ServerDatabaseSpec {
        let schedule = self.schedule.trim();
        ServerDatabaseSpec {
            name: self
                .editing
                .clone()
                .unwrap_or_else(|| self.name.trim().to_string()),
            transform: match self.transform {
                TransformPreset::Custom => Some(self.transform_custom.trim().to_string()),
                preset => preset.id().map(String::from),
            },
            one_filesystem: self.one_filesystem,
            schedule: (!schedule.is_empty()).then(|| schedule.to_string()),
            roots: self
                .roots
                .iter()
                .map(|r| {
                    let scan = r.scan_path.trim();
                    let published = r.published_path.trim();
                    let mut exclude = r.exclude.clone();
                    // a pattern still in the add field goes with the rest
                    let typed = r.add_text.trim();
                    if !typed.is_empty() && !exclude.iter().any(|g| g == typed) {
                        exclude.push(typed.to_string());
                    }
                    ServerRootSpec {
                        scan_path: scan.to_string(),
                        published_path: if published.is_empty() {
                            scan
                        } else {
                            published
                        }
                        .to_string(),
                        exclude,
                        global_exclude: r.global_exclude,
                    }
                })
                .collect(),
        }
    }

    /// Every field the form shows has a name the Server's problems use.
    fn field_names(&self) -> HashSet<String> {
        let mut names: HashSet<String> = ["name", "schedule", "transform"].map(String::from).into();
        for i in 0..self.roots.len() {
            for what in ["scan_path", "published_path", "exclude"] {
                names.insert(format!("roots[{i}].{what}"));
            }
        }
        names
    }
}

/// What the Admin → Databases part keeps between renders: the open form, a
/// Stop that awaits its answer and the Servers already asked for their
/// Databases.
#[derive(Debug, Default)]
pub struct AdminUi {
    draft: Option<AdminDraft>,
    /// The form as the model was last told it, with its Server.
    reported: Option<(String, ServerDatabaseForm)>,
    pending_stop: Option<PendingStop>,
    requested: HashSet<String>,
    /// The Update history panels that are open, as (Server, Database).
    history_open: HashMap<HistoryKey, bool>,
    /// Servers whose status call is not answered yet.
    status_in_flight: HashSet<String>,
}

/// An Update history panel: a Database of a Server.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct HistoryKey {
    server: String,
    name: String,
}

/// The Update whose Stop awaits the Admin's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingStop {
    server: String,
    name: String,
}

fn problem_text(problems: &[ServerFieldProblem], field: &str) -> String {
    problems
        .iter()
        .filter(|p| p.field == field)
        .map(|p| p.problem.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

/// A Database's form can be opened: its definition is free, or at least its
/// schedule is.
fn editable_database(db: &ServerDatabaseView) -> bool {
    !db.read_only || !db.schedule_read_only
}

/// One finished Update as the panel shows it.
fn history_entry(r: &ServerUpdateRecordView) -> HistoryEntry {
    let when = modified_text(r.finished as i64);
    let trigger = update_trigger_text(r.trigger);
    if r.succeeded {
        let mut notes = Vec::new();
        if r.excluded_dirs > 0 {
            notes.push(update_record_excluded_text(r.excluded_dirs));
        }
        let mut detail = notes.join(", ");
        if r.error_count > 0 {
            let mut lines = vec![update_record_errors_text(r.error_count)];
            lines.extend(
                r.errors
                    .iter()
                    .map(|e| format!("{}: {}", e.path, e.message)),
            );
            let more = r.error_count.saturating_sub(r.errors.len() as u64);
            if more > 0 {
                lines.push(more_errors_text(more as usize));
            }
            if !detail.is_empty() {
                detail.push('\n');
            }
            detail.push_str(&lines.join("\n"));
        }
        HistoryEntry {
            head: format!(
                "{when}, {trigger}, {}",
                update_record_result_text(r.entries.unwrap_or(0), r.duration_ms)
            ),
            detail,
            failed: false,
            show_errors: r.error_list,
        }
    } else {
        HistoryEntry {
            head: format!("{when}, {trigger}, {}", message_text(&failure_message(r))),
            detail: String::new(),
            failed: true,
            show_errors: false,
        }
    }
}

/// Why a failed Update failed, as the model's message.
fn failure_message(r: &ServerUpdateRecordView) -> Message {
    match &r.failure {
        Some(why) => Message {
            id: "settings-databases-update-failed",
            args: vec![("problem", MessageArg::Text(why.clone()))],
        },
        None => Message::plain("settings-databases-update-failed-unknown"),
    }
}

fn update_block(db: &ServerDatabaseView) -> UpdateBlock {
    // the last good result stays beside a newer failure, as in the local block
    let last = db.history.iter().find(|r| r.succeeded).map(|r| LastUpdate {
        finished_at: r.finished,
        entries: r.entries,
        duration_ms: r.duration_ms,
        error_count: r.error_count as usize,
        excluded_dirs: r.excluded_dirs as usize,
        errors: r
            .errors
            .iter()
            .map(|e| (e.path.clone(), e.message.clone()))
            .collect(),
    });
    let failure = db
        .history
        .first()
        .filter(|r| !r.succeeded)
        .map(failure_message);
    let mut block = build_update_block(
        &db.update,
        &db.update_details,
        last.as_ref(),
        failure.as_ref(),
    );
    block.show_errors = db
        .history
        .iter()
        .find(|r| r.succeeded)
        .is_some_and(|r| r.error_list);
    block
}

/// The Servers with an Update queued or running somewhere: the timer asks
/// each for its Databases' status.
pub fn progress_servers(view: &ViewState) -> Vec<String> {
    view.admin
        .iter()
        .flat_map(|a| &a.servers)
        .filter(|s| {
            s.databases
                .databases
                .iter()
                .any(|d| d.update.line.is_some())
        })
        .map(|s| s.server.clone())
        .collect()
}

/// The administered Server `server` in the view.
pub(crate) fn server_of<'a>(view: &'a ViewState, server: &str) -> Option<&'a AdminServerView> {
    view.admin
        .as_ref()?
        .servers
        .iter()
        .find(|s| s.server == server)
}

impl AdminUi {
    /// The open form, if any.
    pub fn draft(&self) -> Option<&AdminDraft> {
        self.draft.as_ref()
    }

    /// "Open the section" for each administered Server not asked yet.
    pub fn sections_to_open(&mut self, view: &ViewState) -> Vec<Ev> {
        let servers: Vec<&str> = view
            .admin
            .iter()
            .flat_map(|a| a.servers.iter().map(|s| s.server.as_str()))
            .collect();
        self.requested.retain(|s| servers.contains(&s.as_str()));
        servers
            .into_iter()
            .filter(|s| self.requested.insert(s.to_string()))
            .flat_map(|server| {
                [
                    Ev::ServerDatabasesRequested {
                        server: server.to_string(),
                    },
                    Ev::AdminPublicUrlRequested {
                        server: server.to_string(),
                    },
                ]
            })
            .collect()
    }

    /// The Servers to ask for their Databases' status now: one whose Update
    /// runs and whose last status call has been answered.
    pub fn progress_due(&mut self, view: &ViewState) -> Vec<String> {
        let running = progress_servers(view);
        self.status_in_flight.retain(|s| running.contains(s));
        running
            .into_iter()
            .filter(|s| self.status_in_flight.insert(s.clone()))
            .collect()
    }

    /// The report of the form, if it changed since the last one: the form
    /// while something was typed in it, `None` once it was closed or is as it
    /// was opened.
    pub fn form_reports(&mut self) -> Option<Ev> {
        let now = self.draft.as_ref().and_then(|d| {
            let form = d.form();
            (d.opened_as.as_ref() != Some(&form)).then(|| (d.server.clone(), form))
        });
        if now == self.reported {
            return None;
        }
        let server = now.as_ref().or(self.reported.as_ref())?.0.clone();
        let form = now.as_ref().map(|(_, f)| f.clone());
        self.reported = now;
        Some(Ev::ServerDatabaseFormEdited { server, form })
    }

    /// Closes the form the model was told of and has no more: it was saved,
    /// or discarded with the rest.
    pub fn settle_forms(&mut self, view: &ViewState) {
        self.settle(view);
        let Some((server, _)) = &self.reported else {
            return;
        };
        if server_of(view, server).is_none_or(|s| s.databases.form.is_none()) {
            self.draft = None;
            self.reported = None;
        }
    }

    /// An event is on its way to the model: a status answer frees its Server
    /// for the next poll.
    pub fn observe(&mut self, event: &Ev) {
        if let Ev::AdminResponded {
            server,
            call: AdminCall::Databases(action),
            ..
        } = event
        {
            match action {
                ServerDatabaseAction::Status => {
                    self.status_in_flight.remove(server);
                }
                ServerDatabaseAction::History { name } => {
                    let key = HistoryKey {
                        server: server.clone(),
                        name: name.clone(),
                    };
                    if let Some(loaded) = self.history_open.get_mut(&key) {
                        *loaded = true;
                    }
                }
                _ => {}
            }
        }
    }

    /// Lets go of what the view no longer has: a saved form, a Stop whose
    /// Update ended, a Server that is gone.
    fn settle(&mut self, view: &ViewState) {
        // a panel of a Database or Server that is gone does not come back open
        self.history_open.retain(|k, _| {
            server_of(view, &k.server)
                .is_some_and(|s| s.databases.databases.iter().any(|d| d.spec.name == k.name))
        });
        if let Some(draft) = &mut self.draft {
            match server_of(view, &draft.server) {
                None => self.draft = None,
                Some(s) if draft.saving => {
                    let d = &s.databases;
                    if d.error.is_some() || !d.field_errors.is_empty() {
                        draft.saving = false;
                    } else if d.saved > draft.saved_base {
                        self.draft = None;
                    }
                }
                Some(_) => {}
            }
        }
        if let Some(PendingStop { server, name }) = &self.pending_stop {
            let still = server_of(view, server)
                .and_then(|s| s.databases.databases.iter().find(|d| d.spec.name == *name))
                .is_some_and(|d| d.update.can_stop && d.update.stop_needs_confirmation);
            if !still {
                self.pending_stop = None;
            }
        }
    }

    /// The lines of every administered Server, in display order.
    pub fn lines(&mut self, view: &ViewState) -> Vec<(AdminRef, AdminLine)> {
        self.settle(view);
        let mut out = Vec::new();
        for s in view.admin.iter().flat_map(|a| &a.servers) {
            self.server_lines(view, s, &mut out);
        }
        out
    }

    fn server_lines(
        &self,
        view: &ViewState,
        s: &AdminServerView,
        out: &mut Vec<(AdminRef, AdminLine)>,
    ) {
        let saving = |key| view.mark(&key) == Some(SaveMark::Saving);
        let d = &s.databases;
        let mut push = |row: AdminRow, l: AdminLine| {
            out.push((
                AdminRef {
                    server: s.server.clone(),
                    row,
                },
                l,
            ))
        };
        let text = |m: &Option<locate64_core::settings_window::Message>| {
            m.as_ref().map(message_text).unwrap_or_default()
        };
        push(
            AdminRow::Server,
            AdminLine {
                text: s.server.clone(),
                error: text(&d.error),
                busy: d.loading,
                enabled: !d.loading,
                ..line(AdminKind::Server)
            },
        );
        let pu = &s.public_url;
        // one status line: "Saving…" takes the place of what else it says
        let public_url_saving = saving(SavedKey::PublicUrl {
            server: s.server.clone(),
        });
        let reasons: Vec<String> = if public_url_saving {
            vec!["Saving\u{2026}".into()]
        } else {
            [&pu.locked_reason, &pu.warning]
                .into_iter()
                .flatten()
                .map(message_text)
                .collect()
        };
        push(
            AdminRow::PublicUrl,
            AdminLine {
                text: pu.text.clone(),
                note: message_text(&pu.hint),
                reason: reasons.join(" "),
                error: text(&pu.error),
                // not while loading: disabling would take the focus from it
                enabled: !pu.locked && pu.loaded,
                busy: public_url_saving,
                ..line(AdminKind::PublicUrl)
            },
        );
        let g = &d.global_exclusions;
        let editable = !g.read_only
            && !saving(SavedKey::ServerExclusions {
                server: s.server.clone(),
            });
        push(
            AdminRow::GlobalHeader,
            AdminLine {
                note: message_text(&g.block.hint),
                reason: text(&g.managed_reason),
                ..line(AdminKind::GlobalHeader)
            },
        );
        for (i, pattern) in g.block.patterns.iter().enumerate() {
            push(
                AdminRow::GlobalPattern(i),
                AdminLine {
                    text: pattern.clone(),
                    error: g
                        .pattern_errors
                        .get(i)
                        .cloned()
                        .flatten()
                        .unwrap_or_default(),
                    enabled: editable,
                    ..line(AdminKind::GlobalPattern)
                },
            );
        }
        push(
            AdminRow::GlobalTools,
            AdminLine {
                text: g.block.add_text.clone(),
                error: text(&g.block.error),
                enabled: editable,
                enabled_extra: g.block.update_all_enabled,
                ..line(AdminKind::GlobalTools)
            },
        );
        for db in &d.databases {
            let name = db.spec.name.clone();
            push(
                AdminRow::Database(name.clone()),
                AdminLine {
                    text: name.clone(),
                    note: server_database_detail(db.state, db.last_updated, db.entries),
                    reason: text(&db.managed_reason),
                    enabled: !db.read_only,
                    enabled_extra: self.draft.is_none() && editable_database(db),
                    ..line(AdminKind::Database)
                },
            );
            for (root, spec) in db.spec.roots.iter().enumerate() {
                push(
                    AdminRow::Root(name.clone(), root),
                    AdminLine {
                        text: spec.scan_path.clone(),
                        enabled: !db.read_only,
                        ..line(AdminKind::Root)
                    },
                );
            }
            if d.pending_delete.as_deref() == Some(name.as_str()) {
                push(
                    AdminRow::DeleteConfirm(name.clone()),
                    AdminLine {
                        text: name.clone(),
                        prompt: server_database_delete_prompt(&name),
                        ..line(AdminKind::DeleteConfirm)
                    },
                );
            }
            let stop_asked = self
                .pending_stop
                .as_ref()
                .is_some_and(|p| p.server == s.server && p.name == name);
            push(
                AdminRow::Update(name.clone()),
                AdminLine {
                    text: name.clone(),
                    prompt: if stop_asked {
                        stop_prompt(&name)
                    } else {
                        String::new()
                    },
                    asking: stop_asked,
                    update: Some(update_block(db)),
                    ..line(AdminKind::Update)
                },
            );
            let key = HistoryKey {
                server: s.server.clone(),
                name: name.clone(),
            };
            let loaded = self.history_open.get(&key).copied();
            let open = loaded.is_some();
            // the first answer has not arrived: nothing is known yet
            let loading = loaded == Some(false) && db.history.is_empty();
            push(
                AdminRow::History(name.clone()),
                AdminLine {
                    text: update_history_title(
                        &name,
                        (loaded == Some(true) || !db.history.is_empty())
                            .then_some(db.history.len()),
                    ),
                    checked: open,
                    note: if loading {
                        UPDATE_HISTORY_LOADING.to_string()
                    } else if open && db.history.is_empty() {
                        UPDATE_HISTORY_NONE.to_string()
                    } else {
                        String::new()
                    },
                    history: if open {
                        db.history.iter().map(history_entry).collect()
                    } else {
                        Vec::new()
                    },
                    ..line(AdminKind::History)
                },
            );
        }
        push(
            AdminRow::NewDatabase,
            AdminLine {
                enabled: self.draft.is_none(),
                ..line(AdminKind::NewDatabase)
            },
        );
        if let Some(draft) = self.draft.as_ref().filter(|dr| dr.server == s.server) {
            form_lines(draft, d, &mut push);
        }
    }

    /// What the control `act` on the line `target` does; the model event it
    /// stands for, if it sends one.
    pub fn act(&mut self, target: &AdminRef, act: Act, view: &ViewState) -> Option<Ev> {
        let server = target.server.clone();
        match (&target.row, act) {
            (AdminRow::Server, Act::Refresh) => Some(Ev::ServerDatabasesRequested { server }),
            (AdminRow::Server, Act::AddFolder) => {
                Some(Ev::FolderWizardOpened { server, edit: None })
            }
            (AdminRow::Root(database, root), Act::EditFolder) => Some(Ev::FolderWizardOpened {
                server,
                edit: Some(FolderWizardTarget {
                    database: database.clone(),
                    root: *root,
                }),
            }),
            (AdminRow::GlobalPattern(index), Act::Remove) => Some(Ev::ServerGlobalExcludeRemoved {
                server,
                index: *index,
            }),
            (AdminRow::PublicUrl, Act::Edited(url)) => {
                Some(Ev::AdminPublicUrlEdited { server, url })
            }
            (AdminRow::PublicUrl, Act::Add(url)) => Some(Ev::AdminPublicUrlSet { server, url }),
            (AdminRow::GlobalTools, Act::Edited(text)) => {
                Some(Ev::ServerGlobalExcludeTextEdited { server, text })
            }
            (AdminRow::GlobalTools, Act::Add(pattern)) => {
                Some(Ev::ServerGlobalExcludeAdded { server, pattern })
            }
            (AdminRow::GlobalTools, Act::Preset) => {
                Some(Ev::ServerGlobalExcludePresetAdded { server })
            }
            (AdminRow::GlobalTools, Act::UpdateAll) => {
                Some(Ev::ServerGlobalExcludeUpdateAllRequested { server })
            }
            (AdminRow::Database(name), Act::Edit) => {
                let db = server_of(view, &server)?
                    .databases
                    .databases
                    .iter()
                    .find(|d| d.spec.name == *name)
                    .filter(|d| editable_database(d))?;
                if self.draft.is_some() {
                    return None;
                }
                self.draft = Some(AdminDraft::edit(&server, db));
                None
            }
            (AdminRow::Database(name), Act::Delete) => Some(Ev::ServerDatabaseDeleteRequested {
                server,
                name: name.clone(),
            }),
            (AdminRow::DeleteConfirm(_), Act::Confirm) => {
                Some(Ev::ServerDatabaseDeleteConfirmed { server })
            }
            (AdminRow::DeleteConfirm(_), Act::Keep) => {
                Some(Ev::ServerDatabaseDeleteCancelled { server })
            }
            (AdminRow::Update(database), Act::UpdateNow) => Some(Ev::ServerUpdateTriggered {
                server,
                database: database.clone(),
            }),
            (AdminRow::Update(database), Act::Stop) => {
                let u = server_of(view, &server)?
                    .databases
                    .databases
                    .iter()
                    .find(|d| d.spec.name == *database)?
                    .update
                    .clone();
                let stop = Ev::ServerUpdateStopRequested {
                    server: server.clone(),
                    database: database.clone(),
                };
                match stop_decision(
                    u.can_stop,
                    u.stop_needs_confirmation,
                    (server, database.clone()),
                    database,
                    stop,
                ) {
                    StopStep::Now(event) => Some(event),
                    StopStep::Confirm { target, .. } => {
                        self.pending_stop = Some(PendingStop {
                            server: target.0,
                            name: target.1,
                        });
                        None
                    }
                    StopStep::Nothing => None,
                }
            }
            (AdminRow::Update(database), Act::Confirm) => {
                let asked = self.pending_stop.take()?;
                if asked.server != server || asked.name != *database {
                    return None;
                }
                let u = &server_of(view, &server)?
                    .databases
                    .databases
                    .iter()
                    .find(|d| d.spec.name == *database)?
                    .update;
                confirmed_stop_if(
                    u.can_stop,
                    u.stop_needs_confirmation,
                    Ev::ServerUpdateStopRequested {
                        server,
                        database: database.clone(),
                    },
                )
            }
            (AdminRow::Update(_), Act::Keep) => {
                self.pending_stop = None;
                None
            }
            (AdminRow::History(database), Act::ToggleHistory) => {
                let key = HistoryKey {
                    server: server.clone(),
                    name: database.clone(),
                };
                if self.history_open.remove(&key).is_some() {
                    None
                } else {
                    self.history_open.insert(key, false);
                    Some(Ev::ServerUpdateHistoryRequested {
                        server,
                        database: database.clone(),
                    })
                }
            }
            (AdminRow::NewDatabase, Act::New) => {
                self.draft = Some(AdminDraft::new(&server));
                None
            }
            (row, act) => self.form_act(&server, row, act, view),
        }
    }

    fn form_act(&mut self, server: &str, row: &AdminRow, act: Act, view: &ViewState) -> Option<Ev> {
        if matches!((row, &act), (AdminRow::FormTools, Act::Cancel)) {
            self.draft = None;
            return None;
        }
        let draft = self.draft.as_mut().filter(|d| d.server == server)?;
        // a managed definition keeps its fields; a managed schedule its own
        let schedule_row = matches!(row, AdminRow::FormSchedule);
        if (draft.locked && !schedule_row && !matches!(row, AdminRow::FormTools))
            || (draft.schedule_locked && schedule_row)
            || (draft.locked && matches!((row, &act), (AdminRow::FormTools, Act::AddRoot)))
        {
            return None;
        }
        match (row, act) {
            (AdminRow::FormTransform, Act::Chosen(i)) => {
                draft.transform = *TRANSFORM_CHOICES.get(i)?
            }
            (AdminRow::FormTransform, Act::Edited(t)) => draft.transform_custom = t,
            (AdminRow::FormName, Act::Edited(t)) => draft.name = t,
            (AdminRow::FormSchedule, Act::Edited(t)) => draft.schedule = t,
            (AdminRow::FormOneFilesystem, Act::Toggled(v)) => draft.one_filesystem = v,
            (AdminRow::FormScan(r), Act::Edited(t)) => draft.roots.get_mut(*r)?.scan_path = t,
            (AdminRow::FormScan(r), Act::Remove) => {
                if *r < draft.roots.len() {
                    draft.roots.remove(*r);
                }
            }
            (AdminRow::FormPublished(r), Act::Edited(t)) => {
                draft.roots.get_mut(*r)?.published_path = t
            }
            (AdminRow::FormGlobal(r), Act::Toggled(v)) => {
                draft.roots.get_mut(*r)?.global_exclude = v
            }
            (AdminRow::FormExclude(r, i), Act::Edited(t)) => {
                *draft.roots.get_mut(*r)?.exclude.get_mut(*i)? = t
            }
            (AdminRow::FormExclude(r, i), Act::Remove) => {
                let list = &mut draft.roots.get_mut(*r)?.exclude;
                if *i < list.len() {
                    list.remove(*i);
                }
            }
            (AdminRow::FormRootTools(r), Act::Edited(t)) => draft.roots.get_mut(*r)?.add_text = t,
            (AdminRow::FormRootTools(r), Act::Add(glob)) => {
                let glob = glob.trim().to_string();
                let root = draft.roots.get_mut(*r)?;
                if !glob.is_empty() {
                    if !root.exclude.contains(&glob) {
                        root.exclude.push(glob);
                    }
                    root.add_text.clear();
                }
            }
            (AdminRow::FormTools, Act::AddRoot) => draft.roots.push(DraftRoot::empty()),
            (AdminRow::FormTools, Act::Save) => {
                if draft.saving {
                    return None;
                }
                draft.saving = true;
                draft.saved_base = server_of(view, server).map_or(0, |s| s.databases.saved);
                let spec = draft.spec();
                let server = draft.server.clone();
                return Some(if draft.editing.is_some() {
                    Ev::ServerDatabaseReplaced { server, spec }
                } else {
                    Ev::ServerDatabaseCreated { server, spec }
                });
            }
            _ => {}
        }
        None
    }
}

fn form_lines(
    draft: &AdminDraft,
    d: &ServerDatabasesView,
    push: &mut impl FnMut(AdminRow, AdminLine),
) {
    let errors = &d.field_errors;
    push(
        AdminRow::FormHeader,
        AdminLine {
            text: database_form_title(draft.editing.as_deref()),
            ..line(AdminKind::FormHeader)
        },
    );
    push(
        AdminRow::FormName,
        AdminLine {
            text: draft.name.clone(),
            error: problem_text(errors, "name"),
            enabled: draft.editing.is_none(),
            ..line(AdminKind::FormName)
        },
    );
    let free = !draft.locked;
    push(
        AdminRow::FormSchedule,
        AdminLine {
            text: draft.schedule.clone(),
            error: problem_text(errors, "schedule"),
            note: message_text(&Message::plain("settings-databases-schedule-help")),
            reason: draft.schedule_reason.clone(),
            enabled: !draft.schedule_locked,
            ..line(AdminKind::FormSchedule)
        },
    );
    push(
        AdminRow::FormTransform,
        AdminLine {
            text: draft.transform_custom.clone(),
            error: problem_text(errors, "transform"),
            choices: transform_choice_labels(&TRANSFORM_CHOICES),
            custom_id_shown: draft.transform == TransformPreset::Custom,
            choice: transform_index(&TRANSFORM_CHOICES, draft.transform),
            enabled: free,
            ..line(AdminKind::FormTransform)
        },
    );
    push(
        AdminRow::FormOneFilesystem,
        AdminLine {
            checked: draft.one_filesystem,
            enabled: free,
            ..line(AdminKind::FormOneFilesystem)
        },
    );
    for (r, root) in draft.roots.iter().enumerate() {
        push(
            AdminRow::FormScan(r),
            AdminLine {
                text: root.scan_path.clone(),
                error: problem_text(errors, &format!("roots[{r}].scan_path")),
                enabled: free,
                ..line(AdminKind::FormScan)
            },
        );
        push(
            AdminRow::FormPublished(r),
            AdminLine {
                text: root.published_path.clone(),
                error: problem_text(errors, &format!("roots[{r}].published_path")),
                note: message_text(&Message::plain("settings-databases-published-path-help")),
                enabled: free,
                ..line(AdminKind::FormPublished)
            },
        );
        push(
            AdminRow::FormGlobal(r),
            AdminLine {
                checked: root.global_exclude,
                enabled: free,
                ..line(AdminKind::FormGlobal)
            },
        );
        for (i, glob) in root.exclude.iter().enumerate() {
            push(
                AdminRow::FormExclude(r, i),
                AdminLine {
                    text: glob.clone(),
                    enabled: free,
                    ..line(AdminKind::FormExclude)
                },
            );
        }
        push(
            AdminRow::FormRootTools(r),
            AdminLine {
                text: root.add_text.clone(),
                error: problem_text(errors, &format!("roots[{r}].exclude")),
                note: message_text(&Message::plain("settings-databases-exclude-help")),
                enabled: free,
                ..line(AdminKind::FormRootTools)
            },
        );
    }
    let known = draft.field_names();
    let rest: Vec<String> = errors
        .iter()
        .filter(|p| !known.contains(&p.field))
        .map(|p| {
            if p.field.is_empty() {
                p.problem.clone()
            } else {
                format!("{}: {}", p.field, p.problem)
            }
        })
        .collect();
    push(
        AdminRow::FormTools,
        AdminLine {
            error: rest.join("\n"),
            enabled: !draft.saving,
            enabled_extra: free,
            ..line(AdminKind::FormTools)
        },
    );
}
