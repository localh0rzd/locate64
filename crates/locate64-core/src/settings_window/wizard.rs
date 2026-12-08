//! The add-folder wizard of an administered Server (web-ui-redesign/07).
//!
//! A sub-model of the Indexed folders category with the steps **Folder**
//! (browse the Server's folders), **Where it shows** (Source and Published
//! path), **What to skip** (presets and patterns) and **Web link**
//! (optional). Back, Next and Finish move through them; Next says why it is
//! disabled while the step is not valid.
//!
//! Which control sends what: "Add a folder…" and "Edit…" on a Root
//! `FolderWizardOpened`; a folder row `FolderWizardEntered`, a breadcrumb or
//! the typed path `FolderWizardBrowseRequested`, Up `FolderWizardUpRequested`;
//! the Source choice `FolderWizardSourceChosen` and the new Database's name
//! `FolderWizardNewDatabaseNamed`; the Published path
//! `FolderWizardPublishedEdited`; a preset `FolderWizardPresetToggled`, a
//! pattern `FolderWizardPatternAdded` / `FolderWizardPatternRemoved`; the
//! link fields `FolderWizardWebLinkEdited`; the buttons `FolderWizardBack`,
//! `FolderWizardNext`, `FolderWizardFinish` and `FolderWizardClosed`.
//!
//! The host lists a folder for `BrowseFolder` (`GET
//! /api/v1/admin/browse?path=`, ticket 06) and answers `FolderWizardBrowsed`
//! with the listing, or with a [`BrowseFailure`]: 404 `not_found`, 400
//! `not_a_directory`, 403 `permission_denied`, 400 `invalid_request`.
//!
//! Finish emits the Admin calls that exist: `Create` of a Database for a new
//! Source, `Replace` of the chosen Database with the Root added (or, for an
//! edit, replaced) otherwise. When a Web link was given, `StoreAdminWebLinks`
//! follows once the Server accepted the Database, with the Admin's list as
//! the model has it plus the new row; the wizard asks for that list when it
//! opens, and a link cannot be finished before the list is there (or while
//! the list in the Web links category has unsaved edits). A 400
//! `invalid_database` or 422 `invalid_web_links` returns to the step the
//! field belongs to.

use super::admin::{AdminCall, AdminFailure, AdminOutcome};
use super::exclusions;
use super::server_databases::{ServerDatabaseAction, ServerDatabaseSpec, ServerRootSpec};
use super::web_links::{WebLinkProblem, WebLinkText, WebLinksFailure, prefix_key};
use crate::exclude::compile_exclusions;
use crate::index::{canonical_published_path, normalise, published_segments, same_published_path};
use crate::message::{Message, MessageArg};
use crate::web_link::{WebLinkError, WebLinkRule};

/// The steps, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum FolderWizardStep {
    /// Browse the Server's folders for the Scan path.
    Folder,
    /// The Source and the Published path, with an example Hit.
    WhereItShows,
    /// Presets and patterns, with a sample of what is skipped.
    WhatToSkip,
    /// An optional Web link.
    WebLink,
}

const STEPS: [FolderWizardStep; 4] = [
    FolderWizardStep::Folder,
    FolderWizardStep::WhereItShows,
    FolderWizardStep::WhatToSkip,
    FolderWizardStep::WebLink,
];

/// The Root an edit starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct FolderWizardTarget {
    /// The Database.
    pub database: String,
    /// The Root's position in its Roots.
    pub root: usize,
}

/// One folder of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct FolderEntry {
    /// Its name.
    pub name: String,
    /// It is a symlink to a folder (listed, never entered by the scan here).
    pub symlink: bool,
    /// The platform marks it hidden.
    pub hidden: bool,
}

/// A Server folder's subfolders, as the browse endpoint answers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct FolderListing {
    /// The folder, as asked for.
    pub path: String,
    /// Its parent; `None` at the top.
    pub parent: Option<String>,
    /// The subfolders, sorted.
    pub entries: Vec<FolderEntry>,
    /// The Server cut the list off.
    pub truncated: bool,
}

/// Why a folder could not be listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum BrowseFailure {
    /// 404 `not_found`.
    NotFound,
    /// 400 `not_a_directory`.
    NotADirectory,
    /// 403 `permission_denied`.
    PermissionDenied,
    /// 400 `invalid_request`: not an absolute path on that Server.
    InvalidPath,
    /// Anything else: not signed in, unreachable, a Server error.
    Failed,
}

impl BrowseFailure {
    fn message(self) -> Message {
        Message::plain(match self {
            BrowseFailure::NotFound => "settings-wizard-browse-not-found",
            BrowseFailure::NotADirectory => "settings-wizard-browse-not-a-directory",
            BrowseFailure::PermissionDenied => "settings-wizard-browse-permission-denied",
            BrowseFailure::InvalidPath => "settings-wizard-browse-invalid-path",
            BrowseFailure::Failed => "settings-wizard-browse-failed",
        })
    }
}

/// One part of the path above the folder shown.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct Breadcrumb {
    /// What it is called (`/` or `C:\` for the top).
    pub name: String,
    /// The path to browse when it is clicked.
    pub path: String,
}

/// Where the Root's Entries are filed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum SourceChoice {
    /// A Database of the Server, which gets the Root added.
    Existing(String),
    /// A new Database, named by the Admin (the suggestion: the folder's name).
    New,
}

