//! Server administration, Databases part (Admin only): the Server's
//! Databases with their Roots (Scan path and Published path), Transform and
//! schedule, triggering an Update and its progress, the Update history with
//! errors, and the suggested Remap rules of each Database.
//!
//! Endpoints (host side, all Admin-only): `GET /api/v1/admin/databases`
//! (`[{name, transform, one_filesystem, schedule, roots: [{scan_path,
//! published_path, exclude, global_exclude}], remap_suggestions: [{from, to}], managed_by:
//! "seed"|"env"|null, schedule_managed_by: "seed"|"env"|null}]`), `POST /api/v1/admin/databases` and `PUT
//! /api/v1/admin/databases/{name}` with `{name, transform, one_filesystem,
//! schedule, roots}`, `DELETE /api/v1/admin/databases/{name}`, `GET
//! /api/v1/databases` (`update_state`, `last_updated`, `entries` for the
//! progress), `POST /api/v1/admin/databases/{name}/update` (202
//! `{state}`), `GET /api/v1/admin/databases/{name}/updates` and `PUT
//! /api/v1/admin/databases/{name}/remap-suggestions` with `{rules}`. A 400
//! `invalid_database` carries field problems; the host answers it with
//! `AdminOutcome::Rejected`.
//!
//! The Server's Global exclusions: `GET /api/v1/admin/exclude` and `PUT
//! /api/v1/admin/exclude` with `{patterns}` (both answer `{patterns,
//! managed_by}`); a 400 `invalid_exclude` carries one problem per pattern
//! (`patterns[2]`) and a 409 `exclude_managed` means the seed file or an
//! environment variable manages the list. Each Root of a definition carries
//! `global_exclude` (whether the list applies to it).
//!
//! A Database that the seed file or an environment variable defines
//! (`managed_by`) is overwritten on every restart, so its definition is
//! read-only here, with the reason; its Updates and suggested Remap rules
//! are not defined by the seed and stay editable. So does its schedule,
//! unless the seed or environment states one (`schedule_managed_by`): then
//! a schedule-only change is accepted, and refused otherwise.
//!
//! Which control sends what: opening the section or "Refresh"
//! `ServerDatabasesRequested`; the add form `ServerDatabaseCreated`; the
//! edit form `ServerDatabaseReplaced`; a row's delete button
//! `ServerDatabaseDeleteRequested`, then `ServerDatabaseDeleteConfirmed` /
//! `ServerDatabaseDeleteCancelled`; "Update now" `ServerUpdateTriggered`;
//! the host's progress timer (while any Database is updating)
//! `ServerUpdateProgressRequested`; the history panel
//! `ServerUpdateHistoryRequested`; the suggested Remap rules editor
//! `ServerRemapSuggestionsSet`. The Global exclusions block: the add field
//! `ServerGlobalExcludeTextEdited` and `ServerGlobalExcludeAdded`, a pattern's
//! Remove `ServerGlobalExcludeRemoved`, "Add common development folders"
//! `ServerGlobalExcludePresetAdded`, "Update all now"
//! `ServerGlobalExcludeUpdateAllRequested`. An ending Update
//! (`ServerUpdateFinished`) asks for the status and the Database's history.

use super::closing::FormDraft;
use super::exclusions::{self, GlobalExclusionsView};
use super::managed::ManagedBy;
use super::web_links::prefix_key;
use super::{AdminFailure, AdminOutcome};
use crate::message::Message;
use crate::update_control::{
    ProgressReport, UpdateAccess, UpdateControl, UpdateField, UpdateOutcome, UpdateRowView,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

impl ManagedBy {
    pub(super) fn database_reason(self) -> Message {
        self.reason(
            "settings-databases-managed-seed",
            "settings-databases-managed-env",
        )
    }

    pub(super) fn schedule_reason(self) -> Message {
        self.reason(
            "settings-databases-schedule-managed-seed",
            "settings-databases-schedule-managed-env",
        )
    }
}

/// A Root as the Server stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerRootSpec {
    /// The path the indexer reads.
    pub scan_path: String,
    /// The path shown to Users.
    pub published_path: String,
    /// Exclusion globs.
    pub exclude: Vec<String>,
    /// Whether the Server's Global exclusions apply to this Root.
    pub global_exclude: bool,
}

/// The Server's Global exclusion list and what manages it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerGlobalExclusions {
    /// The patterns in order.
    pub patterns: Vec<String>,
    /// What manages the list (the seed file or an environment variable), if
    /// anything.
    pub managed_by: Option<ManagedBy>,
}

/// The Global exclusions block at the top of the Databases part: the shape
/// of the local block (`block`) plus what only the Server has.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ServerGlobalExclusionsView {
    /// The block as the local one renders: `error` is why the last pattern
    /// was refused (here by the core check or by the Server's 400) or the
    /// call failed; `add_text` is kept while it shows.
    pub block: GlobalExclusionsView,
    /// What the Server's problem with a listed pattern is, aligned with
    /// `block.patterns`.
    pub pattern_errors: Vec<Option<String>>,
    /// What manages the list, if anything.
    pub managed_by: Option<ManagedBy>,
    /// Why the list is read-only (`settings-global-exclusions-managed-seed|env`).
    pub managed_reason: Option<Message>,
    /// The list is not to be edited: managed, or not read yet.
    pub read_only: bool,
    /// The Server has told the list (until then the controls are inert).
    pub loaded: bool,
}

/// A Database definition as sent to and listed by the Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerDatabaseSpec {
    /// The Database's name.
    pub name: String,
    /// A resolved Transform ID, `None` for none.
    pub transform: Option<String>,
    /// Stay on one filesystem while scanning.
    pub one_filesystem: bool,
    /// The Update schedule as written (`every 6h`, a cron expression).
    pub schedule: Option<String>,
    /// The Roots.
    pub roots: Vec<ServerRootSpec>,
}

/// A suggested Remap rule: a prefix of a Published path and where clients
/// might reach the same files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerRemapSuggestion {
    /// The Published path prefix.
    pub from: String,
    /// The suggested target.
    pub to: String,
}

/// A Database as the Admin endpoint lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerDatabase {
    /// Its definition.
    pub spec: ServerDatabaseSpec,
    /// What manages the definition (Roots, Transform, options), if anything.
    pub managed_by: Option<ManagedBy>,
    /// What manages the schedule, if anything: a seed that does not state
    /// one leaves it to the Admin.
    pub schedule_managed_by: Option<ManagedBy>,
    /// The suggested Remap rules.
    pub remap_suggestions: Vec<ServerRemapSuggestion>,
}