/// The Where it shows step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WhereStepView {
    /// The Server's Databases.
    pub databases: Vec<String>,
    /// The choice (suggested until the Admin picks).
    pub source: SourceChoice,
    /// The Source cannot be changed: an edit stays in its Database.
    pub source_locked: bool,
    /// The new Database's name (for `SourceChoice::New`).
    pub new_name: String,
    /// What is wrong with the name.
    pub new_name_error: Option<Message>,
    /// The Published path, as shown to people.
    pub published: String,
    /// What is wrong with it.
    pub published_error: Option<Message>,
    /// A Hit of this folder as people will see it.
    pub example_hit: String,
    /// What the Server found wrong with the Source or Published path on Finish.
    pub server_error: Option<Message>,
}

/// A set of patterns the Admin can switch on in one click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum SkipPreset {
    /// `.git/`.
    Git,
    /// `node_modules/`.
    NodeModules,
    /// Cache folders.
    Caches,
    /// Thumbnail stores.
    Thumbnails,
}

const PRESETS: [SkipPreset; 4] = [
    SkipPreset::Git,
    SkipPreset::NodeModules,
    SkipPreset::Caches,
    SkipPreset::Thumbnails,
];

impl SkipPreset {
    /// The patterns of the preset.
    pub fn patterns(self) -> &'static [&'static str] {
        match self {
            SkipPreset::Git => &[".git/"],
            SkipPreset::NodeModules => &["node_modules/"],
            SkipPreset::Caches => &[".cache/", "__pycache__/", ".npm/", ".gradle/"],
            SkipPreset::Thumbnails => &["Thumbs.db", ".thumbnails/"],
        }
    }
}

/// A preset and whether all its patterns are in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct SkipPresetView {
    /// The preset.
    pub preset: SkipPreset,
    /// All its patterns are in the list.
    pub on: bool,
}

/// The What to skip step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct SkipStepView {
    /// The presets.
    pub presets: Vec<SkipPresetView>,
    /// The Root's own patterns, in order (presets included).
    pub patterns: Vec<String>,
    /// The text of the add field: kept while its error shows.
    pub add_text: String,
    /// Why the pattern typed is refused (`settings-error-global-exclusion-invalid`).
    pub add_error: Option<Message>,
    /// A few of the listed folders the patterns (and the Server's Global
    /// exclusions) skip.
    pub sample: Vec<String>,
    /// How many of the listed folders they skip.
    pub sample_total: usize,
    /// What the Server found wrong with the patterns on Finish.
    pub server_error: Option<Message>,
}

/// How many skipped folders the sample names.
const SAMPLE: usize = 6;

/// The Web link step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinkStepView {
    /// The Published-path prefix (the Published path until edited).
    pub prefix: String,
    /// The URL; empty adds no link.
    pub url: String,
    /// What is wrong with the prefix.
    pub prefix_error: Option<Message>,
    /// What is wrong with the URL.
    pub url_error: Option<Message>,
    /// Finish adds a link.
    pub will_add: bool,
    /// The Admin's list already has a row for the prefix: Finish replaces its URL.
    pub replaces: bool,
    /// What the Server found wrong with the link on Finish.
    pub server_error: Option<Message>,
}

/// The Folder step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct FolderStepView {
    /// The folder chosen (the one shown, once the Admin has picked it); the
    /// Scan path.
    pub path: Option<String>,
    /// A listing is being fetched.
    pub loading: bool,
    /// Why the last listing failed (`settings-wizard-browse-*`).
    pub error: Option<Message>,
    /// The folder shown, from the top.
    pub breadcrumbs: Vec<Breadcrumb>,
    /// Where Up goes.
    pub parent: Option<String>,
    /// The subfolders of the folder shown.
    pub entries: Vec<FolderEntry>,
    /// The Server cut the list off.
    pub truncated: bool,
    /// What the Server found wrong with the Scan path on Finish.
    pub server_error: Option<Message>,
}

/// The wizard.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct FolderWizardView {
    /// The Server's base URL.
    pub server: String,
    /// The Root being edited; `None` when adding.
    pub editing: Option<FolderWizardTarget>,
    /// The step shown.
    pub step: FolderWizardStep,
    /// Back is available.
    pub can_back: bool,
    /// Next is available (not on the last step).
    pub can_next: bool,
    /// Why Next is disabled (`settings-wizard-reason-*`); `None` on the
    /// last step or when it is available.
    pub next_blocked: Option<Message>,
    /// Finish is available (the last step, every step valid).
    pub can_finish: bool,
    /// Why Finish is disabled on the last step.
    pub finish_blocked: Option<Message>,
    /// The calls of Finish are on their way.
    pub finishing: bool,
    /// The Database is in; only the Web link is left to store.
    pub database_saved: bool,
    /// Why Finish failed in a way that belongs to no field (`settings-admin-error-*`).
    pub error: Option<Message>,
    /// The Folder step.
    pub folder: FolderStepView,
    /// The Where it shows step.
    pub where_it_shows: WhereStepView,
    /// The What to skip step.
    pub what_to_skip: SkipStepView,
    /// The Web link step.
    pub web_link: WebLinkStepView,
}

/// Where the Admin's Web links stand, as the wizard needs them.
pub(super) enum LinksStatus {
    Loading,
    Failed,
    Loaded {
        /// The list in the Web links category has unsaved edits.
        dirty: bool,
        /// A store of the list is on its way.
        saving: bool,
        rows: Vec<WebLinkText>,
    },
}

/// What the wizard reads from the rest of the model.
pub(super) struct Context {
    /// The Server's Databases with their Roots; `None` until listed.
    pub databases: Option<Vec<ServerDatabaseSpec>>,
    /// The Server's Global exclusions, once read.
    pub global: Option<Vec<String>>,
    /// Databases the seed file or the environment defines.
    pub managed: Vec<String>,
    pub links: LinksStatus,
}

struct Browsing {
    path: String,
    /// The first listing, not asked for by the Admin.
    initial: bool,
}

pub(super) struct FolderWizard {
    server: String,
    edit: Option<FolderWizardTarget>,
    step: FolderWizardStep,
    /// The folder chosen.
    scan_path: Option<String>,
    /// The folder shown: the last listing.
    listing: Option<FolderListing>,
    browsing: Option<Browsing>,
    browse_error: Option<BrowseFailure>,
    source: Option<SourceChoice>,
    new_name: Option<String>,
    published: Option<String>,
    patterns: Vec<String>,
    add_text: String,
    add_error: Option<Message>,
    /// Whether the Server's Global exclusions apply to the Root.
    global_exclude: bool,
    link_prefix: Option<String>,
    link_url: String,
    phase: Phase,
    /// The Database call was accepted: only the link is left to store.
    database_saved: bool,
    server_errors: Vec<(FolderWizardStep, Message)>,
    error: Option<Message>,
    link_index: usize,
    /// The Scan and Published path of the Root being edited, as it was when
    /// the wizard opened: the Root is found again by them at Finish.
    original: Option<(String, String)>,
    /// The position of the Root in the Database definition sent.
    root_index: usize,
}

impl FolderWizard {
    /// Opens on a new folder, or on `edit`'s Root.
    pub(super) fn open(
        server: &str,
        edit: Option<FolderWizardTarget>,
        ctx: &Context,
    ) -> Option<(FolderWizard, String)> {
        let mut w = FolderWizard {
            server: server.to_string(),
            edit,
            step: FolderWizardStep::Folder,
            scan_path: None,
            listing: None,
            browsing: None,
            browse_error: None,
            source: None,
            new_name: None,
            published: None,
            patterns: Vec::new(),
            add_text: String::new(),
            add_error: None,
            global_exclude: true,
            link_prefix: None,
            link_url: String::new(),
            phase: Phase::Editing,
            database_saved: false,
            server_errors: Vec::new(),
            error: None,
            link_index: 0,
            original: None,
            root_index: 0,
        };
        let path = match &w.edit {
            Some(t) => {
                let roots = &ctx
                    .databases
                    .as_ref()?
                    .iter()
                    .find(|d| d.name == t.database)?
                    .roots;
                let root = roots.get(t.root)?;
                w.scan_path = Some(root.scan_path.clone());
                w.published = Some(root.published_path.clone());
                w.original = Some((root.scan_path.clone(), root.published_path.clone()));
                w.patterns = root.exclude.clone();
                w.global_exclude = root.global_exclude;
                root.scan_path.clone()
            }
            None => "/".to_string(),
        };
        let initial = w.edit.is_none();
        w.browsing = Some(Browsing {
            path: path.clone(),
            initial,
        });
        Some((w, path))
    }

    pub(super) fn server(&self) -> &str {
        &self.server
    }

    /// Asks for `path`; the command's path.
    pub(super) fn browse(&mut self, path: String) -> Option<String> {
        if path.trim().is_empty() {
            return None;
        }
        self.clear_problems(FolderWizardStep::Folder);
        self.browsing = Some(Browsing {
            path: path.clone(),
            initial: false,
        });
        self.scan_path = None;
        self.browse_error = None;
        Some(path)
    }

    pub(super) fn enter(&mut self, name: &str) -> Option<String> {
        let base = self.listing.as_ref()?.path.clone();
        self.browse(join(&base, name))
    }

    pub(super) fn up(&mut self) -> Option<String> {
        let parent = self.listing.as_ref()?.parent.clone()?;
        self.browse(parent)
    }

    pub(super) fn browsed(&mut self, path: &str, result: Result<FolderListing, BrowseFailure>) {
        let Some(b) = self.browsing.take_if(|b| b.path == path) else {
            return;
        };
        match result {
            Ok(listing) => {
                self.browse_error = None;
                if !b.initial {
                    self.scan_path = Some(listing.path.clone());
                }
                self.listing = Some(listing);
            }
            Err(failure) => {
                self.scan_path = None;
                self.browse_error =
                    (!(b.initial && failure == BrowseFailure::InvalidPath)).then_some(failure);
            }
        }
    }

    fn folder_reason(&self) -> Option<Message> {
        if self.browsing.is_some() {
            return Some(Message::plain("settings-wizard-reason-folder-loading"));
        }
        if let Some(failure) = self.browse_error {
            return Some(failure.message());
        }
        if self.scan_path.is_none() {
            return Some(Message::plain("settings-wizard-reason-folder-none"));
        }
        None
    }