/// Where a Database stands with its Updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ServerUpdateState {
    /// Nothing is running.
    Idle,
    /// An Update waits for a free slot.
    Queued,
    /// An Update is running.
    Running,
    /// The last Update failed.
    Failed,
    /// The Database has no Index yet.
    NeverUpdated,
    /// The Index file exists but cannot be read.
    Unreadable,
}

impl ServerUpdateState {
    /// The `update_state` / `state` of the Server's responses.
    pub fn from_wire(text: &str) -> Option<ServerUpdateState> {
        match text {
            "idle" => Some(ServerUpdateState::Idle),
            "queued" => Some(ServerUpdateState::Queued),
            "running" => Some(ServerUpdateState::Running),
            "failed" => Some(ServerUpdateState::Failed),
            "never_updated" => Some(ServerUpdateState::NeverUpdated),
            "unreadable" => Some(ServerUpdateState::Unreadable),
            _ => None,
        }
    }

    /// An Update is queued or running.
    pub fn is_updating(self) -> bool {
        matches!(self, ServerUpdateState::Queued | ServerUpdateState::Running)
    }
}

/// The Update side of a Database, from the Databases list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerDatabaseStatus {
    /// The Database.
    pub name: String,
    /// Its Update state.
    pub state: ServerUpdateState,
    /// When the last Update finished (clock seconds).
    pub last_updated: Option<u64>,
    /// Entries in the Index.
    pub entries: u64,
    /// The running Update's newest snapshot, for an unrestricted viewer
    /// (`update_progress`); its clock is when the answer came.
    #[cfg_attr(feature = "json", serde(default))]
    pub progress: Option<ProgressReport>,
}

/// A path the scan could not read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerPathProblem {
    /// The path.
    pub path: String,
    /// What went wrong.
    pub message: String,
}

/// How an Update ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ServerUpdateOutcome {
    /// A new Index version was made.
    Succeeded {
        /// Entries in it.
        entries: u64,
        /// Paths that could not be read (all of them, not only `errors`).
        error_count: u64,
        /// Directories the Exclusions skipped (0 when the Server did not say).
        #[cfg_attr(feature = "json", serde(default))]
        excluded_dirs: u64,
        /// The first of them.
        errors: Vec<ServerPathProblem>,
    },
    /// The Update failed and the previous Index version stays.
    Failed {
        /// Why.
        why: String,
    },
}

/// What started an Update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ServerUpdateTrigger {
    /// The Admin asked for it.
    Manual,
    /// The Database's schedule did.
    Schedule,
}

impl ServerUpdateTrigger {
    /// The `trigger` of the Server's history; an unknown value reads as
    /// manual, as the Server does.
    pub fn from_wire(text: &str) -> ServerUpdateTrigger {
        match text {
            "schedule" => ServerUpdateTrigger::Schedule,
            _ => ServerUpdateTrigger::Manual,
        }
    }
}

/// One finished Update.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerUpdateRecord {
    /// Clock seconds when it started.
    pub started: u64,
    /// Clock seconds when it finished.
    pub finished: u64,
    /// How long it took.
    pub duration_ms: u64,
    /// What started it.
    pub trigger: ServerUpdateTrigger,
    /// How it ended.
    pub outcome: ServerUpdateOutcome,
    /// The stored Error list is this Update's (absent from an older Server).
    #[cfg_attr(feature = "json", serde(default))]
    pub error_list: bool,
}

/// A problem with one submitted field.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerFieldProblem {
    /// The field (`schedule`, `roots[0].scan_path`).
    pub field: String,
    /// What is wrong with it.
    pub problem: String,
}

/// A call to the Databases endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ServerDatabaseAction {
    /// `GET /api/v1/admin/databases`. Answered with
    /// `AdminOutcome::ServerDatabases`.
    List,
    /// `GET /api/v1/admin/exclude`. Answered with
    /// `AdminOutcome::ServerExclusions`.
    GetExclude,
    /// `PUT /api/v1/admin/exclude` with `{patterns}`: the whole list.
    /// Answered with `AdminOutcome::ServerExclusions`; a 400
    /// `invalid_exclude` with `AdminOutcome::Rejected`.
    SetExclude(Vec<String>),
    /// `GET /api/v1/databases`. Answered with
    /// `AdminOutcome::ServerDatabaseStatuses`.
    Status,
    /// `POST /api/v1/admin/databases`.
    Create(ServerDatabaseSpec),
    /// `PUT /api/v1/admin/databases/{name}`.
    Replace(ServerDatabaseSpec),
    /// `DELETE /api/v1/admin/databases/{name}`.
    Delete {
        /// The Database.
        name: String,
    },
    /// `POST /api/v1/admin/databases/{name}/update`. Answered with
    /// `AdminOutcome::UpdateStarted`.
    TriggerUpdate {
        /// The Database.
        name: String,
    },
    /// `DELETE /api/v1/admin/databases/{name}/update`: stop a running or
    /// queued Update (202; 409 `not_running` otherwise). Answered with
    /// `AdminOutcome::Done`.
    StopUpdate {
        /// The Database.
        name: String,
    },
    /// `GET /api/v1/admin/databases/{name}/updates`. Answered with
    /// `AdminOutcome::ServerUpdateHistory`.
    History {
        /// The Database.
        name: String,
    },
    /// `PUT /api/v1/admin/databases/{name}/remap-suggestions` with `{rules}`.
    SetRemapSuggestions {
        /// The Database.
        name: String,
        /// All the rules.
        rules: Vec<ServerRemapSuggestion>,
    },
}

/// A finished Update in the history.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ServerUpdateRecordView {
    /// Clock seconds when it started.
    pub started: u64,
    /// Clock seconds when it finished.
    pub finished: u64,
    /// How long it took.
    pub duration_ms: u64,
    /// What started it.
    pub trigger: ServerUpdateTrigger,
    /// It made a new Index version.
    pub succeeded: bool,
    /// Entries in the new Index version.
    pub entries: Option<u64>,
    /// How many paths could not be read.
    pub error_count: u64,
    /// Directories the Exclusions skipped (0 for a failed Update).
    pub excluded_dirs: u64,
    /// The first of them.
    pub errors: Vec<ServerPathProblem>,
    /// Why a failed Update failed.
    pub failure: Option<String>,
    /// The stored Error list is this Update's.
    pub error_list: bool,
}

/// A Database row of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ServerDatabaseView {
    /// Its definition (the name is `spec.name`).
    pub spec: ServerDatabaseSpec,
    /// What manages the definition, if anything.
    pub managed_by: Option<ManagedBy>,
    /// Why the definition is read-only (`settings-databases-managed-seed`,
    /// `settings-databases-managed-env`).
    pub managed_reason: Option<Message>,
    /// The definition (and the delete button) is read-only.
    pub read_only: bool,
    /// What manages the schedule, if anything.
    pub schedule_managed_by: Option<ManagedBy>,
    /// Why the schedule is read-only
    /// (`settings-databases-schedule-managed-seed|env`).
    pub schedule_managed_reason: Option<Message>,
    /// The schedule is read-only; when it is not, a schedule-only change is
    /// accepted even while the rest of the definition is read-only.
    pub schedule_read_only: bool,
    /// Its Update state, once the status is known.
    pub state: Option<ServerUpdateState>,
    /// When the last Update finished.
    pub last_updated: Option<u64>,
    /// Entries in its Index.
    pub entries: Option<u64>,
    /// The compact line and the Admin's controls for its Update (a line
    /// means an Update is queued or running; `can_start` is "Update now").
    pub update: UpdateRowView,
    /// The detailed Update progress; empty while idle.
    pub update_details: Vec<UpdateField>,
    /// The finished Updates, newest first, as last read.
    pub history: Vec<ServerUpdateRecordView>,
    /// The suggested Remap rules.
    pub remap_suggestions: Vec<ServerRemapSuggestion>,
    /// What the editor of those holds (`ServerRemapSuggestionsEdited`), until
    /// it is saved, discarded or the stored rules again: the host's editor
    /// shows it instead of `remap_suggestions`. It has what others changed in
    /// the stored rules meanwhile.
    pub remap_draft: Option<Vec<ServerRemapSuggestion>>,
    /// Why those were not saved (`settings-databases-error-remap`,
    /// `settings-admin-error-*`), shown in their editor.
    pub remap_error: Option<Message>,
    /// What the Server found wrong with them, shown in their editor.
    pub remap_problems: Vec<ServerFieldProblem>,
    /// Which refusal that is: it grows with each one (0 when there is none),
    /// so that the same reason told again can be shown again.
    pub remap_refused: u64,
}

/// The inline Database form as its host holds it (`ServerDatabaseFormEdited`):
/// what its Save would send.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerDatabaseForm {
    /// The form edits a listed Database (`ServerDatabaseReplaced`), rather
    /// than making a new one.
    pub replaces: bool,
    /// The definition; a pattern still in a Root's add field belongs in its
    /// `exclude`.
    pub spec: ServerDatabaseSpec,
}

impl ServerDatabaseForm {
    /// Something was typed in or chosen: anything a new form does not open
    /// with, any change in an edit.
    fn has_content(&self, listed: Option<&ServerDatabaseSpec>) -> bool {
        if self.replaces {
            return listed != Some(&self.spec);
        }
        let typed = |s: &str| !s.trim().is_empty();
        typed(&self.spec.name)
            || self.spec.schedule.as_deref().is_some_and(typed)
            || self.spec.transform.is_some()
            || !self.spec.one_filesystem
            || self.spec.roots.iter().any(|r| {
                typed(&r.scan_path)
                    || typed(&r.published_path)
                    || !r.exclude.is_empty()
                    || !r.global_exclude
            })
    }
}

/// The Databases part of the section, for one Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ServerDatabasesView {
    /// The Global exclusions block.
    pub global_exclusions: ServerGlobalExclusionsView,
    /// The Databases.
    pub databases: Vec<ServerDatabaseView>,
    /// The Databases are being listed.
    pub loading: bool,
    /// Why the last call failed or was refused (`settings-admin-error-*`,
    /// `settings-databases-managed-*`, `settings-databases-error-name`).
    pub error: Option<Message>,
    /// What the Server found wrong with the submitted definition (the
    /// Database form).
    pub field_errors: Vec<ServerFieldProblem>,
    /// The Database whose deletion awaits the Admin's confirmation.
    pub pending_delete: Option<String>,
    /// How many creates and replaces the Server has accepted so far: the
    /// form is done when this grows after its Save.
    pub saved: u64,
    /// The inline form the window holds: the host closes its form when this
    /// goes.
    pub form: Option<ServerDatabaseForm>,
}

/// Suggested Remap rules as edited.
struct RemapDraft {
    /// The stored rules `rules` is an edit of.
    base: Vec<ServerRemapSuggestion>,
    rules: Vec<ServerRemapSuggestion>,
    error: Option<Message>,
    problems: Vec<ServerFieldProblem>,
    refused: u64,
}

impl RemapDraft {
    fn new(base: Vec<ServerRemapSuggestion>) -> RemapDraft {
        RemapDraft {
            rules: base.clone(),
            base,
            error: None,
            problems: Vec::new(),
            refused: 0,
        }
    }

    fn clear_refusal(&mut self) {
        self.error = None;
        self.problems.clear();
        self.refused = 0;
    }
}

/// A rule added and not typed in: it is not sent and nothing is pending for it.
fn blank(rule: &ServerRemapSuggestion) -> bool {
    rule.from.trim().is_empty() && rule.to.trim().is_empty()
}

fn filled(rules: &[ServerRemapSuggestion]) -> Vec<ServerRemapSuggestion> {
    rules.iter().filter(|r| !blank(r)).cloned().collect()
}

/// For each rule of `base`, the rule of `other` that is it: the same, else one
/// with its prefix, else one with its target.
fn matches(base: &[ServerRemapSuggestion], other: &[ServerRemapSuggestion]) -> Vec<Option<usize>> {
    type Same = fn(&ServerRemapSuggestion, &ServerRemapSuggestion) -> bool;
    let passes: [Same; 3] = [
        |a, b| a == b,
        |a, b| !a.from.is_empty() && a.from == b.from,
        |a, b| !a.to.is_empty() && a.to == b.to,
    ];
    let mut found = vec![None; base.len()];
    let mut used = vec![false; other.len()];
    for same in passes {
        for (i, rule) in base.iter().enumerate() {
            if found[i].is_some() {
                continue;
            }
            if let Some(j) = (0..other.len()).find(|&j| !used[j] && same(rule, &other[j])) {
                found[i] = Some(j);
                used[j] = true;
            }
        }
    }
    found
}