    /// Where this folder's Entries go, as suggested: the Database that holds
    /// a Root beside it or above it, else a new one.
    fn suggested_source(&self, ctx: &Context) -> SourceChoice {
        let sep = separator(self.scan_path.as_deref().unwrap_or_default());
        // paths on Windows ignore ASCII case (ADR-0006, ADR-0011)
        let fold = |p: &str| {
            let p = p.trim_end_matches(sep);
            if sep == '\\' {
                p.to_ascii_lowercase()
            } else {
                p.to_string()
            }
        };
        let scan = fold(self.scan_path.as_deref().unwrap_or_default());
        let own_parent = parent_of(&scan);
        for ServerDatabaseSpec { name, roots, .. } in ctx.databases.iter().flatten() {
            // a Database the seed defines would refuse the Root
            if ctx.managed.contains(name) {
                continue;
            }
            let near = roots.iter().any(|r| {
                let root = fold(&r.scan_path);
                parent_of(&root) == own_parent || scan.starts_with(&format!("{root}{sep}"))
            });
            if near {
                return SourceChoice::Existing(name.clone());
            }
        }
        SourceChoice::New
    }

    fn source(&self, ctx: &Context) -> SourceChoice {
        if let Some(t) = &self.edit {
            return SourceChoice::Existing(t.database.clone());
        }
        self.source
            .clone()
            .unwrap_or_else(|| self.suggested_source(ctx))
    }

    fn new_name(&self, ctx: &Context) -> String {
        if let Some(name) = &self.new_name {
            return name.clone();
        }
        let base = last_segment(self.scan_path.as_deref().unwrap_or_default());
        let taken = |n: &str| ctx.databases.iter().flatten().any(|d| d.name == n);
        let mut name = base.clone();
        let mut n = 1;
        while taken(&name) {
            n += 1;
            name = format!("{base}-{n}");
        }
        name
    }

    fn published(&self) -> String {
        self.published
            .clone()
            .unwrap_or_else(|| suggested_published(self.scan_path.as_deref().unwrap_or_default()))
    }

    fn name_reason(&self, ctx: &Context) -> Option<Message> {
        if !matches!(self.source(ctx), SourceChoice::New) {
            return None;
        }
        let name = self.new_name(ctx);
        let name = name.trim();
        if name.is_empty() {
            return Some(Message::plain("settings-wizard-reason-name-empty"));
        }
        let taken = ctx.databases.iter().flatten().any(|d| d.name == name);
        taken.then(|| Message::plain("settings-wizard-reason-name-taken"))
    }