/// `mine`, an edit of `base`, on top of `theirs`: what someone else did to
/// other rules stays, a rule changed on both sides is the user's. The rows
/// stay in the editor's order and the others' new ones follow, so that
/// nothing being typed moves. A prefix is remapped once: a rule the user
/// changed or added takes the place of another with its prefix.
fn merged(
    base: &[ServerRemapSuggestion],
    mine: &[ServerRemapSuggestion],
    theirs: &[ServerRemapSuggestion],
) -> Vec<ServerRemapSuggestion> {
    if theirs == base {
        return mine.to_vec();
    }
    // nothing of the user's but rows not typed in: theirs, then those
    if filled(mine) == base {
        let blanks = mine.iter().filter(|r| blank(r));
        return theirs.iter().chain(blanks).cloned().collect();
    }
    let in_mine = matches(base, mine);
    let in_theirs = matches(base, theirs);
    // (whether the user changed or added it, the rule)
    let mut out: Vec<(bool, &ServerRemapSuggestion)> = Vec::new();
    for (j, rule) in mine.iter().enumerate() {
        match in_mine.iter().position(|m| *m == Some(j)) {
            Some(i) if *rule == base[i] => {
                // unchanged here: as it is there, or gone
                out.extend(in_theirs[i].map(|t| (false, &theirs[t])));
            }
            _ => out.push((true, rule)),
        }
    }
    let new_there = (0..theirs.len()).filter(|t| !in_theirs.contains(&Some(*t)));
    out.extend(new_there.map(|t| (false, &theirs[t])));
    let key = |r: &ServerRemapSuggestion| {
        prefix_key(&r.from).unwrap_or_else(|| r.from.trim().to_string())
    };
    let taken: BTreeSet<String> = out
        .iter()
        .filter(|(own, r)| *own && !r.from.trim().is_empty())
        .map(|(_, r)| key(r))
        .collect();
    out.into_iter()
        .filter(|(own, r)| *own || !taken.contains(&key(r)))
        .map(|(_, r)| r.clone())
        .collect()
}

/// A problem the Server found with `rules[i]` of the list sent, named by that
/// rule's prefix: the editor's rows may be others (a blank one above, a merge).
fn of_its_rule(
    mut problem: ServerFieldProblem,
    sent: &[ServerRemapSuggestion],
) -> ServerFieldProblem {
    let rule = problem
        .field
        .strip_prefix("rules[")
        .and_then(|rest| rest.split_once(']'))
        .and_then(|(i, _)| sent.get(i.parse::<usize>().ok()?));
    if let Some(rule) = rule {
        problem.field = rule.from.clone();
    }
    problem
}

struct DatabaseCache {
    listed: Option<ServerDatabase>,
    status: Option<ServerDatabaseStatus>,
    history: Vec<ServerUpdateRecord>,
    /// Update progress and controls; only Admins administer, so Admin access.
    control: UpdateControl,
    /// A status read saw the last Update end and asked for the history: the
    /// finish event must not ask again. Cleared when a new Update is seen.
    history_asked_for_end: bool,
}

impl Default for DatabaseCache {
    fn default() -> DatabaseCache {
        DatabaseCache {
            listed: None,
            status: None,
            history: Vec::new(),
            control: UpdateControl::new(UpdateAccess::ServerAdmin),
            history_asked_for_end: false,
        }
    }
}

#[derive(Default)]
pub(super) struct DatabasesState {
    exclusions: Option<ServerGlobalExclusions>,
    /// Problems with the listed patterns, by pattern.
    exclude_row_errors: BTreeMap<String, String>,
    exclude_error: Option<Message>,
    /// `exclude_error` is about the pattern in the add field (editing the
    /// field clears it), not about the list or a call.
    exclude_error_is_about_add: bool,
    exclude_add_text: String,
    /// The change sent and not answered yet.
    exclude_saving: Option<SavingExclusions>,
    databases: BTreeMap<String, DatabaseCache>,
    /// Registration order of the last listing.
    order: Vec<String>,
    loading: bool,
    /// The Databases were listed at least once.
    listed: bool,
    error: Option<Message>,
    field_errors: Vec<ServerFieldProblem>,
    pending_delete: Option<String>,
    saved: u64,
    form: Option<FormDraft<ServerDatabaseForm, ServerDatabaseAction>>,
    /// Why the form was refused; unlike `error` it stays while the form does.
    form_error: Option<Message>,
    /// The suggested Remap rules as edited, by Database.
    remap_drafts: BTreeMap<String, RemapDraft>,
    /// How many suggested Remap rules were refused so far.
    remap_refusals: u64,
    /// The suggested Remap rules last sent and not answered, by Database.
    remap_sent: BTreeMap<String, Vec<ServerRemapSuggestion>>,
    /// The latest event clock seen (a poll or a detail).
    clock: Option<SystemTime>,
}

/// A `SetExclude` on its way.
struct SavingExclusions {
    /// The list sent.
    list: Vec<String>,
    /// The pattern the change added, if it was an add.
    added: Option<String>,
}

type Action = ServerDatabaseAction;

impl DatabasesState {
    pub(super) fn view(&self) -> ServerDatabasesView {
        let managed_by = self.exclusions.as_ref().and_then(|e| e.managed_by);
        let loaded = self.exclusions.is_some();
        let patterns = self
            .exclusions
            .as_ref()
            .map(|e| e.patterns.clone())
            .unwrap_or_default();
        ServerDatabasesView {
            global_exclusions: ServerGlobalExclusionsView {
                pattern_errors: patterns
                    .iter()
                    .map(|p| self.exclude_row_errors.get(p).cloned())
                    .collect(),
                block: GlobalExclusionsView {
                    patterns,
                    error: self.exclude_error.clone(),
                    add_text: self.exclude_add_text.clone(),
                    hint: Message::plain("settings-global-exclusions-hint"),
                    update_all_enabled: self.update_all_enabled(),
                },
                managed_by,
                managed_reason: managed_by.map(ManagedBy::exclude_reason),
                read_only: managed_by.is_some() || !loaded,
                loaded,
            },
            databases: self
                .order
                .iter()
                .filter_map(|n| self.databases.get(n))
                .filter_map(|e| {
                    let listed = e.listed.as_ref()?;
                    let state = e.status.as_ref().map(|s| s.state);
                    let draft = self.remap_drafts.get(&listed.spec.name);
                    Some(ServerDatabaseView {
                        spec: listed.spec.clone(),
                        managed_by: listed.managed_by,
                        managed_reason: listed.managed_by.map(ManagedBy::database_reason),
                        read_only: listed.managed_by.is_some(),
                        schedule_managed_by: listed.schedule_managed_by,
                        schedule_managed_reason: listed
                            .schedule_managed_by
                            .map(ManagedBy::schedule_reason),
                        schedule_read_only: listed.schedule_managed_by.is_some(),
                        state,
                        last_updated: e.status.as_ref().and_then(|s| s.last_updated),
                        entries: e.status.as_ref().map(|s| s.entries),
                        update: e.control.row_view(),
                        update_details: e.control.details(),
                        history: e.history.iter().map(record_view).collect(),
                        remap_suggestions: listed.remap_suggestions.clone(),
                        remap_draft: draft.map(|d| d.rules.clone()),
                        remap_error: draft.and_then(|d| d.error.clone()),
                        remap_problems: draft.map(|d| d.problems.clone()).unwrap_or_default(),
                        remap_refused: draft.map_or(0, |d| d.refused),
                    })
                })
                .collect(),
            loading: self.loading,
            error: self.error.clone().or_else(|| self.form_error.clone()),
            field_errors: self.field_errors.clone(),
            pending_delete: self.pending_delete.clone(),
            saved: self.saved,
            form: self.form.as_ref().map(|f| f.form.clone()),
        }
    }