    fn published_reason(&self, ctx: &Context) -> Option<Message> {
        let typed = self.published();
        if typed.trim().is_empty() {
            return Some(Message::plain("settings-wizard-reason-published-empty"));
        }
        let canonical = canonical_published_path(typed.trim());
        if !canonical.starts_with('/') {
            return Some(Message::plain("settings-wizard-reason-published-relative"));
        }
        let path = normalise(&canonical);
        if path != "/" && published_segments(path).is_none() {
            return Some(Message::plain("settings-wizard-reason-published-invalid"));
        }
        // another Root of the chosen Database may not publish the same path
        let SourceChoice::Existing(db) = self.source(ctx) else {
            return None;
        };
        let skip = self.edit_index(ctx);
        let roots = ctx
            .databases
            .iter()
            .flatten()
            .find(|d| d.name == db)
            .map(|d| d.roots.as_slice())
            .unwrap_or_default();
        roots
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != skip)
            .any(|(_, r)| same_published_path(normalise(&r.published_path), path))
            .then(|| Message::plain("settings-wizard-reason-published-duplicate"))
    }

    fn where_reason(&self, ctx: &Context) -> Option<Message> {
        let Some(databases) = &ctx.databases else {
            return Some(Message::plain("settings-wizard-reason-databases-loading"));
        };
        if let SourceChoice::Existing(db) = self.source(ctx)
            && !databases.iter().any(|d| d.name == db)
        {
            return Some(Message::plain("settings-wizard-reason-source-missing"));
        }
        self.name_reason(ctx).or_else(|| self.published_reason(ctx))
    }

    fn where_view(&self, ctx: &Context) -> WhereStepView {
        let published = self.published();
        let sep_free = published.trim_end_matches('/');
        let skipped = self.skipped(ctx);
        let example = self
            .listing
            .as_ref()
            .and_then(|l| l.entries.iter().find(|e| !skipped.contains(&e.name)))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "example.txt".to_string());
        WhereStepView {
            databases: ctx
                .databases
                .iter()
                .flatten()
                .map(|d| d.name.clone())
                .collect(),
            source: self.source(ctx),
            source_locked: self.edit.is_some(),
            new_name: self.new_name(ctx),
            new_name_error: self.name_reason(ctx),
            published_error: self.published_reason(ctx),
            example_hit: format!("{sep_free}/{example}"),
            published,
            server_error: self.problem_of(FolderWizardStep::WhereItShows),
        }
    }

    pub(super) fn choose_source(&mut self, source: SourceChoice) {
        self.clear_problems(FolderWizardStep::WhereItShows);
        if self.edit.is_none() {
            self.source = Some(source);
        }
    }

    pub(super) fn name_new(&mut self, name: String) {
        self.clear_problems(FolderWizardStep::WhereItShows);
        self.new_name = Some(name);
        if self.edit.is_none() {
            self.source = Some(SourceChoice::New);
        }
    }

    pub(super) fn edit_published(&mut self, path: String) {
        self.clear_problems(FolderWizardStep::WhereItShows);
        self.published = Some(path);
    }

    pub(super) fn go_next(&mut self, ctx: &Context) {
        if !matches!(self.phase, Phase::Editing) {
            return;
        }
        if self.reason(self.step, ctx).is_some() {
            return;
        }
        if let Some(next) = STEPS.iter().find(|s| **s > self.step) {
            self.step = *next;
        }
    }

    pub(super) fn go_back(&mut self) {
        if self.database_saved || !matches!(self.phase, Phase::Editing) {
            return;
        }
        if let Some(prev) = STEPS.iter().rev().find(|s| **s < self.step) {
            self.step = *prev;
        }
    }

    /// The names of the listed folders the patterns skip: the Root's own and,
    /// unless the Root opts out, the Server's Global exclusions.
    fn skipped(&self, ctx: &Context) -> Vec<String> {
        let mut all = self.patterns.clone();
        if self.global_exclude {
            all.extend(ctx.global.iter().flatten().cloned());
        }
        let (Some(listing), Ok(matcher)) = (&self.listing, compile_exclusions(&all)) else {
            return Vec::new();
        };
        listing
            .entries
            .iter()
            .filter(|e| matcher.is_excluded(&e.name, true))
            .map(|e| e.name.clone())
            .collect()
    }

    fn skip_view(&self, ctx: &Context) -> SkipStepView {
        let skipped = self.skipped(ctx);
        SkipStepView {
            presets: PRESETS
                .iter()
                .map(|p| SkipPresetView {
                    preset: *p,
                    on: p
                        .patterns()
                        .iter()
                        .all(|g| self.patterns.iter().any(|x| x == g)),
                })
                .collect(),
            patterns: self.patterns.clone(),
            add_text: self.add_text.clone(),
            add_error: self.add_error.clone(),
            sample_total: skipped.len(),
            sample: skipped.into_iter().take(SAMPLE).collect(),
            server_error: self.problem_of(FolderWizardStep::WhatToSkip),
        }
    }

    pub(super) fn toggle_preset(&mut self, preset: SkipPreset) {
        self.clear_problems(FolderWizardStep::WhatToSkip);
        let globs = preset.patterns();
        if globs.iter().all(|g| self.patterns.iter().any(|x| x == g)) {
            self.patterns.retain(|p| !globs.contains(&p.as_str()));
        } else {
            exclusions::append_missing(&mut self.patterns, globs.iter().copied());
        }
    }

    pub(super) fn add_pattern(&mut self, pattern: &str) {
        self.clear_problems(FolderWizardStep::WhatToSkip);
        match exclusions::with_pattern(&self.patterns, pattern) {
            Ok(None) => {}
            Ok(Some(list)) => {
                self.patterns = list;
                self.add_text.clear();
                self.add_error = None;
            }
            Err(message) => {
                self.add_text = pattern.to_string();
                self.add_error = Some(message);
            }
        }
    }

    pub(super) fn edit_pattern_text(&mut self, text: String) {
        self.add_text = text;
        self.add_error = None;
    }

    pub(super) fn remove_pattern(&mut self, index: usize) {
        self.clear_problems(FolderWizardStep::WhatToSkip);
        if index < self.patterns.len() {
            self.patterns.remove(index);
        }
    }

    fn link_prefix(&self) -> String {
        self.link_prefix.clone().unwrap_or_else(|| {
            normalise(&canonical_published_path(self.published().trim())).to_string()
        })
    }

    /// The link as given: `None` while the URL is empty.
    fn link_text(&self) -> Option<WebLinkText> {
        let url = self.link_url.trim();
        (!url.is_empty()).then(|| WebLinkText::new(self.link_prefix().trim(), url))
    }

    /// What is wrong with the prefix and the URL of the link.
    fn link_problems(&self) -> (Option<Message>, Option<Message>) {
        let Some(link) = self.link_text() else {
            return (None, None);
        };
        match WebLinkRule::new(&link.prefix, &link.url, false) {
            Ok(_) => (None, None),
            Err(WebLinkError::InvalidPrefix) => (
                Some(Message::plain("settings-web-links-error-invalid-prefix")),
                WebLinkRule::new("/", &link.url, false)
                    .is_err()
                    .then(|| Message::plain("settings-web-links-error-invalid-url")),
            ),
            Err(WebLinkError::InvalidUrl) => (
                None,
                Some(Message::plain("settings-web-links-error-invalid-url")),
            ),
        }
    }

    fn link_reason(&self, ctx: &Context) -> Option<Message> {
        self.link_text()?;
        let (prefix, url) = self.link_problems();
        if prefix.is_some() {
            return Some(Message::plain("settings-wizard-reason-web-link-prefix"));
        }
        if url.is_some() {
            return Some(Message::plain("settings-wizard-reason-web-link-url"));
        }
        Some(Message::plain(match &ctx.links {
            LinksStatus::Loading => "settings-wizard-reason-web-links-loading",
            LinksStatus::Failed => "settings-wizard-reason-web-links-failed",
            LinksStatus::Loaded { saving: true, .. } => "settings-wizard-reason-web-links-saving",
            LinksStatus::Loaded { dirty: true, .. } => "settings-wizard-reason-web-links-unsaved",
            LinksStatus::Loaded { .. } => return None,
        }))
    }

    fn link_view(&self, ctx: &Context) -> WebLinkStepView {
        let (prefix_error, url_error) = self.link_problems();
        let link = self.link_text();
        let replaces = match (&link, &ctx.links) {
            (Some(l), LinksStatus::Loaded { rows, .. }) => row_of(rows, &l.prefix).is_some(),
            _ => false,
        };
        WebLinkStepView {
            prefix: self.link_prefix(),
            url: self.link_url.clone(),
            prefix_error,
            url_error,
            will_add: link.is_some(),
            replaces,
            server_error: self.problem_of(FolderWizardStep::WebLink),
        }
    }

    pub(super) fn edit_link_prefix(&mut self, prefix: String) {
        self.clear_problems(FolderWizardStep::WebLink);
        self.link_prefix = Some(prefix);
    }

    pub(super) fn edit_link_url(&mut self, url: String) {
        self.clear_problems(FolderWizardStep::WebLink);
        self.link_url = url;
    }

    /// Why `step` is not valid, if it is not.
    fn reason(&self, step: FolderWizardStep, ctx: &Context) -> Option<Message> {
        match step {
            FolderWizardStep::Folder => self.folder_reason(),
            FolderWizardStep::WhereItShows => self.where_reason(ctx),
            FolderWizardStep::WhatToSkip => None,
            FolderWizardStep::WebLink => self.link_reason(ctx),
        }
    }

    pub(super) fn view(&self, ctx: &Context) -> FolderWizardView {
        let last = *STEPS.last().expect("steps");
        let next_blocked = (self.step != last)
            .then(|| self.reason(self.step, ctx))
            .flatten();
        let finish_blocked = (self.step == last)
            .then(|| self.finish_reason(ctx))
            .flatten();
        FolderWizardView {
            server: self.server.clone(),
            editing: self.edit.clone(),
            step: self.step,
            can_back: self.step != STEPS[0]
                && !self.database_saved
                && matches!(self.phase, Phase::Editing),
            can_next: self.step != last && next_blocked.is_none(),
            next_blocked,
            can_finish: self.step == last
                && finish_blocked.is_none()
                && matches!(self.phase, Phase::Editing),
            finish_blocked,
            finishing: !matches!(self.phase, Phase::Editing),
            database_saved: self.database_saved,
            error: self.error.clone(),
            folder: FolderStepView {
                path: self.scan_path.clone(),
                loading: self.browsing.is_some(),
                error: self.browse_error.map(BrowseFailure::message),
                breadcrumbs: self
                    .listing
                    .as_ref()
                    .map(|l| breadcrumbs(&l.path))
                    .unwrap_or_default(),
                parent: self.listing.as_ref().and_then(|l| l.parent.clone()),
                entries: self
                    .listing
                    .as_ref()
                    .map(|l| l.entries.clone())
                    .unwrap_or_default(),
                truncated: self.listing.as_ref().is_some_and(|l| l.truncated),
                server_error: self.problem_of(FolderWizardStep::Folder),
            },
            where_it_shows: self.where_view(ctx),
            what_to_skip: self.skip_view(ctx),
            web_link: self.link_view(ctx),
        }
    }
}