    /// The inline form changed; `None` when it was closed.
    pub(super) fn form_edited(&mut self, form: Option<ServerDatabaseForm>) {
        // the same form reported again: the call it was sent with still stands
        if form.is_some() && self.form.as_ref().map(|f| &f.form) == form.as_ref() {
            return;
        }
        if form.is_none() {
            self.form_error = None;
        }
        self.form = form.map(FormDraft::new);
    }

    /// The form's own Save sent `action`.
    pub(super) fn form_sent(&mut self, action: &Action) {
        if let Some(f) = &mut self.form {
            f.sent = Some(action.clone());
        }
    }

    pub(super) fn form_has_content(&self) -> bool {
        self.form.as_ref().is_some_and(|f| {
            let listed = self
                .databases
                .get(&f.form.spec.name)
                .and_then(|e| e.listed.as_ref())
                .map(|d| &d.spec);
            f.form.has_content(listed)
        })
    }

    /// Submits the form, or closes it when it is empty: the call to send, and
    /// the one whose answer a close waits for. A refused form stays.
    pub(super) fn submit_form(&mut self) -> (Option<Action>, Option<Action>) {
        if !self.form_has_content() {
            self.drop_form();
        }
        let Some(f) = &self.form else {
            return (None, None);
        };
        if let Some(sent) = &f.sent {
            return (None, Some(sent.clone()));
        }
        let form = f.form.clone();
        let action = if form.replaces {
            self.replace(form.spec)
        } else {
            self.create(form.spec)
        };
        if let Some(a) = &action {
            self.form_sent(a);
        }
        (action.clone(), action)
    }

    pub(super) fn drop_form(&mut self) {
        self.form = None;
        self.form_error = None;
    }

    /// Why a definition was not sent: the form's reason, else the section's.
    fn refuse_definition(&mut self, reason: Message) {
        if self.form.is_some() {
            self.form_error = Some(reason);
        } else {
            self.error = Some(reason);
        }
    }

    fn stored_remap(&self, name: &str) -> Option<&Vec<ServerRemapSuggestion>> {
        let listed = self.databases.get(name)?.listed.as_ref()?;
        Some(&listed.remap_suggestions)
    }

    /// The editor of a Database's suggested Remap rules changed; `None` when
    /// what it holds is to be dropped.
    pub(super) fn remap_edited(&mut self, name: &str, rules: Option<Vec<ServerRemapSuggestion>>) {
        let Some(stored) = self.stored_remap(name).cloned() else {
            return;
        };
        match rules {
            // the stored rules again: kept while others are on their way
            Some(rules) if rules != stored || self.remap_sent.contains_key(name) => {
                let draft = self
                    .remap_drafts
                    .entry(name.to_string())
                    .or_insert_with(|| RemapDraft::new(stored.clone()));
                // nothing is left that the refusal was about
                if filled(&rules) == stored {
                    draft.clear_refusal();
                }
                draft.rules = rules;
            }
            _ => self.drop_remap(name),
        }
    }

    /// Whether the edited rules of the Database are pending: they differ from
    /// the stored ones, or from those on their way.
    pub(super) fn remap_pending(&self, name: &str) -> bool {
        let Some(draft) = self.remap_drafts.get(name) else {
            return false;
        };
        let rules = filled(&draft.rules);
        self.stored_remap(name).is_some_and(|s| rules != *s)
            || self.remap_sent.get(name).is_some_and(|s| rules != *s)
    }

    /// The Databases whose edited suggested Remap rules are pending.
    pub(super) fn pending_remaps(&self) -> impl Iterator<Item = &String> {
        self.order.iter().filter(|name| self.remap_pending(name))
    }

    /// Sends a Database's edited suggested Remap rules: the call to send, and
    /// the one whose answer a close waits for. Refused ones stay.
    pub(super) fn submit_remap(&mut self, name: &str) -> (Option<Action>, Option<Action>) {
        let Some(rules) = self.remap_drafts.get(name).map(|d| filled(&d.rules)) else {
            return (None, None);
        };
        if self.remap_sent.get(name) == Some(&rules) {
            let name = name.to_string();
            return (None, Some(Action::SetRemapSuggestions { name, rules }));
        }
        let action = self.set_remap(name, rules);
        (action.clone(), action)
    }

    pub(super) fn drop_remap(&mut self, name: &str) {
        self.remap_drafts.remove(name);
    }

    /// Closes the editors of suggested Remap rules with nothing pending.
    pub(super) fn drop_empty_remaps(&mut self) {
        let empty: Vec<String> = self
            .remap_drafts
            .keys()
            .filter(|name| !self.remap_pending(name))
            .cloned()
            .collect();
        for name in empty {
            self.drop_remap(&name);
        }
    }

    /// The window closes: its host may drop the answers still out.
    pub(super) fn drop_remaps(&mut self) {
        self.remap_drafts.clear();
        self.remap_sent.clear();
    }

    /// The stored rules may have changed: the edits are put on top of them,
    /// and those that leave the stored rules, with nothing on its way, go.
    fn settle_remaps(&mut self) {
        let mut drafts = std::mem::take(&mut self.remap_drafts);
        drafts.retain(|name, draft| {
            let Some(stored) = self.stored_remap(name) else {
                return false;
            };
            let sent = self.remap_sent.get(name);
            let changed = draft.base != *stored;
            // those on their way are the user's own: nothing to put together
            if sent != Some(stored) {
                draft.rules = merged(&draft.base, &draft.rules, stored);
            }
            draft.base = stored.clone();
            // a reason stays while what was refused is there
            let refused = draft.error.is_some() || !draft.problems.is_empty();
            sent.is_some() || draft.rules != *stored || refused && !changed
        });
        self.remap_drafts = drafts;
    }

    /// The Server answered a change of suggested Remap rules.
    fn remap_responded(
        &mut self,
        name: &str,
        rules: &[ServerRemapSuggestion],
        result: Result<AdminOutcome, AdminFailure>,
    ) -> Vec<Action> {
        if self.remap_sent.get(name).is_some_and(|s| s == rules) {
            self.remap_sent.remove(name);
        }
        let done = matches!(result, Ok(AdminOutcome::Done));
        if done {
            // the Server has them now, before the list says so; what was
            // typed since was typed on top of them
            if let Some(entry) = self.databases.get_mut(name)
                && let Some(listed) = &mut entry.listed
            {
                listed.remap_suggestions = rules.to_vec();
            }
            if let Some(draft) = self.remap_drafts.get_mut(name) {
                draft.base = rules.to_vec();
                if filled(&draft.rules) == *rules && !self.remap_sent.contains_key(name) {
                    self.drop_remap(name);
                }
            }
            self.error = None;
        } else if let Some(entry) = self.databases.get(name)
            && let Some(listed) = &entry.listed
            && let Some(draft) = self.remap_drafts.get_mut(name)
            // not about the stored rules, typed back meanwhile
            && (draft.rules != listed.remap_suggestions || draft.rules == rules)
        {
            self.remap_refusals += 1;
            draft.refused = self.remap_refusals;
            match result {
                Ok(AdminOutcome::Rejected(problems)) if !problems.is_empty() => {
                    draft.problems = problems
                        .into_iter()
                        .map(|p| of_its_rule(p, rules))
                        .collect();
                }
                other => draft.error = Some(super::admin::problem(other)),
            }
        }
        self.settle_remaps();
        if done {
            vec![Action::List, Action::Status]
        } else {
            Vec::new()
        }
    }

    /// The calls that were open get no answer.
    pub(super) fn calls_lost(&mut self) {
        if let Some(f) = &mut self.form {
            f.sent = None;
        }
        self.exclude_saving = None;
        self.remap_sent.clear();
        self.settle_remaps();
    }

    /// Something is typed in the add field of the Global exclusions.
    pub(super) fn exclusion_typed(&self) -> bool {
        !self.exclude_add_text.trim().is_empty()
    }

    /// Adds what the add field holds: the call to send, and the one whose
    /// answer a close waits for. A pattern the list has already is dropped.
    pub(super) fn submit_exclusion(&mut self) -> (Option<Action>, Option<Action>) {
        let text = self.exclude_add_text.trim().to_string();
        // one change at a time: the one on its way is waited for first
        if let Some(saving) = &self.exclude_saving {
            return (None, Some(Action::SetExclude(saving.list.clone())));
        }
        if self.exclusions.is_none() {
            self.exclude_error = Some(Message::plain("settings-global-exclusions-not-loaded"));
            self.exclude_error_is_about_add = true;
            return (None, None);
        }
        if self
            .exclusions
            .as_ref()
            .is_some_and(|e| matches!(exclusions::with_pattern(&e.patterns, &text), Ok(None)))
        {
            self.discard_exclusion_text();
            return (None, None);
        }
        let action = self.exclude_added(&text);
        (action.clone(), action)
    }

    pub(super) fn discard_exclusion_text(&mut self) {
        self.exclude_add_text.clear();
        if self.exclude_error_is_about_add {
            self.exclude_error = None;
            self.exclude_error_is_about_add = false;
        }
    }

    /// Why the last call failed or was refused.
    pub(super) fn error(&self) -> Option<Message> {
        self.error.clone()
    }

    /// The Databases with their Roots in listing order; `None` until listed.
    pub(super) fn listed_roots(&self) -> Option<Vec<ServerDatabaseSpec>> {
        self.listed.then(|| {
            self.order
                .iter()
                .filter_map(|n| self.databases.get(n)?.listed.as_ref())
                .map(|d| d.spec.clone())
                .collect()
        })
    }

    /// The names of the Databases the seed file or the environment defines.
    pub(super) fn managed_names(&self) -> Vec<String> {
        self.databases
            .iter()
            .filter(|(_, d)| d.listed.as_ref().is_some_and(|l| l.managed_by.is_some()))
            .map(|(n, _)| n.clone())
            .collect()
    }

    /// The Global exclusion patterns, once read.
    pub(super) fn global_patterns(&self) -> Option<Vec<String>> {
        self.exclusions.as_ref().map(|e| e.patterns.clone())
    }

    fn managed_by(&self, name: &str) -> Option<ManagedBy> {
        self.databases.get(name)?.listed.as_ref()?.managed_by
    }

    /// Lists the Databases and their Update status.
    pub(super) fn list(&mut self) -> Vec<Action> {
        self.loading = true;
        vec![Action::List, Action::Status, Action::GetExclude]
    }

    pub(super) fn status(&mut self, now: SystemTime) -> Action {
        self.clock = Some(now);
        Action::Status
    }

    pub(super) fn create(&mut self, mut spec: ServerDatabaseSpec) -> Option<Action> {
        spec.name = spec.name.trim().to_string();
        if spec.name.is_empty() {
            self.refuse_definition(Message::plain("settings-databases-error-name"));
            return None;
        }
        self.begin();
        Some(Action::Create(spec))
    }

    pub(super) fn replace(&mut self, spec: ServerDatabaseSpec) -> Option<Action> {
        if let Some(listed) = self
            .databases
            .get(&spec.name)
            .and_then(|e| e.listed.as_ref())
        {
            let reason = if listed.spec.schedule != spec.schedule {
                listed.schedule_managed_by.map(ManagedBy::schedule_reason)
            } else {
                None
            }
            .or_else(|| {
                let same_but_schedule = ServerDatabaseSpec {
                    schedule: listed.spec.schedule.clone(),
                    ..spec.clone()
                };
                (same_but_schedule != listed.spec)
                    .then_some(listed.managed_by)
                    .flatten()
                    .map(ManagedBy::database_reason)
            });
            if let Some(reason) = reason {
                self.refuse_definition(reason);
                return None;
            }
        }
        self.begin();
        Some(Action::Replace(spec))
    }

    /// Whether the Database may be deleted; the reason is shown when not.
    fn deletable(&mut self, name: &str) -> bool {
        match self.managed_by(name) {
            Some(by) => {
                self.error = Some(by.database_reason());
                false
            }
            None => true,
        }
    }

    fn begin(&mut self) {
        self.error = None;
        self.form_error = None;
        self.field_errors.clear();
    }

    pub(super) fn delete_requested(&mut self, name: &str) {
        if self.deletable(name) {
            self.error = None;
            self.pending_delete = Some(name.to_string());
        }
    }

    pub(super) fn delete_answered(&mut self, confirmed: bool) -> Option<Action> {
        let name = self.pending_delete.take()?;
        if !confirmed || !self.deletable(&name) {
            return None;
        }
        // an open form's reason is not about this
        self.error = None;
        Some(Action::Delete { name })
    }

    /// Sends the new list. Nothing is sent before the Server has told the
    /// list, while another change is on its way, or while the seed file or an
    /// environment variable manages the list (the reason is shown).
    fn set_exclude(&mut self, list: Vec<String>, added: Option<String>) -> Option<Action> {
        if self.exclude_saving.is_some() {
            return None;
        }
        if let Some(by) = self.exclusions.as_ref()?.managed_by {
            self.exclude_error = Some(by.exclude_reason());
            self.exclude_error_is_about_add = false;
            return None;
        }
        self.exclude_error = None;
        self.exclude_error_is_about_add = false;
        self.exclude_row_errors.clear();
        self.exclude_saving = Some(SavingExclusions {
            list: list.clone(),
            added,
        });
        Some(Action::SetExclude(list))
    }