/// The separator a Server path uses: a drive or UNC path is Windows'.
fn separator(path: &str) -> char {
    let b = path.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if drive || path.contains('\\') {
        '\\'
    } else {
        '/'
    }
}

/// `name` inside the folder `base`.
fn join(base: &str, name: &str) -> String {
    let sep = separator(base);
    let mut out = base.trim_end_matches(sep).to_string();
    out.push(sep);
    out.push_str(name);
    out
}

/// The parts of `path` from the top, each with the path to browse for it.
fn breadcrumbs(path: &str) -> Vec<Breadcrumb> {
    let sep = separator(path);
    let parts = path.split(sep).filter(|p| !p.is_empty());
    let mut out = Vec::new();
    if sep == '/' {
        out.push(Breadcrumb {
            name: "/".into(),
            path: "/".into(),
        });
        let mut acc = String::new();
        for part in parts {
            acc.push('/');
            acc.push_str(part);
            out.push(Breadcrumb {
                name: part.into(),
                path: acc.clone(),
            });
        }
    } else {
        let unc = path.starts_with("\\\\");
        let mut acc = String::new();
        for (i, part) in parts.enumerate() {
            if i == 0 {
                acc = if unc {
                    format!("\\\\{part}")
                } else {
                    format!("{part}\\")
                };
                out.push(Breadcrumb {
                    name: if unc {
                        part.into()
                    } else {
                        format!("{part}\\")
                    },
                    path: acc.clone(),
                });
            } else {
                acc = format!("{}\\{part}", acc.trim_end_matches('\\'));
                out.push(Breadcrumb {
                    name: part.into(),
                    path: acc.clone(),
                });
            }
        }
    }
    out
}

/// The row of `rows` for `prefix`, the way the Server compares them.
fn row_of(rows: &[WebLinkText], prefix: &str) -> Option<usize> {
    let key = prefix_key(prefix)?;
    rows.iter()
        .position(|r| prefix_key(&r.prefix).as_deref() == Some(key.as_str()))
}

/// `path` without its last part; `None` for a top.
fn parent_of(path: &str) -> Option<String> {
    let sep = separator(path);
    let trimmed = path.trim_end_matches(sep);
    let i = trimmed.rfind(sep)?;
    Some(if i == 0 || trimmed[..i].ends_with(':') {
        format!("{}{sep}", &trimmed[..i])
    } else {
        trimmed[..i].to_string()
    })
}