    pub(super) fn exclude_text_edited(&mut self, text: String) {
        self.exclude_add_text = text;
        if self.exclude_error_is_about_add {
            self.exclude_error = None;
            self.exclude_error_is_about_add = false;
        }
    }

    /// Adds a pattern: checked with the core function first (a refused one
    /// stays in the field with the reason); blank and repeated ones are
    /// ignored. The Server's own problems come back with its answer.
    pub(super) fn exclude_added(&mut self, pattern: &str) -> Option<Action> {
        if self.exclude_saving.is_some() {
            return None;
        }
        let current = &self.exclusions.as_ref()?.patterns;
        match exclusions::with_pattern(current, pattern) {
            Ok(None) => None,
            Ok(Some(list)) => {
                self.exclude_add_text = pattern.trim().to_string();
                self.set_exclude(list, Some(pattern.trim().to_string()))
            }
            Err(message) => {
                self.exclude_add_text = pattern.to_string();
                self.exclude_error = Some(message);
                self.exclude_error_is_about_add = true;
                None
            }
        }
    }

    pub(super) fn exclude_removed(&mut self, index: usize) -> Option<Action> {
        let mut list = self.exclusions.as_ref()?.patterns.clone();
        if index >= list.len() {
            return None;
        }
        list.remove(index);
        self.set_exclude(list, None)
    }

    pub(super) fn exclude_preset_added(&mut self) -> Option<Action> {
        let list = exclusions::with_preset(&self.exclusions.as_ref()?.patterns)?;
        self.set_exclude(list, None)
    }

    /// Takes the Server's 400 on the list sent: the problem at the added
    /// pattern becomes the add field's error, one at a listed pattern is
    /// kept for its row, any other is shown on the block.
    fn exclude_rejected(&mut self, problems: Vec<ServerFieldProblem>) {
        let Some(sent) = self.exclude_saving.take() else {
            return;
        };
        self.exclude_error = None;
        self.exclude_error_is_about_add = false;
        for p in problems {
            let index = p
                .field
                .strip_prefix("patterns[")
                .and_then(|r| r.strip_suffix(']'))
                .and_then(|n| n.parse::<usize>().ok());
            let Some(pattern) = index.and_then(|i| sent.list.get(i)).cloned() else {
                self.exclude_error = Some(super::admin::problem(Err(AdminFailure::Invalid)));
                self.exclude_error_is_about_add = false;
                continue;
            };
            let listed = self
                .exclusions
                .as_ref()
                .is_some_and(|e| e.patterns.contains(&pattern));
            if listed {
                self.exclude_row_errors.insert(pattern, p.problem);
            } else {
                self.exclude_error = Some(exclusions::invalid(pattern, p.problem));
                self.exclude_error_is_about_add = true;
            }
        }
    }

    /// Some Database can start an Update.
    fn update_all_enabled(&self) -> bool {
        self.order
            .iter()
            .filter_map(|n| self.databases.get(n))
            .any(|e| e.control.can_start())
    }

    /// "Update all now": an Update of every Database that can start one.
    pub(super) fn trigger_all(&mut self) -> Vec<Action> {
        let names: Vec<String> = self.order.clone();
        names.iter().filter_map(|n| self.trigger(n)).collect()
    }

    pub(super) fn trigger(&mut self, name: &str) -> Option<Action> {
        let entry = self.databases.get_mut(name)?;
        if !entry.control.request_start() {
            return None;
        }
        entry.history_asked_for_end = false;
        self.error = None;
        Some(Action::TriggerUpdate {
            name: name.to_string(),
        })
    }

    pub(super) fn stop(&mut self, name: &str) -> Option<Action> {
        let entry = self.databases.get_mut(name)?;
        entry.control.request_stop().then(|| Action::StopUpdate {
            name: name.to_string(),
        })
    }

    /// The full progress of a running Update (SSE `update_detail`).
    pub(super) fn detail(&mut self, name: &str, report: ProgressReport) {
        self.clock = Some(report.now);
        if let Some(entry) = self.databases.get_mut(name) {
            entry.history_asked_for_end = false;
            entry.control.progress(report);
        }
    }

    /// An Update ended (SSE `update_finished`, `update_failed`, `update_cancelled`).
    /// Whether the user is to be notified, and the calls that follow: the
    /// Database's history and the status.
    pub(super) fn finish_update(
        &mut self,
        name: &str,
        outcome: UpdateOutcome,
        now: SystemTime,
    ) -> (bool, Vec<Action>) {
        let Some(entry) = self.databases.get_mut(name) else {
            return (false, Vec::new());
        };
        let notify = entry.control.finished(outcome, now);
        if let Some(status) = entry.status.as_mut().filter(|s| s.state.is_updating()) {
            // settled here, so that the status read does not ask for the
            // history a second time
            status.state = ServerUpdateState::Idle;
        }
        let mut follow = Vec::new();
        // a status read that saw the end first has asked for the history
        if !std::mem::take(&mut entry.history_asked_for_end) {
            follow.push(self.history(name));
        }
        // Also when the reply to "Update now" is still on its way: that reply
        // asks for the status once more, which is intended, as the first
        // read may have been answered before the Server queued the Update.
        follow.push(Action::Status);
        (notify, follow)
    }

    pub(super) fn history(&self, name: &str) -> Action {
        Action::History {
            name: name.to_string(),
        }
    }

    /// Sends the rules without the ones not typed in. Each needs both fields.
    pub(super) fn set_remap(
        &mut self,
        name: &str,
        rules: Vec<ServerRemapSuggestion>,
    ) -> Option<Action> {
        let stored = self.stored_remap(name)?.clone();
        let draft = self
            .remap_drafts
            .entry(name.to_string())
            .or_insert_with(|| RemapDraft {
                rules: rules.clone(),
                ..RemapDraft::new(stored)
            });
        let rules = filled(&rules);
        draft.clear_refusal();
        if rules
            .iter()
            .any(|r| r.from.trim().is_empty() || r.to.trim().is_empty())
        {
            draft.error = Some(Message::plain("settings-databases-error-remap"));
            self.remap_refusals += 1;
            draft.refused = self.remap_refusals;
            return None;
        }
        // pressed twice: they are on their way
        if self.remap_sent.get(name) == Some(&rules) {
            return None;
        }
        self.remap_sent.insert(name.to_string(), rules.clone());
        Some(Action::SetRemapSuggestions {
            name: name.to_string(),
            rules,
        })
    }