/// The name of the folder `path` (a drive letter for a drive).
fn last_segment(path: &str) -> String {
    let sep = separator(path);
    let name = path
        .trim_end_matches(sep)
        .rsplit(sep)
        .next()
        .unwrap_or_default()
        .trim_end_matches(':');
    if name.is_empty() {
        "files".into()
    } else {
        name.into()
    }
}

/// Where the folder is published unless the Admin says otherwise: its own
/// path, but for a container's `/data` mount, which says nothing of where the
/// files live, the path below it.
fn suggested_published(scan: &str) -> String {
    let canonical = canonical_published_path(scan);
    for prefix in CONTAINER_PREFIXES {
        if let Some(rest) = canonical.strip_prefix(prefix)
            && rest.starts_with('/')
        {
            return rest.to_string();
        }
    }
    canonical
}

/// Mount points a container image commonly uses for its files.
const CONTAINER_PREFIXES: [&str; 1] = ["/data"];

/// What Finish does next.
pub(super) enum FinishStep {
    /// Create or replace a Database with this call.
    Database(ServerDatabaseAction),
    /// Store the Admin's Web links with this link added.
    Link(WebLinkText),
    /// Nothing is left: close.
    Close,
}

/// What the Server's answer to the Database call leaves to do.
pub(super) enum Answered {
    /// Not the wizard's call, or the wizard stays open.
    Nothing,
    /// The Database is in: store this link.
    StoreLink(WebLinkText),
    /// The Database is in and there is no link: close.
    Close,
}

enum Phase {
    Editing,
    /// The Database call is on its way.
    Database(ServerDatabaseAction),
    /// The Web links store is on its way.
    Link,
}

/// A Server problem with a field.
fn server_problem(problem: String) -> Message {
    Message {
        id: "settings-wizard-server-problem",
        args: vec![("problem", MessageArg::Text(problem))],
    }
}

/// The step a field of the Database definition belongs to.
fn step_of_field(field: &str, root: usize) -> Option<FolderWizardStep> {
    if field == "name" {
        return Some(FolderWizardStep::WhereItShows);
    }
    let rest = field.strip_prefix("roots")?;
    let Some((_, what)) = rest.split_once("].") else {
        // the Roots as a whole: a Published path used twice
        return Some(FolderWizardStep::WhereItShows);
    };
    // only the Root this wizard sends is the Admin's to fix here
    let index = rest.strip_prefix('[').and_then(|r| r.split_once("]."));
    if index.and_then(|(i, _)| i.parse::<usize>().ok()) != Some(root) {
        return None;
    }
    Some(if what.starts_with("scan_path") {
        FolderWizardStep::Folder
    } else if what.starts_with("exclude") {
        FolderWizardStep::WhatToSkip
    } else {
        FolderWizardStep::WhereItShows
    })
}

impl FolderWizard {
    fn problem_of(&self, step: FolderWizardStep) -> Option<Message> {
        self.server_errors
            .iter()
            .find(|(s, _)| *s == step)
            .map(|(_, m)| m.clone())
    }

    fn clear_problems(&mut self, step: FolderWizardStep) {
        self.server_errors.retain(|(s, _)| *s != step);
    }

    /// Why Finish is not available on the last step. Once the Database is in
    /// only the link is left, and the Databases listed again (now holding the
    /// new Root) must not block it.
    fn finish_reason(&self, ctx: &Context) -> Option<Message> {
        if self.database_saved {
            return self.link_reason(ctx);
        }
        STEPS.iter().find_map(|s| self.reason(*s, ctx))
    }

    /// Finish: what to do now; `None` while it is not available.
    pub(super) fn finish(&mut self, ctx: &Context) -> Option<FinishStep> {
        let last = *STEPS.last().expect("steps");
        let blocked = self.finish_reason(ctx).is_some();
        if !matches!(self.phase, Phase::Editing) || self.step != last || blocked {
            return None;
        }
        self.error = None;
        self.server_errors.clear();
        if self.database_saved {
            return Some(match self.link_text() {
                Some(link) => {
                    self.phase = Phase::Link;
                    FinishStep::Link(link)
                }
                None => FinishStep::Close,
            });
        }
        let action = match self.build(ctx) {
            Ok(action) => action,
            Err(message) => {
                self.error = Some(message);
                return None;
            }
        };
        self.phase = Phase::Database(action.clone());
        Some(FinishStep::Database(action))
    }

    /// The edited Root's position in the Database as listed now: found by the
    /// paths it had when the wizard opened, as the list may have changed.
    fn edit_index(&self, ctx: &Context) -> Option<usize> {
        let t = self.edit.as_ref()?;
        let (scan, published) = self.original.as_ref()?;
        ctx.databases
            .iter()
            .flatten()
            .find(|d| d.name == t.database)?
            .roots
            .iter()
            .position(|r| r.scan_path == *scan && r.published_path == *published)
    }

    /// The call that makes the Database or its Root, or why it cannot be made.
    fn build(&mut self, ctx: &Context) -> Result<ServerDatabaseAction, Message> {
        let published = normalise(&canonical_published_path(self.published().trim())).to_string();
        let root = ServerRootSpec {
            scan_path: self.scan_path.clone().unwrap_or_default(),
            published_path: published,
            exclude: self.patterns.clone(),
            global_exclude: self.global_exclude,
        };
        let SourceChoice::Existing(db) = self.source(ctx) else {
            self.root_index = 0;
            return Ok(ServerDatabaseAction::Create(ServerDatabaseSpec {
                name: self.new_name(ctx).trim().to_string(),
                transform: None,
                one_filesystem: true,
                schedule: None,
                roots: vec![root],
            }));
        };
        let gone = || Message::plain("settings-wizard-error-root-gone");
        let mut spec = ctx
            .databases
            .iter()
            .flatten()
            .find(|d| d.name == db)
            .ok_or_else(gone)?
            .clone();
        if self.edit.is_some() {
            let at = self.edit_index(ctx).ok_or_else(gone)?;
            spec.roots[at] = root;
            self.root_index = at;
        } else {
            spec.roots.push(root);
            self.root_index = spec.roots.len() - 1;
        }
        Ok(ServerDatabaseAction::Replace(spec))
    }

    /// The Database call was changed on its way (name trimmed) or refused
    /// (`refusal` is why).
    pub(super) fn database_call(
        &mut self,
        sent: Option<ServerDatabaseAction>,
        refusal: Option<Message>,
    ) {
        match sent {
            Some(action) => self.phase = Phase::Database(action),
            None => {
                self.phase = Phase::Editing;
                self.error = refusal;
            }
        }
    }

    /// The Server's answer to a Database call.
    pub(super) fn database_answered(
        &mut self,
        call: &AdminCall,
        result: &Result<AdminOutcome, AdminFailure>,
    ) -> Answered {
        let Phase::Database(sent) = &self.phase else {
            return Answered::Nothing;
        };
        if *call != AdminCall::Databases(sent.clone()) {
            return Answered::Nothing;
        }
        self.phase = Phase::Editing;
        match result {
            Ok(AdminOutcome::Done) => {
                self.database_saved = true;
                match self.link_text() {
                    Some(link) => {
                        self.phase = Phase::Link;
                        Answered::StoreLink(link)
                    }
                    None => Answered::Close,
                }
            }
            Ok(AdminOutcome::Rejected(problems)) => {
                let mut first: Option<FolderWizardStep> = None;
                for p in problems {
                    match step_of_field(&p.field, self.root_index) {
                        Some(step) => {
                            first = Some(first.map_or(step, |f| f.min(step)));
                            self.server_errors
                                .push((step, server_problem(p.problem.clone())));
                        }
                        None => self.error = Some(AdminFailure::Invalid.message()),
                    }
                }
                if let Some(step) = first {
                    self.step = step;
                }
                Answered::Nothing
            }
            Err(AdminFailure::DatabaseExists) => {
                self.step = FolderWizardStep::WhereItShows;
                self.server_errors.push((
                    FolderWizardStep::WhereItShows,
                    AdminFailure::DatabaseExists.message(),
                ));
                Answered::Nothing
            }
            Err(failure) => {
                self.error = Some(failure.message());
                Answered::Nothing
            }
            Ok(_) => {
                self.error = Some(AdminFailure::ServerError.message());
                Answered::Nothing
            }
        }
    }

    /// The link could not be put into the Admin's list: why.
    pub(super) fn link_unavailable(&mut self, ctx: &Context) {
        self.phase = Phase::Editing;
        self.error = Some(Message::plain(match &ctx.links {
            LinksStatus::Loading => "settings-wizard-reason-web-links-loading",
            LinksStatus::Failed => "settings-wizard-reason-web-links-failed",
            LinksStatus::Loaded { saving: true, .. } => "settings-wizard-reason-web-links-saving",
            LinksStatus::Loaded { .. } => "settings-wizard-reason-web-links-unsaved",
        }));
    }

    /// The row of the Admin's list the link took.
    pub(super) fn link_row(&mut self, index: usize) {
        self.link_index = index;
    }

    /// The Server's answer to the Admin's Web links store; whether the wizard
    /// is done (`None` when it was not waiting for the store).
    pub(super) fn link_stored(&mut self, result: &Result<(), WebLinksFailure>) -> Option<bool> {
        if !matches!(self.phase, Phase::Link) {
            return None;
        }
        self.phase = Phase::Editing;
        match result {
            Ok(()) => return Some(true),
            Err(WebLinksFailure::Rejected(errors)) => {
                self.step = FolderWizardStep::WebLink;
                match errors.iter().find(|e| e.index == self.link_index) {
                    Some(e) => self.server_errors.push((
                        FolderWizardStep::WebLink,
                        match e.problem {
                            WebLinkProblem::InvalidPrefix => {
                                Message::plain("settings-web-links-error-invalid-prefix")
                            }
                            WebLinkProblem::InvalidUrl => {
                                Message::plain("settings-web-links-error-invalid-url")
                            }
                            WebLinkProblem::DuplicatePrefix => {
                                Message::plain("settings-web-links-error-duplicate-prefix")
                            }
                        },
                    )),
                    None => self.error = Some(Message::plain("settings-web-links-error-store")),
                }
            }
            Err(WebLinksFailure::Failed) => {
                self.error = Some(Message::plain("settings-web-links-error-store"));
            }
        }
        Some(false)
    }
}

impl FolderWizard {
    /// Whether `call` is the Database call the wizard is waiting for.
    pub(super) fn owns(&self, call: &AdminCall) -> bool {
        matches!(&self.phase, Phase::Database(sent) if *call == AdminCall::Databases(sent.clone()))
    }

    /// The wizard may be closed: no call of Finish is on its way (closing
    /// then would leave the Database made and its link unstored).
    pub(super) fn closable(&self) -> bool {
        matches!(self.phase, Phase::Editing)
    }
}