    /// Takes the Server's answer; the calls that should follow.
    pub(super) fn responded(
        &mut self,
        action: &Action,
        result: Result<AdminOutcome, AdminFailure>,
        by_wizard: bool,
    ) -> Vec<Action> {
        if matches!(action, Action::List) {
            self.loading = false;
        }
        let of_form = self
            .form
            .as_ref()
            .is_some_and(|f| f.sent.as_ref() == Some(action));
        if of_form && let Some(f) = &mut self.form {
            if matches!(result, Ok(AdminOutcome::Done)) && !by_wizard {
                self.drop_form();
            } else {
                f.sent = None;
            }
        }
        if let Action::SetRemapSuggestions { name, rules } = action {
            return self.remap_responded(name, rules, result);
        }
        match result {
            Ok(AdminOutcome::ServerDatabases(list)) => {
                self.listed = true;
                self.order = list.iter().map(|d| d.spec.name.clone()).collect();
                let mut old = std::mem::take(&mut self.databases);
                for d in list {
                    let mut entry = old.remove(&d.spec.name).unwrap_or_default();
                    entry.listed = Some(d.clone());
                    self.databases.insert(d.spec.name, entry);
                }
                self.settle_remaps();
                self.error = None;
                Vec::new()
            }
            Ok(AdminOutcome::ServerDatabaseStatuses(statuses)) => {
                let mut follow = Vec::new();
                for s in statuses {
                    let entry = self.databases.entry(s.name.clone()).or_default();
                    let was = entry.status.as_ref().is_some_and(|p| p.state.is_updating());
                    if was && !s.state.is_updating() {
                        follow.push(Action::History {
                            name: s.name.clone(),
                        });
                        entry.history_asked_for_end = true;
                    }
                    if matches!(
                        s.state,
                        ServerUpdateState::Queued | ServerUpdateState::Running
                    ) {
                        entry.history_asked_for_end = false;
                    }
                    match s.state {
                        ServerUpdateState::Queued => entry.control.queued(),
                        // a status without a snapshot (a restricted viewer)
                        // has no phase either: SSE tells it
                        ServerUpdateState::Running => match s.progress.clone() {
                            Some(report) => entry.control.seed(report),
                            None => entry.control.phase_only(None, self.clock),
                        },
                        state if !state.is_updating() => entry.control.settle(),
                        _ => {}
                    }
                    entry.status = Some(s);
                }
                follow
            }
            Ok(AdminOutcome::UpdateStarted(state)) => {
                let mut follow = Vec::new();
                if let Action::TriggerUpdate { name } = action {
                    let entry = self.databases.entry(name.clone()).or_default();
                    let mut status = entry.status.take().unwrap_or(ServerDatabaseStatus {
                        name: name.clone(),
                        state,
                        last_updated: None,
                        entries: 0,
                        progress: None,
                    });
                    // the end was seen before this reply: the Update is over
                    let over = !entry.control.is_active();
                    status.state = if over { ServerUpdateState::Idle } else { state };
                    entry.status = Some(status);
                    if over {
                        follow.push(Action::Status);
                    }
                }
                self.error = None;
                follow
            }
            Ok(AdminOutcome::ServerUpdateHistory { name, records }) => {
                self.databases.entry(name).or_default().history = records;
                Vec::new()
            }
            Ok(AdminOutcome::ServerExclusions(list)) => {
                if matches!(action, Action::SetExclude(_)) {
                    if let Some(sent) = self.exclude_saving.take()
                        && sent
                            .added
                            .is_some_and(|a| a == self.exclude_add_text.trim())
                    {
                        self.exclude_add_text.clear();
                    }
                    self.exclude_row_errors.clear();
                    self.exclude_error = None;
                    self.exclude_error_is_about_add = false;
                }
                // what was waiting for the list is no longer
                if self.exclusions.is_none() && self.exclude_error_is_about_add {
                    self.exclude_error = None;
                    self.exclude_error_is_about_add = false;
                }
                self.exclusions = Some(list);
                Vec::new()
            }
            Ok(AdminOutcome::Rejected(problems)) if matches!(action, Action::SetExclude(_)) => {
                self.exclude_rejected(problems);
                Vec::new()
            }
            Err(failure) if matches!(action, Action::GetExclude | Action::SetExclude(_)) => {
                self.exclude_error = Some(super::admin::problem(Err(failure)));
                self.exclude_error_is_about_add = false;
                if matches!(action, Action::SetExclude(_)) {
                    // the list may have changed under the Admin: read it again
                    self.exclude_saving = None;
                    vec![Action::GetExclude]
                } else {
                    Vec::new()
                }
            }
            Ok(AdminOutcome::Rejected(problems)) => {
                // the wizard shows its own field errors, not the form's
                if by_wizard {
                    return Vec::new();
                }
                self.field_errors = problems;
                self.error = None;
                Vec::new()
            }
            Ok(AdminOutcome::Done) => {
                self.error = None;
                // the wizard's own calls must not close a Database form
                if matches!(action, Action::Create(_) | Action::Replace(_)) && !by_wizard {
                    self.saved += 1;
                }
                if let Action::Delete { name } = action {
                    self.databases.remove(name);
                    self.order.retain(|n| n != name);
                    self.drop_remap(name);
                }
                vec![Action::List, Action::Status]
            }
            other => {
                // an Update is running already: read the status, so that the
                // row shows its progress
                let running = matches!(
                    (action, &other),
                    (
                        Action::TriggerUpdate { .. },
                        Err(AdminFailure::UpdateRunning)
                    )
                );
                if let Action::TriggerUpdate { name } = action
                    && let Some(entry) = self.databases.get_mut(name)
                {
                    entry.control.start_rejected();
                }
                if by_wizard {
                    return Vec::new();
                }
                let reason = super::admin::problem(other);
                if of_form {
                    self.form_error = Some(reason);
                    self.error = None;
                } else {
                    self.error = Some(reason);
                }
                if running {
                    vec![Action::Status]
                } else {
                    Vec::new()
                }
            }
        }
    }
}

fn record_view(r: &ServerUpdateRecord) -> ServerUpdateRecordView {
    let base = ServerUpdateRecordView {
        started: r.started,
        finished: r.finished,
        duration_ms: r.duration_ms,
        trigger: r.trigger,
        succeeded: false,
        entries: None,
        error_count: 0,
        excluded_dirs: 0,
        errors: Vec::new(),
        failure: None,
        error_list: r.error_list,
    };
    match &r.outcome {
        ServerUpdateOutcome::Succeeded {
            entries,
            error_count,
            excluded_dirs,
            errors,
        } => ServerUpdateRecordView {
            succeeded: true,
            entries: Some(*entries),
            error_count: *error_count,
            excluded_dirs: *excluded_dirs,
            errors: errors.clone(),
            ..base
        },
        ServerUpdateOutcome::Failed { why } => ServerUpdateRecordView {
            failure: Some(why.clone()),
            ..base
        },
    }
}
