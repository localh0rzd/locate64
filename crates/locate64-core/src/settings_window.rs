//! The settings model: all Settings-window behaviour, free of I/O and UI.
//!
//! Same shape as the search-window model: the host feeds it
//! [`SettingsWindowEvent`]s, reads the [`ViewState`] and drains [`SettingsWindowCommand`]s.
//! Edits go to a format-preserving TOML document so that comments, key order
//! and unknown keys survive; validation is the core [`Config`] module's.

mod access;
mod admin;
mod credentials;
mod exclusions;
mod managed;
mod own_rules;
mod own_tokens;
mod preferences;
mod protocol;
mod remap;
mod schedule;
mod server_databases;
mod sync_options;
mod web_links;
mod wizard;

pub use crate::RemapRuleText;
use crate::config::{remove_synced, set_pin, set_server};
use crate::index::canonical_published_path;
pub use crate::message::{Message, MessageArg};
use crate::search_window::{Language, PathState};
use crate::server_token::normalise_server_url;
use crate::update_control::{
    ProgressReport, UpdateControl, UpdateField, UpdateOutcome, UpdateRowView,
};
pub use crate::viewer::Viewer;
use crate::{
    Config, ConfigError, ConfigProblem, Fingerprint, RemapProblem, ServerDef, TokenStorage,
    TransformPreset,
};
pub use access::{
    AccessAction, AccessEffect, AccessPermission, AccessRuleView, AccessView, DatabasePreview,
    ListedRule, PickerEntry, PickerView, PreviewAccess, PreviewAllow, PreviewNode, PreviewNodeKind,
    PreviewView, RuleSpec,
};
pub use admin::{
    AccessPrincipal, AdminAction, AdminCall, AdminFailure, AdminOutcome, AdminServerView,
    AdminUserView, AdminView, GuestAccessAction, GuestAccessView, ListedUser, PublicUrlAction,
    PublicUrlView,
};
use admin::{AdminSection, problem};
pub use credentials::{
    CredentialAction, CredentialsView, ListedSession, ListedToken, SignInLinkView,
};
pub use exclusions::{GLOBAL_EXCLUDE_PRESET, GlobalExclusionsView};
pub use managed::{ManagedBy, ManagedUser};
use own_rules::OwnRules;
pub use own_rules::{OwnRuleRow, OwnRulesView};
use own_tokens::OwnTokens;
pub use own_tokens::OwnTokensView;
use preferences::PreferencesSection;
pub use preferences::{
    AppearanceView, ColorScheme, HISTORY_LIMIT_DEFAULT, HISTORY_LIMIT_MAX, HistoryView,
    MountLimitView, THUMBNAIL_LIMIT_DEFAULT_MB, THUMBNAIL_LIMIT_MAX_MB, Theme, ThumbnailSettings,
    ThumbnailsView, history_limit_from_text, language_from_text, opens_settings, theme_from_text,
    thumbnail_settings, thumbnail_settings_from_text, try_theme_from_text,
};
use protocol::ProtocolSection;
pub use protocol::ProtocolView;
use remap::{RemapChange, RemapSection, problem_message, write_rules};
pub use remap::{
    RemapDraftView, RemapRuleView, RemapServerView, RemapSuggestionView, RemapTestView, RemapView,
    ServerListFailure,
};
use schedule::ScheduleSection;
pub use schedule::{
    EVERY_HOURS_CHOICES, ScheduleFailure, ScheduleParseError, ScheduleRequest, ScheduleSetting,
    ScheduleState, ScheduleStatus, ScheduleView, parse_daily, parse_every,
};
pub use server_databases::{
    ServerDatabase, ServerDatabaseAction, ServerDatabaseSpec, ServerDatabaseStatus,
    ServerDatabaseView, ServerDatabasesView, ServerFieldProblem, ServerGlobalExclusions,
    ServerGlobalExclusionsView, ServerPathProblem, ServerRemapSuggestion, ServerRootSpec,
    ServerUpdateOutcome, ServerUpdateRecord, ServerUpdateRecordView, ServerUpdateState,
    ServerUpdateTrigger,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;
use sync_options::SyncSection;
pub use sync_options::{
    SyncDatabaseInfo, SyncDatabaseView, SyncIndexDeletion, SyncOption, SyncServerView,
};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};
use web_links::WebLinksSection;
pub use web_links::{
    WebLinkField, WebLinkFieldError, WebLinkListView, WebLinkMatch, WebLinkProblem, WebLinkRowView,
    WebLinkScope, WebLinkTestView, WebLinkText, WebLinksFailure, WebLinksServerView, WebLinksView,
};
use wizard::FolderWizard;
pub use wizard::{
    Breadcrumb, BrowseFailure, FolderEntry, FolderListing, FolderStepView, FolderWizardStep,
    FolderWizardTarget, FolderWizardView, SkipPreset, SkipPresetView, SkipStepView, SourceChoice,
    WebLinkStepView, WhereStepView,
};

/// The API token name used when the host gives no device name.
pub const DEFAULT_TOKEN_NAME: &str = "locate64";

/// What differs between hosts: native or web, keychain, OS timer, Admin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "json", serde(default))]
pub struct Platform {
    /// Whether the host has an OS keychain to store API tokens in.
    pub keychain: bool,
    /// A name for this device, shown in the Server's token list.
    pub device_name: Option<String>,
    /// Where the config file is, for "open config file"; `None` where there
    /// is no file (web).
    pub config_path: Option<PathBuf>,
    /// Where the Local data directory (the Index files) is, shown with an
    /// "open folder" action; `None` where there is none (web).
    pub local_data_dir: Option<PathBuf>,
    /// Whether the host can register an OS timer (`locate64 schedule`); when
    /// not, the Schedule section is disabled and says why.
    pub schedule_backend: bool,
    /// Web: Remap rules live in the browser, not in the config; edits emit
    /// `StoreRemapRules` and the host loads them with `RemapRulesLoaded`.
    pub remap_in_web_storage: bool,
    /// Web: the Servers whose Remap rules are kept in the browser (the web
    /// app has one, its own). The model asks for each with `LoadRemapRules`.
    pub remap_servers: Vec<String>,
    /// The OS or browser language code (`de-DE`, `en`), the default of the
    /// language setting; unsupported ones read as English.
    pub os_language: Option<String>,
    /// Native: the thumbnail settings are shown (the web has none).
    pub native_thumbnails: bool,
    /// Web: the Server the page belongs to when the signed-in User is its
    /// Admin (the page knows from `GET /api/v1/user`). Natively empty: a
    /// connection test (`ConnectionInfo::is_admin`) adds and drops Servers.
    pub admin_servers: Vec<String>,
    /// The host can register the `locate64://` link handler for the user.
    pub protocol_registration: bool,
    /// Web: the page has no config file and no native-only sections
    /// (Databases/Roots, Servers, schedules, thumbnails); Appearance,
    /// language and History live in the browser's storage (`LoadPreferences`
    /// / `StorePreferences`).
    pub web: bool,
    /// Web: the browser can search Databases locally (Synced indexes). While
    /// off the "Search locally" section is not offered; never offered natively.
    pub local_search: bool,
    /// Web: who is looking at the page. A Guest sees only the personal
    /// sections kept on the device: no API tokens, Saved searches or
    /// Server administration.
    pub viewer: Viewer,
}

/// A part of the settings page the host renders, in page order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum SettingsSection {
    /// The Guest's way to sign in: a note and a Sign in action (web).
    SignIn,
    /// Databases, Roots and Global exclusions (native).
    Databases,
    /// Servers (native).
    Servers,
    /// The OS-timer schedule (native).
    Schedule,
    /// Thumbnail settings (native).
    Thumbnails,
    /// The `locate64://` handler registration (where the host can).
    Protocol,
    /// Web links: the Admin's list and the User's own (not the Guest's).
    WebLinks,
    /// Remap rules.
    Remap,
    /// Theme and language.
    Appearance,
    /// History limit and Clear History.
    History,
    /// The User's API tokens (web).
    ApiTokens,
    /// The viewer's own effective Rule set, read-only (web).
    OwnRules,
    /// A link to the account's Saved searches (web).
    SavedSearches,
    /// Per-Database local search (web, while `Platform::local_search`).
    SearchLocally,
    /// A Server's Databases and Global exclusions (an Admin).
    ServerDatabases,
    /// The rest of Server administration: Users, Access rules, Guest access
    /// and Update history (an Admin).
    Admin,
}

/// A group of [`SettingsSection`]s the dialog or window lists by name. Which
/// ones a viewer has depends on who they are and the platform; see
/// [`CategoryView`].
// serde without the `json` feature gate: `SearchWindowCommand::OpenSettings`
// carries it, and that enum derives serde unconditionally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SettingsCategory {
    /// Appearance, History, Thumbnails, Protocol, Search locally.
    General,
    /// The Databases that are indexed: local ones and Schedule natively, a
    /// Server's Databases and Global exclusions for its Admin.
    IndexedFolders,
    /// Web links and Remap rules ("Paths on this computer").
    WebLinks,
    /// Sign-in state, API tokens, Saved searches (web); Servers (native).
    Account,
    /// Server administration (an Admin), once per administered Server natively.
    Server,
    /// Read-only: what the viewer can search ("What guests see" for the Guest).
    WhatYouCanSearch,
    /// The Guest's way to sign in.
    SignIn,
}

/// One entry of the category list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct CategoryView {
    /// The category.
    pub category: SettingsCategory,
    /// For [`SettingsCategory::Server`] natively: the Server it administers.
    pub server: Option<String>,
    /// Its name (`settings-category-*`).
    pub label: Message,
    /// A one-line description (`settings-category-*-note`).
    pub note: Message,
    /// The sections it holds, in order. A section is in one category only.
    pub sections: Vec<SettingsSection>,
}

/// The preferences the web keeps in the browser's storage, whole.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct StoredPreferences {
    /// The theme.
    pub theme: Theme,
    /// The chosen language; `None` follows the browser's.
    pub language: Option<Language>,
    /// The History limit; `None` is the default.
    pub history_limit: Option<u32>,
}

/// A password or API token: `Debug` never shows it.
///
/// With the `json` feature (the wasm boundary only) `Serialize` writes the
/// plain value, because a command that carries a secret must reach the host
/// that sends it to the Server; it exposes the value, so nothing else should
/// enable the feature or serialize a `Secret` into a log or a view.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Deserialize, serde::Serialize))]
pub struct Secret(String);

impl Secret {
    /// Wraps a secret value.
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The secret itself; only for the host's I/O.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// Why a sign-in failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum SignInFailure {
    /// The Server rejected the user name or password.
    InvalidCredentials,
    /// Too many attempts; try again after this many seconds.
    TooManyAttempts {
        /// Seconds until the next attempt is allowed.
        retry_after: u64,
    },
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered with an error or something unexpected.
    ServerError,
    /// SSO only: the user cancelled in the browser or in Settings.
    Cancelled,
    /// SSO only: the browser flow did not finish in time.
    TimedOut,
    /// SSO only: the Server has no OIDC sign-in configured.
    SsoUnavailable,
    /// SSO only: the provider or the Server refused the sign-in (unknown
    /// User, access denied, invalid token).
    SsoRefused,
    /// "Continue as guest" only: the Server answered 401, guest access is
    /// off (any more).
    GuestAccessOff,
}

/// Why revoking an API token failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum RevokeFailure {
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered with an error.
    ServerError,
}

/// Why a connection test failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ConnectionFailure {
    /// The Server could not be reached.
    Unreachable,
    /// The Server answered but rejected the stored token.
    Unauthorized,
}

/// What the Server's public `GET /api/v1/server-info` says that the Add
/// Server form needs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ServerInfo {
    /// The Server lets a client with no account search as the Guest
    /// (`guest_access`).
    pub guest_access: bool,
}

/// What a successful connection test found out.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ConnectionInfo {
    /// The Server's version; `None` for Servers without `/api/v1/version`.
    pub version: Option<String>,
    /// The User the stored token belongs to.
    pub username: String,
    /// The User is the Server's Admin (`GET /api/v1/user`): the Server
    /// administration section is shown for the Server.
    pub is_admin: bool,
}

/// The state of a Server's connection test.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum ConnectionStatus {
    /// Not tested yet.
    #[default]
    Untested,
    /// A test is running.
    Testing,
    /// The Server answered.
    Reachable(ConnectionInfo),
    /// The test failed.
    Failed(ConnectionFailure),
}

/// Opaque identity of a Database row, stable across edits and Applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct DatabaseRowId(u32);

/// Opaque identity of a Root row, stable across edits and Applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct RootRowId(u32);

/// A field the user can edit.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum FieldId {
    /// The name of a Database row.
    DatabaseName(DatabaseRowId),
    /// The Scan path of a Root.
    ScanPath(RootRowId),
    /// The Published path of a Root.
    PublishedPath(RootRowId),
    /// The custom Transform ID of a Database (used while its choice is `Custom`).
    TransformId(DatabaseRowId),
    /// The exclusion glob at an index of a Root.
    Exclude(RootRowId, usize),
}

/// A set of common exclusion globs a Root can take in one click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ExcludePreset {
    /// `**/node_modules`.
    NodeModules,
    /// `**/.git`.
    Git,
    /// Common cache directories.
    Caches,
}

impl ExcludePreset {
    /// The globs of the preset.
    pub fn globs(self) -> &'static [&'static str] {
        match self {
            Self::NodeModules => &["**/node_modules"],
            Self::Git => &["**/.git"],
            Self::Caches => &["**/.cache", "**/__pycache__", "**/.gradle", "**/.npm"],
        }
    }
}

/// The Transforms this build offers. Transliteration is not compiled in, so
/// it is not among them.
pub const TRANSFORM_CHOICES: [TransformPreset; 3] = [
    TransformPreset::None,
    TransformPreset::AccentFolding,
    TransformPreset::Custom,
];

/// A path an Update could not scan, with the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct PathError {
    /// The path (Scan path).
    pub path: String,
    /// The error message.
    pub message: String,
}

/// What an Update did, as the host reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct UpdateResult {
    /// When it finished, in seconds since the Unix epoch.
    pub finished_at: u64,
    /// Entries in the new Index.
    pub entries: u64,
    /// How long it took, in milliseconds.
    pub duration_ms: u64,
    /// Per-path errors (the Update still succeeded); the host may list only
    /// the first few.
    pub errors: Vec<PathError>,
    /// Further errors the host counted but did not list.
    pub omitted_errors: u64,
    /// The ID of the Transform the Index was built with (`Index::transform_id`).
    pub transform_id: Option<String>,
}

impl UpdateResult {
    /// Number of per-path errors.
    pub fn error_count(&self) -> usize {
        self.errors.len() + self.omitted_errors as usize
    }
}

/// Why an Update did not produce an Index.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum UpdateFailure {
    /// Another Update of the Database is running.
    Locked,
    /// The Update was stopped; the previous Index is kept.
    Cancelled,
    /// The Update failed; the previous Index is kept.
    Failed {
        /// What went wrong, for the message.
        problem: String,
    },
}

/// What a folder picked by the user is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum PickTarget {
    /// A new Root of this Database.
    NewRoot(DatabaseRowId),
    /// The Scan path of this Root.
    Root(RootRowId),
}

/// A part of a Server's state, as the Server's `config_changed` event names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum ServerConfigPart {
    /// Databases and their Roots.
    Databases,
    /// Users.
    Users,
    /// Access rules.
    Access,
    /// The Admin's Web links (and everyone's own).
    WebLinks,
    /// Server settings (Guest access, Global exclusions).
    Settings,
    /// The User's account Saved searches: the search window's, not
    /// Settings' (ignored here).
    SavedSearches,
}

/// Something that happened, reported by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum SettingsWindowEvent {
    /// A field was edited to a new value.
    FieldEdited {
        /// The field.
        field: FieldId,
        /// Its new value.
        value: String,
    },
    /// Add a Database (named after a free default, without Roots).
    AddDatabase,
    /// The user asked to remove a Database (asks what to do with its Index file).
    RemoveDatabaseRequested {
        /// The Database row.
        database: DatabaseRowId,
    },
    /// The user confirmed the pending removal. The Database goes with the
    /// next Apply; its Index file is deleted after the config was written, if
    /// `delete_index`.
    RemoveDatabaseConfirmed {
        /// Whether to also delete the Database's Index file.
        delete_index: bool,
    },
    /// The user backed out of the removal confirmation.
    RemoveDatabaseCancelled,
    /// Add an empty Root row to a Database.
    AddRoot {
        /// The Database row.
        database: DatabaseRowId,
    },
    /// Add a Root by picking its folder: the model emits `PickFolder`.
    AddRootByPickingRequested {
        /// The Database row.
        database: DatabaseRowId,
    },
    /// Pick another folder for an existing Root: the model emits `PickFolder`.
    PickFolderRequested {
        /// The Root row.
        root: RootRowId,
    },
    /// The user picked a folder (the host sends nothing when the picker is
    /// cancelled). It becomes the Scan path, and the Published path too while
    /// that is still the default.
    FolderPicked {
        /// What the host was asked to pick for.
        target: PickTarget,
        /// The folder.
        path: String,
    },
    /// Remove a Root from its Database.
    RemoveRoot {
        /// The Root row.
        root: RootRowId,
    },
    /// Set "stay on one filesystem".
    OneFilesystemSet {
        /// The Database row.
        database: DatabaseRowId,
        /// The new value.
        value: bool,
    },
    /// Add an exclusion glob (blank ones are ignored).
    ExcludeAdded {
        /// The Root row.
        root: RootRowId,
        /// The glob.
        glob: String,
    },
    /// Remove the exclusion glob at an index.
    ExcludeRemoved {
        /// The Root row.
        root: RootRowId,
        /// The glob's index in the Root's list.
        index: usize,
    },
    /// Add the globs of a preset that the Root does not have yet.
    ExcludePresetAdded {
        /// The Root row.
        root: RootRowId,
        /// The preset.
        preset: ExcludePreset,
    },
    /// Set "Use global exclusions" on a Root.
    RootGlobalExcludeSet {
        /// The Root row.
        root: RootRowId,
        /// The new value.
        value: bool,
    },
    /// The user typed in the Global exclusions add field.
    GlobalExcludeTextEdited {
        /// The text of the add field now.
        text: String,
    },
    /// Add a pattern to the global exclusion list. Acts at once: a valid one
    /// is written to the config file, an invalid one is refused with a
    /// message on the block (blank and repeated ones are ignored). The add
    /// field is emptied unless the pattern was refused.
    GlobalExcludeAdded {
        /// The pattern as typed.
        pattern: String,
    },
    /// Remove the pattern at an index of the global list (written at once).
    GlobalExcludeRemoved {
        /// The pattern's index.
        index: usize,
    },
    /// "Add common development folders": append the preset entries that are
    /// missing, in order (written at once).
    GlobalExcludePresetAdded,
    /// "Update all now": start an Update of every local Database.
    GlobalExcludeUpdateAllRequested,
    /// Choose the Transform of a Database.
    TransformChosen {
        /// The Database row.
        database: DatabaseRowId,
        /// The choice.
        choice: TransformPreset,
    },
    /// "Update now": ask the host to update an applied, unedited Database.
    UpdateNowRequested {
        /// The Database row.
        database: DatabaseRowId,
    },
    /// "Stop" on a queued or running Update of a Database. The window asks
    /// for a confirmation first when the view said so.
    UpdateStopRequested {
        /// The Database row.
        database: DatabaseRowId,
    },
    /// A snapshot of a running Update, also of one started by `locate64
    /// update` or the OS timer.
    UpdateProgress {
        /// The Database's name.
        database: String,
        /// The snapshot, with the previous Entry count and the event clock.
        report: ProgressReport,
    },
    /// An Update ended (successfully or not): one started by `StartUpdate`,
    /// or one started elsewhere that `UpdateProgress` showed.
    UpdateFinished {
        /// The Database's name.
        database: String,
        /// What it did, or why it did not.
        result: Result<UpdateResult, UpdateFailure>,
        /// Now, by the event clock.
        now: SystemTime,
    },
    /// The host knows the result of an earlier Update (sent at startup).
    LastUpdateReported {
        /// The Database's name.
        database: String,
        /// What that Update did.
        result: UpdateResult,
    },
    /// The user set the schedule (also "off"). Schedules are not part of the
    /// config document: they act at once, not on Apply.
    ScheduleSetRequested {
        /// What was typed.
        request: ScheduleRequest,
    },
    /// Ask for the OS timer's status (send when the section opens).
    ScheduleStatusRequested,
    /// The host's answer to `QuerySchedule`: `Ok(None)` when not installed.
    ScheduleStatusReported {
        /// The status, or why it could not be read.
        result: Result<Option<ScheduleStatus>, ScheduleFailure>,
    },
    /// The host's answer to `InstallSchedule` or `RemoveSchedule`.
    ScheduleChanged {
        /// Whether it worked.
        result: Result<(), ScheduleFailure>,
    },
    /// A Remap rule was added at the end of the Server's list. Refused, with
    /// `RemapServerView::error`, when malformed.
    RemapRuleAdded {
        /// The Server's base URL.
        server: String,
        /// The Published-path prefix.
        from: String,
        /// The target on this machine.
        to: String,
    },
    /// The "add a rule" row of the Server's list was typed into (the model
    /// keeps the text, `RemapServerView::new_from` / `new_to`, until the rule
    /// is added).
    RemapNewRuleEdited {
        /// The Server's base URL.
        server: String,
        /// The Published-path prefix as typed.
        from: String,
        /// The target as typed.
        to: String,
    },
    /// A `locate64://` link names a Published path no Remap rule maps: open
    /// at the Remap rules with a rule for `prefix` half-filled
    /// (`RemapView::draft`). Ignored for a Server that is not listed.
    RemapRuleDraftRequested {
        /// The Server's base URL.
        server: String,
        /// The Published-path folder to prefill.
        prefix: String,
    },
    /// The target of the draft rule was typed.
    RemapRuleDraftTargetEdited {
        /// The target on this machine.
        to: String,
    },
    /// The draft rule was confirmed: added like `RemapRuleAdded`, and the
    /// draft stays (with the reason) only if the rule was refused.
    RemapRuleDraftConfirmed,
    /// The draft rule was dropped.
    RemapRuleDraftCancelled,
    /// The Remap rule at `index` was edited.
    RemapRuleEdited {
        /// The Server's base URL.
        server: String,
        /// The rule's position.
        index: usize,
        /// The Published-path prefix.
        from: String,
        /// The target on this machine.
        to: String,
    },
    /// The Remap rule at `index` was deleted.
    RemapRuleRemoved {
        /// The Server's base URL.
        server: String,
        /// The rule's position.
        index: usize,
    },
    /// The rule at `index` was moved to position `to_index` (drag, or
    /// Alt+Up / Alt+Down); the others keep their order.
    RemapRuleMoved {
        /// The Server's base URL.
        server: String,
        /// Where the rule is.
        index: usize,
        /// Where it goes.
        to_index: usize,
    },
    /// The "test a path" box changed.
    RemapTestPathEdited {
        /// The Server's base URL.
        server: String,
        /// The Published path typed.
        path: String,
    },
    /// "Import suggested rules" was pressed. Emits `FetchRemapSuggestions`.
    RemapImportRequested {
        /// The Server's base URL.
        server: String,
    },
    /// The host's answer to `FetchRemapSuggestions`.
    RemapSuggestionsReported {
        /// The Server's base URL.
        server: String,
        /// The suggestions, or why there are none.
        result: Result<Vec<RemapRuleText>, ServerListFailure>,
    },
    /// A suggestion's check box was toggled (not those already in the list).
    RemapSuggestionToggled {
        /// The Server's base URL.
        server: String,
        /// The suggestion's position in `RemapServerView::import`.
        index: usize,
    },
    /// Import the selected suggestions at the end of the list.
    RemapImportConfirmed {
        /// The Server's base URL.
        server: String,
    },
    /// Close the import without importing.
    RemapImportCancelled {
        /// The Server's base URL.
        server: String,
    },
    /// Web: the Server's Remap rules were read from the browser's storage.
    RemapRulesLoaded {
        /// The Server's base URL.
        server: String,
        /// The stored list.
        rules: Vec<RemapRuleText>,
    },
    /// The answer to `LoadWebLinks`: the Admin's list and the User's own.
    WebLinksLoaded {
        /// The Server's base URL.
        server: String,
        /// The Admin's links.
        admin: Vec<WebLinkText>,
        /// The User's own links.
        own: Vec<WebLinkText>,
    },
    /// `LoadWebLinks` failed.
    WebLinksLoadFailed {
        /// The Server's base URL.
        server: String,
    },
    /// Retry after a failed `LoadWebLinks`. Emits `LoadWebLinks`.
    WebLinksReloadRequested {
        /// The Server's base URL.
        server: String,
    },
    /// A link was added at the end of a list. Ignored for a list the viewer
    /// may not edit (the Admin's, for a User) and until the lists loaded.
    WebLinkAdded {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The prefix as typed.
        prefix: String,
        /// The URL as typed.
        url: String,
    },
    /// The link at `index` was edited. Rows with a problem stay in the list,
    /// marked (`WebLinkRowView`).
    WebLinkEdited {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The row.
        index: usize,
        /// The prefix as typed.
        prefix: String,
        /// The URL as typed.
        url: String,
    },
    /// The link at `index` was deleted.
    WebLinkRemoved {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The row.
        index: usize,
    },
    /// Save was pressed on a list. Emits `StoreAdminWebLinks` or
    /// `StoreOwnWebLinks` when the list is edited and every row is valid.
    WebLinksSaveRequested {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
    },
    /// The host's answer to a `StoreAdminWebLinks` or `StoreOwnWebLinks`.
    WebLinksStored {
        /// The Server's base URL.
        server: String,
        /// The list that was stored.
        scope: WebLinkScope,
        /// Whether the Server took it, and why not.
        result: Result<(), WebLinksFailure>,
    },
    /// The "try a path" box was typed into (a Published path).
    WebLinkTestPathEdited {
        /// The Server's base URL.
        server: String,
        /// The path in the box.
        path: String,
    },
    /// "Add a web link for me…" on a folder (the search window's
    /// `SearchWindowCommand::AddWebLink`): open at the Web links with a row
    /// for the folder's Published path in the own list, its URL still to
    /// type. Ignored for the Guest and for a Server that is not listed.
    OwnWebLinkRequested {
        /// The Server's base URL (any spelling that normalises the same).
        server: String,
        /// The folder's Published path.
        prefix: String,
    },
    /// The host's answer to `CheckPathExists`.
    RemapTargetChecked {
        /// The target that was checked.
        path: String,
        /// What was found.
        state: PathState,
    },
    /// Web: the answer to `LoadPreferences` (defaults when nothing is
    /// stored). Only the first answer counts, and it leaves the fields the user
    /// chose before it arrived alone (when there were any, the merged result
    /// is stored with `StorePreferences`); ignored natively.
    PreferencesLoaded(StoredPreferences),
    /// Web: the answer to `ListOwnTokens`.
    OwnTokensListed(Vec<ListedToken>),
    /// Web: `ListOwnTokens` failed.
    OwnTokensListFailed,
    /// Web: the user asked to revoke one of their own tokens. Emits
    /// `RevokeOwnToken`.
    OwnTokenRevokeRequested {
        /// The token's id.
        id: i64,
    },
    /// Web: the Server revoked the token; its row goes.
    OwnTokenRevoked {
        /// The token's id.
        id: i64,
    },
    /// Web: revoking the token failed; its row stays.
    OwnTokenRevokeFailed {
        /// The token's id.
        id: i64,
    },
    /// Web: the user asked to list their own tokens again. Emits
    /// `ListOwnTokens`.
    OwnTokensReloadRequested,
    /// Web: the answer to `LoadOwnEffectiveRules`.
    OwnRulesLoaded(Vec<DatabasePreview>),
    /// Web: `LoadOwnEffectiveRules` failed.
    OwnRulesLoadFailed,
    /// Web: the user asked to load their own rules again. Emits
    /// `LoadOwnEffectiveRules`.
    OwnRulesReloadRequested,
    /// Web: the Guest asked to sign in. Emits `OpenSignIn`; ignored for a User.
    SignInRequested,
    /// Settings were opened, on `category` when given. One this viewer does
    /// not have opens the first.
    SettingsOpened {
        /// The category asked for.
        category: Option<SettingsCategory>,
    },
    /// The web page closed the Settings dialog (the model stays): no category
    /// is open any more, so losing Admin rights says nothing about a page.
    SettingsClosed,
    /// A category was chosen from the list (the first Server category, when
    /// there are several). One this viewer does not have opens the first.
    CategoryChosen(SettingsCategory),
    /// "Add a folder…" (Tools, Indexed folders), or "Edit…" on a Root when
    /// `edit` names it: the add-folder wizard opens on the Server's folders.
    /// Ignored unless the viewer is the Admin of `server` (and, for an edit,
    /// the Database and Root are listed). Emits `BrowseFolder`, and the calls
    /// for what Finish needs that are not there yet (`AdminRequest` List,
    /// `LoadWebLinks`).
    FolderWizardOpened {
        /// The Server's base URL.
        server: String,
        /// The Root to edit; `None` adds one.
        edit: Option<FolderWizardTarget>,
    },
    /// Wizard, Folder: a breadcrumb was clicked or a path typed. Emits
    /// `BrowseFolder`; the folder shown becomes the Scan path once listed.
    FolderWizardBrowseRequested {
        /// The Server path.
        path: String,
    },
    /// Wizard, Folder: a subfolder of the folder shown was opened.
    FolderWizardEntered {
        /// The subfolder's name.
        name: String,
    },
    /// Wizard, Folder: Up.
    FolderWizardUpRequested,
    /// The host's answer to `BrowseFolder`.
    FolderWizardBrowsed {
        /// The path that was asked for.
        path: String,
        /// The listing, or why there is none.
        result: Result<FolderListing, BrowseFailure>,
    },
    /// Wizard: the Source was chosen (ignored for an edit, which stays in its
    /// Database).
    FolderWizardSourceChosen {
        /// The choice.
        source: SourceChoice,
    },
    /// Wizard, Where it shows: the new Database's name was typed (which
    /// chooses a new Database).
    FolderWizardNewDatabaseNamed {
        /// The name as typed.
        name: String,
    },
    /// Wizard, Where it shows: the Published path was typed.
    FolderWizardPublishedEdited {
        /// The path as typed.
        path: String,
    },
    /// Wizard: Next. Ignored while the step is not valid.
    FolderWizardNext,
    /// Wizard: Back.
    FolderWizardBack,
    /// Wizard, What to skip: a preset was switched on or off.
    FolderWizardPresetToggled {
        /// The preset.
        preset: SkipPreset,
    },
    /// Wizard, What to skip: the add field was edited (clears its error).
    FolderWizardPatternTextEdited {
        /// The text as typed.
        text: String,
    },
    /// Wizard, What to skip: a pattern was added. Checked like a Global
    /// exclusion: one that does not compile stays in the field with the
    /// reason; blank and repeated ones are ignored.
    FolderWizardPatternAdded {
        /// The pattern as typed.
        pattern: String,
    },
    /// Wizard, What to skip: a pattern's Remove.
    FolderWizardPatternRemoved {
        /// Its position.
        index: usize,
    },
    /// Wizard, Web link: the prefix was typed.
    FolderWizardWebLinkPrefixEdited {
        /// The prefix as typed.
        prefix: String,
    },
    /// Wizard, Web link: the URL was typed; empty adds no link.
    FolderWizardWebLinkUrlEdited {
        /// The URL as typed.
        url: String,
    },
    /// Wizard: Finish. Emits the Admin call that creates the Database or
    /// replaces it with the Root added or replaced; once the Server accepted
    /// it, `StoreAdminWebLinks` when a link was given. Ignored before the
    /// last step or while a step is invalid.
    FolderWizardFinish,
    /// Wizard: closed (Cancel, Escape, or after Finish by the host).
    FolderWizardClosed,
    /// Native: the Server category of this Server was chosen.
    ServerCategoryChosen {
        /// The Server's base URL.
        server: String,
    },
    /// A theme was picked. Natively writes `[appearance] theme` at once; on
    /// the web emits `StorePreferences` instead. Emits `ThemeChanged`.
    ThemeChosen(Theme),
    /// The OS's light/dark preference, at start and whenever it changes. A
    /// `System` theme follows it: emits `ColorSchemeChanged` when the colours
    /// in use change.
    OsColorSchemeChanged(ColorScheme),
    /// A language was picked, or `None` for "follow the OS or browser"
    /// (removes the key). Natively writes `[appearance] language` at once; on
    /// the web emits `StorePreferences` instead. Emits `LanguageChanged` when
    /// the language in use changes.
    LanguageChosen(Option<Language>),
    /// The History limit field changed (text as typed). Validates only; the
    /// view shows the error while it is typed.
    HistoryLimitEdited(String),
    /// The History limit field was committed (Enter or focus lost): a valid
    /// value is written (natively to the config, on the web with
    /// `StorePreferences`), an invalid one is put back.
    HistoryLimitCommitted,
    /// "Clear History" was pressed; the user is asked to confirm.
    HistoryClearRequested,
    /// The user confirmed clearing History. Emits `ClearHistory`.
    HistoryClearConfirmed,
    /// The user backed out of clearing History.
    HistoryClearCancelled,
    /// Native: the "slow link" toggle changed.
    ThumbnailSlowLinkToggled(bool),
    /// Native: the default network size limit field changed (MB, as typed).
    ThumbnailNetworkLimitEdited(String),
    /// Native: the network size limit field was committed (Enter or focus
    /// lost): a valid value is written, an invalid one is put back.
    ThumbnailNetworkLimitCommitted,
    /// Native: a per-mount size limit was added or changed.
    ThumbnailMountLimitSet {
        /// The mount's path.
        mount: String,
        /// The limit in MB, as typed.
        limit: String,
    },
    /// Native: a per-mount size limit was removed.
    ThumbnailMountLimitRemoved {
        /// The mount's path.
        mount: String,
    },
    /// The window was shown. Natively, each signed-in Server is asked who
    /// the token belongs to (`TestConnection`; the answer's `is_admin` decides
    /// whether the Server administration section is shown), except Servers
    /// whose certificate changed. The connection status shown is not touched.
    Opened,
    /// Admin: the Users of the Server are wanted (section opened, or Refresh).
    /// Emits `AdminRequest { ListUsers }`.
    AdminUsersRequested {
        /// The Server's base URL.
        server: String,
    },
    /// Admin: a User is to be created.
    AdminUserCreateRequested {
        /// The Server's base URL.
        server: String,
        /// The new User's name.
        name: String,
        /// Their password.
        password: Secret,
    },
    /// Admin: a User is to be disabled or enabled.
    AdminUserDisabledSet {
        /// The Server's base URL.
        server: String,
        /// The User.
        name: String,
        /// Whether they are disabled afterwards.
        disabled: bool,
    },
    /// Admin: a User's password is to be reset.
    AdminPasswordResetRequested {
        /// The Server's base URL.
        server: String,
        /// The User.
        name: String,
        /// Their new password.
        password: Secret,
    },
    /// Admin: the delete button of a User; the Admin is asked to confirm.
    AdminUserDeleteRequested {
        /// The Server's base URL.
        server: String,
        /// The User.
        name: String,
    },
    /// Admin: the deletion was confirmed.
    AdminUserDeleteConfirmed {
        /// The Server's base URL.
        server: String,
    },
    /// Admin: the Admin backed out of the deletion.
    AdminUserDeleteCancelled {
        /// The Server's base URL.
        server: String,
    },
    /// Admin: a User's tokens and sessions are wanted (chosen, or Refresh).
    /// Emits `AdminRequest { Credentials(ListTokens) }` and `ListSessions`.
    AdminCredentialsRequested {
        /// The Server's base URL.
        server: String,
        /// The User.
        user: String,
    },
    /// Admin: the revoke button of a User's API token.
    AdminTokenRevoked {
        /// The Server's base URL.
        server: String,
        /// The User.
        user: String,
        /// The token's id.
        id: i64,
    },
    /// Admin: the end button of a User's session.
    AdminSessionEnded {
        /// The Server's base URL.
        server: String,
        /// The User.
        user: String,
        /// The session's id.
        id: i64,
    },
    /// Admin: a one-time sign-in link for a User is wanted (not for the
    /// Admin: that is refused without a call).
    AdminSignInLinkRequested {
        /// The Server's base URL.
        server: String,
        /// The User.
        user: String,
    },
    /// Admin: the sign-in link's dialog was closed; the link is forgotten.
    AdminSignInLinkDismissed {
        /// The Server's base URL.
        server: String,
    },
    /// Access rules: a User was chosen for rule editing. Emits
    /// `AdminRequest { Access(ListRules) }` (and `ListDatabases` the first
    /// time); the Admin has no rules and gets an error instead.
    AccessUserSelected {
        /// The Server's base URL.
        server: String,
        /// The User.
        user: String,
    },
    /// Admin: the Guest access switch is wanted (the section opened, or
    /// refreshed). Emits `AdminRequest { GuestAccess(Get) }`.
    AdminGuestAccessRequested {
        /// The Server's base URL.
        server: String,
    },
    /// Admin: the Guest access switch was flipped. Emits
    /// `AdminRequest { GuestAccess(Set) }`, or nothing while it is locked.
    AdminGuestAccessSet {
        /// The Server's base URL.
        server: String,
        /// Whether guest access is to be on.
        enabled: bool,
    },
    /// Admin: the Public URL is wanted (the section opened, or refreshed).
    /// Emits `AdminRequest { PublicUrl(Get) }`.
    AdminPublicUrlRequested {
        /// The Server's base URL.
        server: String,
    },
    /// Admin: the Public URL was edited. Emits `AdminRequest {
    /// PublicUrl(Set) }`, or nothing while it is locked; empty clears it.
    AdminPublicUrlSet {
        /// The Server's base URL.
        server: String,
        /// The address as typed.
        url: String,
    },
    /// Access rules: the Guest was chosen for rule editing. Emits
    /// `AdminRequest { Access(ListRules { who: Guest }) }` (and `ListDatabases` the
    /// first time).
    AccessGuestSelected {
        /// The Server's base URL.
        server: String,
    },
    /// Access rules: the rule list is filtered to one Database (all when
    /// `None`). Nothing is sent.
    AccessDatabaseSelected {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: Option<String>,
    },
    /// Access rules: a rule is to be added for the selected User.
    AccessRuleAdded {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
        /// The subtree's Published path; `None` for the whole Database.
        path: Option<String>,
        /// Allow or deny.
        effect: AccessEffect,
        /// `metadata` or `content`.
        permission: AccessPermission,
    },
    /// Access rules: a rule is to be replaced.
    AccessRuleReplaced {
        /// The Server's base URL.
        server: String,
        /// The rule's id.
        id: i64,
        /// The Database.
        database: String,
        /// The subtree's Published path; `None` for the whole Database.
        path: Option<String>,
        /// Allow or deny.
        effect: AccessEffect,
        /// `metadata` or `content`.
        permission: AccessPermission,
    },
    /// Access rules: a rule is to be deleted.
    AccessRuleRemoved {
        /// The Server's base URL.
        server: String,
        /// The rule's id.
        id: i64,
    },
    /// Access rules: the effective Rule set of the selected User is wanted,
    /// for one Database or all.
    AccessPreviewRequested {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: Option<String>,
    },
    /// Access rules: the subtree picker is opened on a Database, at its top.
    AccessPickerOpened {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
    },
    /// Access rules: the picker goes into a folder (or up, with `parent`).
    AccessPickerEntered {
        /// The Server's base URL.
        server: String,
        /// The folder's Published path.
        path: String,
    },
    /// Access rules: the picker is closed.
    AccessPickerClosed {
        /// The Server's base URL.
        server: String,
    },
    /// Databases: the Server's Databases are wanted (section opened, or
    /// Refresh). Emits `AdminRequest { Databases(List) }` and `Status`.
    ServerDatabasesRequested {
        /// The Server's base URL.
        server: String,
    },
    /// Databases: a Database is to be created.
    ServerDatabaseCreated {
        /// The Server's base URL.
        server: String,
        /// Its definition.
        spec: ServerDatabaseSpec,
    },
    /// Databases: a Database's definition is to be replaced. Refused, with
    /// the reason, for one the seed file or the environment manages.
    ServerDatabaseReplaced {
        /// The Server's base URL.
        server: String,
        /// Its definition (the name picks the Database).
        spec: ServerDatabaseSpec,
    },
    /// Databases: the delete button of a Database; the Admin is asked to
    /// confirm.
    ServerDatabaseDeleteRequested {
        /// The Server's base URL.
        server: String,
        /// The Database.
        name: String,
    },
    /// Databases: the deletion was confirmed.
    ServerDatabaseDeleteConfirmed {
        /// The Server's base URL.
        server: String,
    },
    /// Databases: the Admin backed out of the deletion.
    ServerDatabaseDeleteCancelled {
        /// The Server's base URL.
        server: String,
    },
    /// Databases: "Stop" on a queued or running Update of a Database.
    ServerUpdateStopRequested {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
    },
    /// Databases: the full progress of a running Update (SSE `update_detail`,
    /// sent to the Admin only).
    ServerUpdateDetailReceived {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
        /// The snapshot, with the previous Entry count and the event clock.
        report: ProgressReport,
    },
    /// The Server told it changed (SSE `config_changed`): what the window
    /// already shows of `part` is asked for again. A section the Admin has
    /// not opened is not asked for (it loads when opened); unsaved edits of
    /// Web links are kept.
    ServerConfigChanged {
        /// The Server's base URL.
        server: String,
        /// What changed.
        part: ServerConfigPart,
        /// The Database it concerns, if one.
        database: Option<String>,
    },
    /// The signed-in User is now (or no longer) the Admin of `server`, as
    /// `GET /api/v1/user` says (the web page asks again when the Server says
    /// its Users changed and when the session is checked). The Server
    /// administration pages appear or go; one that was open closes and
    /// `NotifyAdminLost` asks for a note. The Guest is never the Admin.
    ServerAdminChanged {
        /// The Server's base URL.
        server: String,
        /// Whether the User administers it.
        admin: bool,
    },
    /// Databases: an Update ended (SSE `update_finished`, `update_failed`,
    /// `update_cancelled`). Asks the Server for the status and the
    /// Database's history.
    ServerUpdateFinished {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
        /// How it ended.
        outcome: UpdateOutcome,
        /// Now, by the event clock.
        now: SystemTime,
    },
    /// Databases: the user typed in the Server's Global exclusions add field.
    ServerGlobalExcludeTextEdited {
        /// The Server's base URL.
        server: String,
        /// The text of the add field now.
        text: String,
    },
    /// Databases: add a pattern to the Server's Global exclusions (sent at
    /// once; the Server's 400 shows per pattern). Blank and repeated ones
    /// are ignored; refused with the reason while the seed file or an
    /// environment variable manages the list.
    ServerGlobalExcludeAdded {
        /// The Server's base URL.
        server: String,
        /// The pattern as typed.
        pattern: String,
    },
    /// Databases: remove the pattern at an index of the Server's list.
    ServerGlobalExcludeRemoved {
        /// The Server's base URL.
        server: String,
        /// The pattern's index.
        index: usize,
    },
    /// Databases: "Add common development folders" on the Server's list.
    ServerGlobalExcludePresetAdded {
        /// The Server's base URL.
        server: String,
    },
    /// Databases: "Update all now": an Update of every Server Database.
    ServerGlobalExcludeUpdateAllRequested {
        /// The Server's base URL.
        server: String,
    },
    /// Databases: "Update now" on a Database.
    ServerUpdateTriggered {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
    },
    /// Databases: the host's progress timer fired (send while any Database
    /// of the view has an Update line). Emits the status call; when an Update has
    /// finished, the Database's history is read as well.
    ServerUpdateProgressRequested {
        /// The Server's base URL.
        server: String,
        /// Now, by the event clock (a status poll tells a running Update
        /// by when it was first seen).
        now: SystemTime,
    },
    /// Databases: the history of a Database is wanted.
    ServerUpdateHistoryRequested {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
    },
    /// Databases: the suggested Remap rules of a Database are replaced.
    ServerRemapSuggestionsSet {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
        /// All the rules.
        rules: Vec<ServerRemapSuggestion>,
    },
    /// The host's answer to `AdminRequest`.
    AdminResponded {
        /// The Server's base URL.
        server: String,
        /// The call this answers (without any password).
        call: AdminCall,
        /// What the Server returned.
        result: Result<AdminOutcome, AdminFailure>,
    },
    /// Apply the edits.
    Apply,
    /// Discard the edits since the last Apply.
    Cancel,
    /// The user submitted the add-Server form.
    SignInSubmitted {
        /// The Server's base URL, as typed.
        url: String,
        /// The User name.
        username: String,
        /// The password; only ever forwarded in [`SettingsWindowCommand::SignIn`].
        password: Secret,
    },
    /// Servers: the sync options of a signed-in Server are wanted again
    /// (Refresh; the page's first listing is asked on `Opened`, after a
    /// sign-in and after a reload that brings a signed-in Server). Emits `FetchSyncDatabases`. Ignored for a Server
    /// without an API token (a guest Server has no User) and for unknown ones.
    SyncOptionsRequested {
        /// The Server's base URL.
        server: String,
    },
    /// The host's answer to `FetchSyncDatabases`.
    SyncDatabasesReported {
        /// The Server's base URL, as in the command.
        server: String,
        /// The `request` of the command this answers; an answer to an older
        /// request (or to one whose listing was dropped) is ignored.
        request: u64,
        /// The Databases the User sees, or why they could not be listed.
        result: Result<Vec<SyncDatabaseInfo>, ServerListFailure>,
    },
    /// A sync toggle was switched. Writes the config at once. The two options
    /// only apply to a kept Synced index. Turning "keep" off offers to delete
    /// the Synced index (`SyncIndexDeletion`).
    SyncOptionToggled {
        /// The Server's base URL.
        server: String,
        /// The Database's name.
        database: String,
        /// Which toggle.
        option: SyncOption,
        /// Its new state.
        on: bool,
    },
    /// The user confirmed deleting a Synced index offered for deletion.
    /// Emits `DeleteSyncedIndex`, unless the Database is marked again by now.
    SyncIndexDeletionConfirmed {
        /// The Server's base URL, as in the offer.
        server: String,
        /// The Database's name, as in the offer.
        database: String,
    },
    /// The host's answer to `DeleteSyncedIndex` when the deletion failed (it
    /// sends nothing when it worked). The Server's section says so.
    SyncIndexDeletionFailed {
        /// The Server's base URL, as in the command.
        server: String,
        /// The Database's name, as in the command.
        database: String,
    },
    /// The user kept the Synced index that was offered for deletion.
    SyncIndexDeletionDeclined {
        /// The Server's base URL, as in the offer.
        server: String,
        /// The Database's name, as in the offer.
        database: String,
    },
    /// The add-Server form's URL was entered: the model asks the Server what
    /// it offers (`LookUpServerInfo`).
    ServerInfoRequested {
        /// The Server's base URL, as typed.
        url: String,
    },
    /// The add-Server form's URL text was edited (every change, not only a
    /// finished entry): an offer made for another URL is withdrawn at once.
    ServerUrlEdited {
        /// The URL field's whole text.
        text: String,
    },
    /// The host's answer to `LookUpServerInfo`. A failure makes no
    /// "Continue as guest" offer, and the URL can be asked about again.
    ServerInfoReceived {
        /// The Server's base URL, as in the command.
        url: String,
        /// What the Server said.
        result: Result<ServerInfo, ConnectionFailure>,
    },
    /// The user chose "Continue as guest" for the Server the form offers it
    /// for. Ignored without the offer, and for a Server that has an API token.
    GuestSignInSubmitted {
        /// The Server's base URL, as typed.
        url: String,
    },
    /// The host reached the Server as the Guest (`GET /api/v1/user` answered
    /// `{"guest": true}`): the Server is stored with no token.
    GuestSignInSucceeded {
        /// The Server's base URL, as in the `ConnectAsGuest` command.
        url: String,
    },
    /// The user asked to sign in through the Server's OIDC provider
    /// ("Sign in with SSO"); needs only the URL.
    SsoSignInSubmitted {
        /// The Server's base URL, as typed.
        url: String,
    },
    /// The user gave up waiting for the browser flow.
    SsoSignInCancelled,
    /// The host exchanged the password (or finished the SSO flow) for an API token.
    SignInSucceeded {
        /// The Server's base URL, as in the `SignIn` command.
        url: String,
        /// The signed-in User.
        username: String,
        /// The API token's id, for revoking it later.
        token_id: i64,
        /// The API token's value.
        token: Secret,
    },
    /// The sign-in did not succeed.
    SignInFailed {
        /// Why.
        reason: SignInFailure,
    },
    /// Instead of the answer to a `SignIn` to a Server that has no pin: its
    /// certificate failed verification. The model asks the user whether to
    /// pin it (`CertificatePrompt`); until then nothing is stored.
    CertificateUntrusted {
        /// The Server's base URL, as in the `SignIn` command.
        url: String,
        /// The SHA-256 fingerprint of the certificate the Server presented.
        fingerprint: Fingerprint,
    },
    /// The user confirmed the fingerprint of the pending
    /// [`CertificatePrompt`]: the sign-in is retried trusting exactly that
    /// certificate, and it is pinned with the Server entry once it works.
    /// Send the `url` and `fingerprint` the user was shown; a confirmation
    /// for anything else than the open prompt is ignored.
    TrustCertificateConfirmed {
        /// The Server the prompt was about.
        url: String,
        /// The fingerprint the user saw and confirmed.
        fingerprint: Fingerprint,
    },
    /// The user turned the pending [`CertificatePrompt`] down.
    TrustCertificateDeclined,
    /// Instead of the answer to any command that carried a `pin`: the Server
    /// presented another certificate. A hard error: the model sends no more
    /// requests to this Server until `TrustNewCertificateRequested`.
    CertificateChanged {
        /// The Server's base URL.
        url: String,
        /// The pin the command carried.
        pinned: Fingerprint,
        /// The SHA-256 fingerprint of the certificate presented now.
        presented: Fingerprint,
    },
    /// The user explicitly trusts the certificate a Server presented in place
    /// of its pinned one (`CertificateChanged`): it replaces the pin.
    TrustNewCertificateRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The user asked to test a Server's connection.
    TestConnectionRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The host's connection test of a token Server finished (the answer to
    /// `TestConnection`).
    ConnectionTested {
        /// The Server's base URL.
        url: String,
        /// What it found.
        result: Result<ConnectionInfo, ConnectionFailure>,
    },
    /// The host's test of a guest Server finished (the answer to
    /// `TestGuestConnection`; a 401 is `ConnectionFailure::Unauthorized`).
    /// Ignored for a Server that is not a guest Server (any more), so a late
    /// answer cannot touch a Server signed in since.
    GuestConnectionTested {
        /// The Server's base URL.
        url: String,
        /// What it found.
        result: Result<ConnectionInfo, ConnectionFailure>,
    },
    /// The user asked to remove a Server (asks for confirmation).
    RemoveServerRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The user confirmed the pending removal.
    RemoveServerConfirmed {
        /// Whether to also delete the Server's Synced indexes.
        delete_synced_indexes: bool,
    },
    /// The user backed out of the removal confirmation, or abandoned a
    /// sign-out / removal whose revoke failed.
    RemoveServerCancelled,
    /// The user asked to sign out of a Server (keeps the entry and Synced indexes).
    SignOutRequested {
        /// The Server's base URL.
        url: String,
    },
    /// The host's answer to `RevokeToken`. The host answers every
    /// `RevokeToken`; answers matching no revoke the model waits for are
    /// ignored. A token the Server no longer knows (404) counts as `Ok`.
    TokenRevoked {
        /// The Server's base URL.
        url: String,
        /// The id of the token that was revoked.
        token_id: i64,
        /// Whether the revoke worked.
        result: Result<(), RevokeFailure>,
    },
    /// After a failed revoke, sign out / remove anyway.
    ProceedWithoutRevoking,
    /// The host could not write the config file. A failed Apply is taken back;
    /// after a failed Server change the model keeps its state and Apply
    /// retries the write.
    ConfigWriteFailed {
        /// The `id` of the `WriteConfig` command.
        id: u64,
    },
    /// The user asked to close the window.
    CloseRequested,
    /// The user confirmed closing with unapplied changes: they are discarded.
    CloseConfirmed,
    /// The user backed out of the close confirmation.
    CloseCancelled,
    /// The config file changed on disk (the host watches it); `text` is its
    /// new content. The host may also report the model's own writes.
    ConfigReloaded {
        /// The file's new content.
        text: String,
    },
    /// After an external change while dirty: discard the edits and take the
    /// file's content.
    ExternalChangeReload,
    /// After an external change while dirty: keep the edits; the next Apply
    /// writes them over the file's content.
    ExternalChangeOverwrite,
    /// The user asked to open the config file in their editor.
    OpenConfigFileRequested,
    /// "Open folder" beside the Local data directory was pressed.
    OpenLocalDataDirRequested,
    /// The user asked to register or unregister the `locate64://` handler.
    /// Emits `SetProtocolRegistration`; ignored while one is running.
    ProtocolRegistrationRequested {
        /// Register, or unregister.
        register: bool,
    },
    /// The host's answer to `CheckProtocolRegistration` and
    /// `SetProtocolRegistration`.
    ProtocolRegistrationReported {
        /// Whether this program is the registered handler now.
        registered: bool,
        /// The change asked for did not work.
        failed: bool,
    },
    /// The host wrote the config file.
    ConfigWritten {
        /// The `id` of the `WriteConfig` command.
        id: u64,
    },
    /// The host could not store the API token of the sign-in that just
    /// succeeded: the Server is left (or put) signed out.
    SecretStoreFailed {
        /// The Server's base URL.
        url: String,
    },
}

/// A side effect the host should perform.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum SettingsWindowCommand {
    /// Write the config file (atomically) with this document.
    WriteConfig {
        /// Identifies the write in `ConfigWritten` / `ConfigWriteFailed`.
        id: u64,
        /// The whole TOML document.
        text: String,
    },
    /// Sign in (`POST /api/v1/session`, which sets a session cookie), then
    /// create an API token named `token_name` (`POST /api/v1/tokens`, which
    /// needs the cookie and an `X-Locate64-Csrf` header) and end the session
    /// (`DELETE /api/v1/session`, same headers). Answer with `SignInSucceeded`
    /// or `SignInFailed`.
    SignIn {
        /// The Server's base URL, normalised.
        url: String,
        /// The User name.
        username: String,
        /// The password: carried by this command and no other.
        password: Secret,
        /// The name for the new API token.
        token_name: String,
        /// The certificate to accept instead of the system's roots: the
        /// Server's pin, or the fingerprint the user just confirmed. Report a
        /// certificate that is not this one with `CertificateChanged`, and,
        /// without a pin, one the system does not trust with
        /// `CertificateUntrusted`.
        pin: Option<Fingerprint>,
    },
    /// Sign in through the Server's OIDC provider: start a listener on a
    /// loopback port, open the system browser at the Server's OIDC login with
    /// that loopback address as the place to return to, wait for the result
    /// (give up after a few minutes with `SignInFailure::TimedOut`), then
    /// create an API token named `token_name` as `SignIn` does. Answer with
    /// `SignInSucceeded` (carrying the User the Server mapped the subject to)
    /// or `SignInFailed`; certificates are reported as for `SignIn`.
    SsoSignIn {
        /// The Server's base URL, normalised.
        url: String,
        /// The name for the new API token.
        token_name: String,
        /// The certificate to accept, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// `GET /api/v1/server-info` (no credentials). Answer with
    /// `ServerInfoReceived`. Certificates are reported as for `SignIn`
    /// (`CertificateUntrusted` without a pin, `CertificateChanged` with one),
    /// so a self-signed Server can be looked up: the user confirms its
    /// fingerprint and the lookup is sent again with it as the pin.
    LookUpServerInfo {
        /// The Server's base URL, normalised.
        url: String,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Check that the Server serves the Guest: `GET /api/v1/user` with no
    /// credentials must answer `{"guest": true}`. Answer with
    /// `GuestSignInSucceeded` or `SignInFailed` (a 401 is
    /// `SignInFailure::GuestAccessOff`); certificates are reported as for
    /// `SignIn`. Nothing is stored.
    ConnectAsGuest {
        /// The Server's base URL, normalised.
        url: String,
        /// The certificate to accept, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Test a guest Server: `GET /api/v1/user` with no credentials. Answer
    /// with `GuestConnectionTested`; a 401 is `ConnectionFailure::Unauthorized`
    /// and the `username` of the info is empty. Certificate problems: another
    /// certificate than the `pin` is `CertificateChanged`; a certificate that
    /// fails verification with no `pin` is answered `GuestConnectionTested`
    /// with `Err(ConnectionFailure::Unreachable)`, never
    /// `CertificateUntrusted` (that prompt belongs to sign-in and the Add
    /// Server lookup).
    TestGuestConnection {
        /// The Server's base URL.
        url: String,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Stop the pending `SsoSignIn` of this Server: close its listener.
    /// No answer is expected.
    CancelSsoSignIn {
        /// The Server's base URL.
        url: String,
    },
    /// Store the API token (in the OS keychain or the `0600` token file).
    StoreSecret {
        /// The Server's base URL (the entry's key).
        url: String,
        /// The API token.
        secret: Secret,
        /// Where to put it.
        storage: TokenStorage,
    },
    /// Delete the stored API token.
    DeleteSecret {
        /// The Server's base URL.
        url: String,
        /// Where it is kept.
        storage: TokenStorage,
    },
    /// Test reachability and the User with the stored token: `GET
    /// /api/v1/version` (public; absent on older Servers, then the version is
    /// unknown) and `GET /api/v1/user`. Answer with `ConnectionTested`.
    TestConnection {
        /// The Server's base URL.
        url: String,
        /// Where the token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Revoke an API token (`DELETE /api/v1/tokens/{id}`), authenticating
    /// with the stored token. Do this before any `StoreSecret` or
    /// `DeleteSecret` that follows. Always answer with `TokenRevoked`; when
    /// the revoke was issued because of a repeated sign-in the model ignores
    /// the answer.
    RevokeToken {
        /// The Server's base URL.
        url: String,
        /// The id of the token to revoke.
        token_id: i64,
        /// Where the token used to authenticate is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Open the folder picker; answer with `FolderPicked` (nothing when cancelled).
    PickFolder {
        /// What the folder is for; send it back with the answer.
        target: PickTarget,
    },
    /// Delete the Index file of a Database that was removed (after the config
    /// no longer names it was written).
    DeleteIndex {
        /// The Database's name.
        database: String,
    },
    /// Update a Database now, as `locate64 update <database>` would, reading
    /// the config file. Report with `UpdateProgress` and `UpdateFinished`.
    StartUpdate {
        /// The Database's name.
        database: String,
    },
    /// Stop the Update of a Database. A running one ends with
    /// `UpdateFinished` (`UpdateFailure::Cancelled`); a queued one just
    /// leaves the host's queue and nothing is reported (the window has
    /// already dropped it).
    StopUpdate {
        /// The Database's name.
        database: String,
    },
    /// Tell the user they are no longer the Admin of the Server, and the page
    /// of its administration they had open is gone.
    NotifyAdminLost {
        /// The Server's base URL.
        server: String,
    },
    /// Tell the user how an Update ended (a desktop notification).
    NotifyUpdate {
        /// The Server's base URL; `None` for a local Database.
        server: Option<String>,
        /// The Database's name.
        database: String,
        /// How it ended.
        outcome: UpdateOutcome,
    },
    /// Register the OS timer: `locate64 schedule install --daily HH:MM` or
    /// `--every Nh`. Answer with `ScheduleChanged`.
    InstallSchedule {
        /// When it fires.
        schedule: ScheduleSetting,
    },
    /// Unregister the OS timer: `locate64 schedule remove`. Answer with
    /// `ScheduleChanged`.
    RemoveSchedule,
    /// Read the OS timer: `locate64 schedule status`. Answer with
    /// `ScheduleStatusReported`.
    QuerySchedule,
    /// Native: check that a Remap target exists on this machine (off the UI
    /// thread; a dead share may hang). Answer with `RemapTargetChecked`.
    CheckPathExists {
        /// The target, as the rule has it.
        path: String,
    },
    /// Web: read the Server's Remap rules from the browser's storage and
    /// answer with `RemapRulesLoaded` (an empty list when there are none).
    /// Emitted once per `Platform::remap_servers` when the model is made.
    LoadRemapRules {
        /// The Server's base URL.
        server: String,
    },
    /// Web: keep the Server's Remap rules in the browser's storage
    /// (`localStorage`, keyed by the Server URL), replacing what is there.
    StoreRemapRules {
        /// The Server's base URL.
        server: String,
        /// The whole list, in order.
        rules: Vec<RemapRuleText>,
    },
    /// Wizard: list a Server folder (`GET /api/v1/admin/browse?path=`) with
    /// the Admin's token or session. Answer with `FolderWizardBrowsed`.
    BrowseFolder {
        /// The Server's base URL.
        server: String,
        /// The absolute path on the Server.
        path: String,
        /// Where the Server's API token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `AdminRequest`.
        pin: Option<Fingerprint>,
    },
    /// Fetch the Server's Web links (`GET /api/v1/web-links`, `{admin, own}`)
    /// with the signed-in token or session. Answer with `WebLinksLoaded` or
    /// `WebLinksLoadFailed`. Emitted for each Server the viewer is signed in
    /// to (not the Guest), once the Web links category is open.
    LoadWebLinks {
        /// The Server's base URL.
        server: String,
        /// Where the Server's API token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `AdminRequest`.
        pin: Option<Fingerprint>,
    },
    /// Replace the Admin's Web links (`PUT /api/v1/admin/web-links`, `{links}`).
    /// Answer with `WebLinksStored`.
    StoreAdminWebLinks {
        /// The Server's base URL.
        server: String,
        /// Where the Server's API token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `AdminRequest`.
        pin: Option<Fingerprint>,
        /// The whole list, in order.
        links: Vec<WebLinkText>,
    },
    /// Replace the User's own Web links (`PUT /api/v1/web-links/own`, `{links}`).
    /// Answer with `WebLinksStored`.
    StoreOwnWebLinks {
        /// The Server's base URL.
        server: String,
        /// Where the Server's API token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `AdminRequest`.
        pin: Option<Fingerprint>,
        /// The whole list, in order.
        links: Vec<WebLinkText>,
    },
    /// Fetch the Server's suggested Remap rules: `GET
    /// /api/v1/databases/{name}/remap-suggestions` for each Database of the
    /// Server (answers `{"database", "rules": [{"from", "to"}]}`), merged in
    /// Database order. Answer with `RemapSuggestionsReported`.
    FetchRemapSuggestions {
        /// The Server's base URL.
        server: String,
        /// Where the Server's API token is kept; `None` on the web, where the
        /// host uses the page's own cookie session and ignores `storage` and `pin`.
        storage: Option<TokenStorage>,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Admin: call the Server's Admin endpoints with the Server's API token.
    /// Answer with `AdminResponded` carrying `action.call()`.
    AdminRequest {
        /// The Server's base URL.
        server: String,
        /// Where the Server's API token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
        /// The call.
        action: AdminAction,
    },
    /// The config file now holds a different `[history] limit` (written natively):
    /// the host applies it to the open search window and the History file.
    HistoryLimitChanged {
        /// The new limit.
        limit: u32,
    },
    /// The theme in effect changed (chosen, or the config was reloaded).
    ThemeChanged {
        /// The new theme.
        theme: Theme,
    },
    /// The colours in effect changed (the theme, or the OS preference under
    /// the `System` theme).
    ColorSchemeChanged {
        /// The colours now in use.
        scheme: ColorScheme,
    },
    /// The language in effect changed.
    LanguageChanged {
        /// The new language.
        language: Language,
    },
    /// Web: read the stored preferences and answer with `PreferencesLoaded`.
    /// Emitted once, when the model is made.
    LoadPreferences,
    /// Web: keep these preferences in the browser's storage (`localStorage`),
    /// replacing what is there. Emitted instead of `WriteConfig` when the
    /// theme, language or History limit is set.
    StorePreferences(StoredPreferences),
    /// Web: list the signed-in User's own API tokens (`GET /api/v1/tokens`).
    /// Answer with `OwnTokensListed` or `OwnTokensListFailed`. Emitted once,
    /// when the model is made.
    ListOwnTokens,
    /// Web: fetch the viewer's own effective Rule set
    /// (`GET /api/v1/user/effective-rules`). Answer with `OwnRulesLoaded` or
    /// `OwnRulesLoadFailed`. Emitted when "What you can search" (or "What
    /// guests see") is first opened.
    LoadOwnEffectiveRules,
    /// Web: take the Guest to the sign-in page.
    OpenSignIn,
    /// Web: revoke one of the User's own API tokens
    /// (`DELETE /api/v1/tokens/{id}`). Answer with `OwnTokenRevoked` or
    /// `OwnTokenRevokeFailed`.
    RevokeOwnToken {
        /// The token's id.
        id: i64,
    },
    /// Delete the saved History (search-window Queries), after the user
    /// confirmed.
    ClearHistory,
    /// Check whether this program is the registered `locate64://` handler;
    /// answer with `ProtocolRegistrationReported`. Emitted once, when the
    /// model is made, if `Platform::protocol_registration`.
    CheckProtocolRegistration,
    /// Register (or unregister) this program as the per-user `locate64://`
    /// handler; answer with `ProtocolRegistrationReported`.
    SetProtocolRegistration {
        /// Register, or unregister.
        register: bool,
    },
    /// Close the Settings window.
    CloseWindow,
    /// Open the config file in the user's editor.
    OpenInEditor {
        /// The config file.
        path: PathBuf,
    },
    /// Open a folder in the platform file manager.
    OpenFolder {
        /// The folder.
        path: PathBuf,
    },
    /// List the Databases the User sees on the Server (`GET
    /// /api/v1/databases`: `name`, `transform`, `export_size`,
    /// `has_folded_names`; the last two are null until the Export was built).
    /// Answer with `SyncDatabasesReported`.
    FetchSyncDatabases {
        /// The Server's base URL.
        server: String,
        /// Echoed in the answer, so a late one is told from the current.
        request: u64,
        /// Where the Server's API token is kept.
        storage: TokenStorage,
        /// The Server's pin, as for `SignIn`.
        pin: Option<Fingerprint>,
    },
    /// Delete the Synced index of one Database of this Server (the state, the
    /// Index file, and the Chunks only it uses), as `locate64 remote sync
    /// --forget` does.
    DeleteSyncedIndex {
        /// The Server's base URL.
        url: String,
        /// The User the Server was signed in as (a Synced index is per User).
        username: String,
        /// The Server's pin, which names its storage.
        pin: Option<Fingerprint>,
        /// The Database's name.
        database: String,
    },
    /// Delete every Synced index of this Server of this User (the state, the
    /// Index files, and the Chunks only they use), as `DeleteSyncedIndex` does
    /// for one Database.
    DeleteSyncedIndexes {
        /// The Server's base URL.
        url: String,
        /// The User the Server was signed in as (a Synced index is per User).
        username: String,
        /// The Server's pin, which names its storage.
        pin: Option<Fingerprint>,
    },
}

/// One Server of the Servers section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ServerView {
    /// The Server's base URL.
    pub url: String,
    /// The User signed in as (or last signed in as).
    pub username: String,
    /// Whether the Server has an API token.
    pub signed_in: bool,
    /// The Server is used as the Guest, with no token.
    pub guest: bool,
    /// The last connection test.
    pub connection: ConnectionStatus,
    /// Whether "Test connection" can be used now.
    pub test_enabled: bool,
    /// Whether "Sign out" can be used now.
    pub sign_out_enabled: bool,
    /// Whether "Remove" can be used now.
    pub remove_enabled: bool,
    /// The SHA-256 fingerprint of the self-signed certificate pinned for it;
    /// `None` for a Server that is trusted through the system's roots.
    pub pinned_fingerprint: Option<Fingerprint>,
    /// Set when the Server presented another certificate than the pinned
    /// one: a hard error with a "trust new certificate" action.
    pub certificate_changed: Option<CertificateChange>,
}

/// A Server whose certificate failed verification and has no pin yet: the
/// user compares the fingerprint with the one the Server printed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct CertificatePrompt {
    /// The Server's base URL.
    pub url: String,
    /// The fingerprint it presented.
    pub fingerprint: Fingerprint,
}

/// A pinned Server that presents another certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct CertificateChange {
    /// The fingerprint that is pinned.
    pub pinned: Fingerprint,
    /// The fingerprint it presents now.
    pub presented: Fingerprint,
}

/// One exclusion glob of a Root.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ExcludeView {
    /// The glob as edited.
    pub glob: String,
    /// What is wrong with it.
    pub error: Option<Message>,
}

/// One Root of a Database.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct RootView {
    /// The row's identity, for edits.
    pub id: RootRowId,
    /// The Scan path as edited.
    pub scan_path: String,
    /// The Published path as shown: the Scan path while it is the default.
    pub published_path: String,
    /// Whether the Published path still follows the Scan path.
    pub published_is_default: bool,
    /// What is wrong with the Scan path.
    pub scan_path_error: Option<Message>,
    /// What is wrong with the Published path.
    pub published_path_error: Option<Message>,
    /// The exclusion globs in order.
    pub exclude: Vec<ExcludeView>,
    /// "Use global exclusions".
    pub global_exclude: bool,
    /// Help text for the Published path: when to change it (ADR-0006).
    pub published_path_help: Message,
}

/// The Update state of a Database.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct UpdateView {
    /// The compact line and controls of the Update.
    pub row: UpdateRowView,
    /// The detailed Update progress; empty while idle.
    pub details: Vec<UpdateField>,
    /// The last finished Update.
    pub last: Option<UpdateResult>,
    /// Why the last Update attempt did not finish.
    pub failure: Option<Message>,
}

/// One Database row of the Databases section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct DatabaseView {
    /// The row's identity, for edits.
    pub id: DatabaseRowId,
    /// The name as currently edited.
    pub name: String,
    /// What is wrong with this Database as a whole (its name, its Roots
    /// missing), if anything.
    pub error: Option<Message>,
    /// The Roots in order.
    pub roots: Vec<RootView>,
    /// "Stay on one filesystem".
    pub one_filesystem: bool,
    /// Shown while "stay on one filesystem" is off.
    pub one_filesystem_warning: Option<Message>,
    /// The Transform choice.
    pub transform: TransformPreset,
    /// The custom Transform ID as edited (shown while the choice is `Custom`).
    pub transform_custom_id: String,
    /// The choices this build offers.
    pub transform_choices: Vec<TransformPreset>,
    /// What is wrong with the Transform.
    pub transform_error: Option<Message>,
    /// "A change of Transform needs a full Update", while the Index does not
    /// have the Transform of the config yet.
    pub transform_notice: Option<Message>,
    /// Progress and last result.
    pub update: UpdateView,
}

/// Everything a UI renders.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct ViewState {
    /// Databases in config-file order.
    pub databases: Vec<DatabaseView>,
    /// Problems with the document as a whole.
    pub form_errors: Vec<Message>,
    /// Whether there are edits not yet applied.
    pub dirty: bool,
    /// Whether Apply would do something (dirty and valid).
    pub apply_enabled: bool,
    /// The Database whose removal awaits the user's choice about its Index file.
    pub pending_database_removal: Option<DatabaseRowId>,
    /// Servers in URL order.
    pub servers: Vec<ServerView>,
    /// A sign-in is waiting for the host.
    pub server_sign_in_pending: bool,
    /// The pending sign-in is an SSO one: show "Waiting for the browser" with
    /// a Cancel button (`SsoSignInCancelled`).
    pub server_sign_in_sso_pending: bool,
    /// Why the last sign-in failed.
    pub server_sign_in_error: Option<Message>,
    /// What is wrong with the URL of the last submit.
    pub server_url_error: Option<Message>,
    /// The add-Server form offers "Continue as guest" for this Server URL
    /// (its `server-info` said `guest_access`).
    pub guest_offer: Option<String>,
    /// A certificate awaits the user's confirmation before it is pinned.
    pub pending_certificate: Option<CertificatePrompt>,
    /// Shown on the add-Server form when there is no keychain, so tokens go
    /// to a file.
    pub token_storage_note: Option<Message>,
    /// The Server whose removal awaits confirmation.
    pub pending_server_removal: Option<String>,
    /// The Server being signed out of or removed, waiting for its revoke.
    pub server_leaving: Option<String>,
    /// Why that revoke failed; offer "proceed anyway".
    pub server_revoke_error: Option<Message>,
    /// Whether the add-Server form can be submitted now.
    pub sign_in_enabled: bool,
    /// Why the last config write failed.
    pub config_write_error: Option<Message>,
    /// Closing with unapplied changes awaits confirmation (discard / keep editing).
    pub pending_close_confirmation: bool,
    /// The config file changed on disk while there are unapplied changes:
    /// offer "reload" (discards the edits) and "overwrite" (keeps them).
    pub pending_external_change: bool,
    /// The last reload of the config file was not valid TOML and was not taken.
    pub external_config_error: Option<Message>,
    /// Whether "open config file" can be used (the host has a config path).
    pub open_config_enabled: bool,
    /// The Local data directory, when the host has one.
    pub local_data_dir: Option<PathBuf>,
    /// The Schedule section.
    pub schedule: ScheduleView,
    /// The Remap rules section.
    pub remap: RemapView,
    /// The Web links section; `None` for the Guest.
    pub web_links: Option<WebLinksView>,
    /// Per-Database sync options of each signed-in Server, in URL order.
    pub sync: Vec<SyncServerView>,
    /// The Synced indexes whose deletion awaits the user's choice, oldest first.
    pub pending_sync_index_deletions: Vec<SyncIndexDeletion>,
    /// The `locate64://` handler registration; `None` where the host cannot.
    pub protocol: Option<ProtocolView>,
    /// Theme and language.
    pub appearance: AppearanceView,
    /// History limit and Clear History.
    pub history: HistoryView,
    /// The User's own API tokens; `None` natively.
    pub own_tokens: Option<OwnTokensView>,
    /// "What you can search" / "What guests see"; `None` natively.
    pub own_rules: Option<OwnRulesView>,
    /// The parts of the page to show, in order: those of `categories`.
    pub sections: Vec<SettingsSection>,
    /// The categories this viewer and platform have, in list order.
    pub categories: Vec<CategoryView>,
    /// The open category: the one asked for, or the first.
    pub category: SettingsCategory,
    /// The Server of the open category, when it is a Server's.
    pub category_server: Option<String>,
    /// Native thumbnail settings; `None` on the web.
    pub thumbnails: Option<ThumbnailsView>,
    /// Server administration; `None` unless the User is an Admin.
    pub admin: Option<AdminView>,
    /// The Global exclusions block at the top of the Databases section.
    pub global_exclusions: GlobalExclusionsView,
    /// The add-folder wizard, while it is open.
    pub folder_wizard: Option<FolderWizardView>,
}

/// A Root as edited. While `published_edited` is false the Published path
/// follows the Scan path and is left out of the config.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RootState {
    scan_path: String,
    published_path: String,
    published_edited: bool,
    exclude: Vec<String>,
    /// Whether the global list applies (`global_exclude`, default true).
    global_exclude: bool,
}

impl RootState {
    fn new(scan_path: String) -> RootState {
        RootState {
            published_path: canonical_published_path(&scan_path),
            scan_path,
            published_edited: false,
            exclude: Vec::new(),
            global_exclude: true,
        }
    }
}

/// The Database-level fields the user edits. Equality looks at what ends up
/// in the config, so a custom ID typed and then left unused is no edit.
#[derive(Clone, Debug)]
struct DbSettings {
    name: String,
    one_filesystem: bool,
    transform: TransformPreset,
    /// The custom ID (kept while another choice is selected).
    transform_id: String,
}

impl PartialEq for DbSettings {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.one_filesystem == other.one_filesystem
            && self.transform_value() == other.transform_value()
    }
}

impl Eq for DbSettings {}

impl DbSettings {
    /// The `transform` config value; `None` for no Transform (no key).
    fn transform_value(&self) -> Option<&str> {
        match self.transform {
            TransformPreset::None => None,
            preset => Some(preset.config_value(&self.transform_id)),
        }
    }

    /// The ID of the Transform an Update would apply.
    fn resolved_transform_id(&self) -> Option<&str> {
        match self.transform {
            TransformPreset::Custom => Some(&self.transform_id),
            preset => preset.id(),
        }
    }
}

/// A Database as in the last applied document.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DbState {
    settings: DbSettings,
    roots: Vec<RootState>,
}

/// What removing a Database does to its Index file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Removal {
    KeepIndex,
    DeleteIndex,
}

#[derive(Clone)]
struct RootDraft {
    id: RootRowId,
    /// The index of the Root in the applied Database; `None` for new ones.
    applied_index: Option<usize>,
    state: RootState,
}

#[derive(Clone)]
struct DatabaseDraft {
    id: DatabaseRowId,
    /// The Database in the last applied document; `None` for new rows.
    applied: Option<DbState>,
    /// Name and options as edited.
    state: DbSettings,
    roots: Vec<RootDraft>,
    /// Set once the user chose to remove it.
    removal: Option<Removal>,
}

impl RootDraft {
    /// Sets the Scan path; an unedited Published path follows it.
    fn set_scan_path(&mut self, path: String) {
        if !self.state.published_edited {
            self.state.published_path = canonical_published_path(&path);
        }
        self.state.scan_path = path;
    }
}

impl DatabaseDraft {
    /// The Database as it would be applied now.
    fn edited(&self) -> DbState {
        DbState {
            settings: self.state.clone(),
            roots: self.roots.iter().map(|r| r.state.clone()).collect(),
        }
    }

    fn changed(&self) -> bool {
        self.removal.is_some() || self.applied.as_ref() != Some(&self.edited())
    }

    fn live(&self) -> bool {
        self.removal.is_none()
    }
}

/// The settings model.
pub struct SettingsWindow {
    applied: DocumentMut,
    databases: Vec<DatabaseDraft>,
    commands: Vec<SettingsWindowCommand>,
    /// The Servers of `applied`, parsed from its `[servers]` table alone.
    server_defs: Vec<ServerDef>,
    /// Web: the Servers whose Remap rules the browser keeps (`Platform::remap_servers`). Their
    /// suggested rules are fetched with the page's own session: no token storage, no pin.
    web_remap_servers: Vec<String>,
    /// Malformed Remap rules in `applied`: Server, position, problem.
    remap_problems: Vec<(String, usize, RemapProblem)>,
    keychain: bool,
    token_name: String,
    connections: Vec<(String, ConnectionStatus)>,
    /// The sign-in under way, with what it was submitted with. Ending it
    /// drops the password with it.
    sign_in: Option<SignIn>,
    sign_in_error: Option<Message>,
    url_error: Option<Message>,
    /// The URL a `server-info` lookup is under way for.
    info_lookup: Option<String>,
    /// The URL whose `server-info` allows the Guest.
    guest_offer: Option<String>,
    /// The certificate of a Server the lookup found untrusted, while the user
    /// decides and after they confirmed it, until the URL changes or a
    /// sign-in to it succeeds. Never replaces a stored pin.
    info_trust: Option<InfoTrust>,
    /// Pinned Servers that presented another certificate, with both
    /// fingerprints, until the user trusts the new one.
    changed_certificates: Vec<(String, CertificateChange)>,
    /// The Server whose removal awaits confirmation.
    pending_removal: Option<String>,
    leaving: Option<Leaving>,
    /// The last sign-in whose token the host is storing: the URL and whether
    /// the Server was already known.
    storing: Option<Storing>,
    /// Config writes the host has not answered yet, oldest first.
    pending_writes: Vec<PendingWrite>,
    next_write_id: u64,
    write_error: Option<Message>,
    next_row_id: u32,
    next_root_id: u32,
    pending_removal_row: Option<DatabaseRowId>,
    /// Why the last pattern typed into the Global exclusions block was refused.
    global_error: Option<Message>,
    /// The text of the Global exclusions add field.
    global_add_text: String,
    local_data_dir: Option<PathBuf>,
    config_path: Option<PathBuf>,
    pending_close: bool,
    /// Update state per Database name.
    updates: BTreeMap<DatabaseRowId, UpdateState>,
    /// The document the file changed to while there were unapplied edits.
    pending_external_doc: Option<DocumentMut>,
    external_error: Option<Message>,
    schedule: ScheduleSection,
    remap: RemapSection,
    web_links: WebLinksSection,
    /// The add-folder wizard, while it is open.
    wizard: Option<FolderWizard>,
    /// Servers whose wizard was closed or finished since their category was
    /// last opened: an empty Server does not open it again by itself.
    wizard_dismissed: std::collections::BTreeSet<String>,
    /// A wizard asked for before the Server was known to be administered
    /// (the connection test has not answered yet): opened once it is.
    pending_wizard: Option<(String, Option<FolderWizardTarget>)>,
    /// Web: the page's own Server when the viewer is its Admin or the page
    /// has Remap rules for it (`Platform::admin_servers`, `remap_servers`).
    web_link_servers: Vec<String>,
    sync: SyncSection,
    protocol: ProtocolSection,
    preferences: PreferencesSection,
    web: bool,
    local_search: bool,
    viewer: Viewer,
    /// The category asked for (and the Server's, for a Server category).
    wanted_category: Option<(SettingsCategory, Option<String>)>,
    /// The web's stored preferences were answered, or the user chose one.
    preferences_answered: bool,
    chosen: preferences::Chosen,
    own_tokens: OwnTokens,
    own_rules: OwnRules,
    admin: AdminSection,
    /// Theme and language the host was last told (or started with).
    announced: preferences::Effective,
    /// The `[history] limit` the host was last told (or started with).
    announced_history_limit: u32,
}

#[derive(Default)]
struct UpdateState {
    /// The name the running Update was started under (the Database may be
    /// renamed meanwhile).
    started_as: Option<String>,
    control: UpdateControl,
    last: Option<UpdateResult>,
    failure: Option<UpdateFailure>,
}

impl UpdateState {
    fn running(&self) -> bool {
        self.control.is_active()
    }
}

/// A `WriteConfig` in flight. An Apply remembers the state before it, to go
/// back to if it fails; Server changes have side effects that already
/// happened, so they are never taken back.
struct PendingWrite {
    id: u64,
    /// The document written, to recognise its echo from the file watcher.
    text: String,
    before_apply: Option<Snapshot>,
    /// Index files to delete once the write worked.
    delete_indexes: Vec<String>,
    /// The `[history] limit` of `text`.
    history_limit: u32,
}

struct Snapshot {
    applied: DocumentMut,
    databases: Vec<DatabaseDraft>,
}

#[derive(Clone, Copy)]
enum LeaveKind {
    SignOut,
    Remove { delete_synced_indexes: bool },
}

/// A sign-out or removal in progress.
struct SignIn {
    /// The Server's normalised URL.
    url: String,
    kind: SignInKind,
    /// The certificate the host was told to accept.
    pin: Option<Fingerprint>,
    /// The fingerprint the user confirmed for this sign-in, to be pinned
    /// with the Server entry once it works.
    confirmed: Option<Fingerprint>,
    stage: SignInStage,
}

enum SignInKind {
    Password { username: String, password: Secret },
    Sso,
    Guest,
}

enum SignInStage {
    /// The host is working on it.
    InFlight,
    /// The certificate failed verification; the user is asked.
    AwaitingTrust(Fingerprint),
}

impl SignIn {
    fn is_in_flight(&self) -> bool {
        matches!(self.stage, SignInStage::InFlight)
    }

    fn in_flight(&self, url: &str) -> bool {
        self.url == url && matches!(self.stage, SignInStage::InFlight)
    }
}

/// The sign-in whose token the host is storing.
struct Storing {
    url: String,
    /// The Server was in the config before.
    existed: bool,
    /// ... as a guest Server.
    was_guest: bool,
}

/// A self-signed Server's certificate met by the Add Server lookup.
struct InfoTrust {
    url: String,
    fingerprint: Fingerprint,
    /// The user confirmed it: the lookup and the sign-in carry it as the pin.
    confirmed: bool,
}

struct Leaving {
    url: String,
    kind: LeaveKind,
    /// The token being revoked.
    token_id: Option<i64>,
    revoke_failed: bool,
}

impl Leaving {
    fn matches(&self, url: &str, token_id: i64) -> bool {
        self.url == url && self.token_id == Some(token_id)
    }
}

impl SettingsWindow {
    /// A model over the config document `config_text`.
    pub fn new(config_text: &str, mut platform: Platform) -> Result<SettingsWindow, ConfigError> {
        if platform.web {
            // the web has Remap rules in the browser and no native thumbnails
            platform.remap_in_web_storage = true;
            platform.native_thumbnails = false;
            platform.schedule_backend = false;
            platform.protocol_registration = false;
        }
        let applied: DocumentMut = config_text
            .parse()
            .map_err(|e: toml_edit::TomlError| ConfigError::Syntax(e.to_string()))?;
        let mut window = SettingsWindow {
            next_row_id: 0,
            next_root_id: 0,
            pending_removal_row: None,
            global_error: None,
            global_add_text: String::new(),
            config_path: platform.config_path,
            local_data_dir: platform.local_data_dir,
            pending_close: false,
            updates: BTreeMap::new(),
            pending_external_doc: None,
            external_error: None,
            schedule: ScheduleSection::new(platform.schedule_backend),
            remap: RemapSection::new(platform.remap_in_web_storage),
            web_links: WebLinksSection::default(),
            wizard: None,
            wizard_dismissed: Default::default(),
            pending_wizard: None,
            web_link_servers: if platform.web {
                let mut servers = platform.remap_servers.clone();
                for s in &platform.admin_servers {
                    if !servers.contains(s) {
                        servers.push(s.clone());
                    }
                }
                servers
            } else {
                Vec::new()
            },
            sync: SyncSection::default(),
            protocol: ProtocolSection::default(),
            preferences: PreferencesSection::new(
                !platform.native_thumbnails,
                platform.os_language.clone(),
            ),
            web: platform.web,
            local_search: platform.local_search,
            viewer: platform.viewer,
            wanted_category: None,
            preferences_answered: false,
            chosen: preferences::Chosen::default(),
            own_tokens: OwnTokens::default(),
            own_rules: OwnRules::default(),
            admin: AdminSection::new(if platform.viewer.is_guest() {
                &[]
            } else {
                &platform.admin_servers
            }),
            announced: preferences::Effective::default(),
            announced_history_limit: HISTORY_LIMIT_DEFAULT,
            server_defs: Vec::new(),
            web_remap_servers: if platform.remap_in_web_storage {
                platform.remap_servers.clone()
            } else {
                Vec::new()
            },
            remap_problems: Vec::new(),
            applied,
            databases: Vec::new(),
            commands: Vec::new(),
            keychain: platform.keychain,
            token_name: match platform.device_name.as_deref().map(str::trim) {
                Some(d) if !d.is_empty() => format!("{DEFAULT_TOKEN_NAME} ({d})"),
                _ => DEFAULT_TOKEN_NAME.to_string(),
            },
            connections: Vec::new(),
            sign_in: None,
            sign_in_error: None,
            url_error: None,
            info_lookup: None,
            guest_offer: None,
            info_trust: None,
            changed_certificates: Vec::new(),
            pending_removal: None,
            leaving: None,
            storing: None,
            pending_writes: Vec::new(),
            next_write_id: 1,
            write_error: None,
        };
        window.databases = window.drafts_for(&window.applied.clone(), &[]);
        window.set_applied(window.applied.clone());
        if platform.web {
            window.commands.push(SettingsWindowCommand::LoadPreferences);
            if !platform.viewer.is_guest() {
                window.list_own_tokens();
            }
        }
        if platform.remap_in_web_storage {
            for server in platform.remap_servers {
                window
                    .commands
                    .push(SettingsWindowCommand::LoadRemapRules { server });
            }
        }
        let (protocol, check) = ProtocolSection::new(platform.protocol_registration);
        window.protocol = protocol;
        window.commands.extend(check);
        window.request_remap_checks();
        window.request_web_links();
        window.announced = window.preferences.effective(&window.applied);
        window.announced_history_limit = history_limit_from_text(&window.applied.to_string());
        Ok(window)
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SettingsWindowEvent) {
        let reloads = matches!(
            event,
            SettingsWindowEvent::ConfigReloaded { .. } | SettingsWindowEvent::ExternalChangeReload
        );
        self.handle(event);
        self.announce_preferences();
        if reloads {
            // an answer from before the reload may be out of date
            self.remap.refresh_checks();
        }
        self.request_remap_checks();
        self.request_web_links();
        self.keep_wizard_for_admins();
        self.open_wizard_for_empty_server();
    }

    /// Closes the wizard of a Server the viewer no longer administers.
    fn keep_wizard_for_admins(&mut self) {
        if let Some(w) = &self.wizard
            && !self.admin.is_admin_of(w.server())
        {
            self.wizard = None;
        }
    }

    fn handle(&mut self, event: SettingsWindowEvent) {
        match event {
            SettingsWindowEvent::ThemeChosen(theme) => {
                self.chosen.theme = true;
                if self.preferences.choose_theme(&mut self.applied, theme) {
                    self.preferences_changed();
                }
            }
            SettingsWindowEvent::PreferencesLoaded(stored) => {
                if self.web && !self.preferences_answered {
                    self.preferences_answered = true;
                    self.preferences
                        .load(&mut self.applied, &stored, self.chosen);
                    if self.chosen.any() {
                        // the choices made before the answer, merged with it
                        self.preferences_changed();
                    }
                }
            }
            SettingsWindowEvent::OwnTokensListed(tokens) => {
                if self.web && !self.viewer.is_guest() {
                    self.own_tokens.listed(tokens)
                }
            }
            SettingsWindowEvent::OwnTokensListFailed => {
                if self.web && !self.viewer.is_guest() {
                    self.own_tokens.list_failed()
                }
            }
            SettingsWindowEvent::SettingsOpened { category } => {
                self.wanted_category = category.map(|c| (c, None));
                self.pending_wizard = None;
                self.wizard_dismissed.clear();
                self.load_own_rules_if_open();
            }
            SettingsWindowEvent::SettingsClosed => self.wanted_category = None,
            SettingsWindowEvent::CategoryChosen(category) => {
                self.wanted_category = Some((category, None));
                self.pending_wizard = None;
                self.wizard_dismissed.clear();
                self.load_own_rules_if_open();
            }
            SettingsWindowEvent::FolderWizardOpened { server, edit } => {
                self.open_wizard(&server, edit)
            }
            SettingsWindowEvent::FolderWizardBrowseRequested { path } => {
                let path = self.wizard.as_mut().and_then(|w| w.browse(path));
                self.browse_command(path);
            }
            SettingsWindowEvent::FolderWizardEntered { name } => {
                let path = self.wizard.as_mut().and_then(|w| w.enter(&name));
                self.browse_command(path);
            }
            SettingsWindowEvent::FolderWizardUpRequested => {
                let path = self.wizard.as_mut().and_then(|w| w.up());
                self.browse_command(path);
            }
            SettingsWindowEvent::FolderWizardSourceChosen { source } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.choose_source(source);
                }
            }
            SettingsWindowEvent::FolderWizardNewDatabaseNamed { name } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.name_new(name);
                }
            }
            SettingsWindowEvent::FolderWizardPublishedEdited { path } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.edit_published(path);
                }
            }
            SettingsWindowEvent::FolderWizardNext => {
                let ctx = self
                    .wizard
                    .as_ref()
                    .map(|w| self.wizard_context(w.server()));
                if let (Some(w), Some(ctx)) = (self.wizard.as_mut(), ctx) {
                    w.go_next(&ctx);
                }
            }
            SettingsWindowEvent::FolderWizardBack => {
                if let Some(w) = self.wizard.as_mut() {
                    w.go_back();
                }
            }
            SettingsWindowEvent::FolderWizardPresetToggled { preset } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.toggle_preset(preset);
                }
            }
            SettingsWindowEvent::FolderWizardPatternTextEdited { text } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.edit_pattern_text(text);
                }
            }
            SettingsWindowEvent::FolderWizardPatternAdded { pattern } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.add_pattern(&pattern);
                }
            }
            SettingsWindowEvent::FolderWizardPatternRemoved { index } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.remove_pattern(index);
                }
            }
            SettingsWindowEvent::FolderWizardWebLinkPrefixEdited { prefix } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.edit_link_prefix(prefix);
                }
            }
            SettingsWindowEvent::FolderWizardWebLinkUrlEdited { url } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.edit_link_url(url);
                }
            }
            SettingsWindowEvent::FolderWizardFinish => self.finish_wizard(),
            SettingsWindowEvent::FolderWizardClosed => {
                // while Finish is on its way the Database or its link would be
                // left half done: closing waits
                if self.wizard.as_ref().is_some_and(|w| w.closable()) {
                    self.close_wizard_done();
                }
            }
            SettingsWindowEvent::FolderWizardBrowsed { path, result } => {
                if let Some(w) = self.wizard.as_mut() {
                    w.browsed(&path, result);
                }
            }
            SettingsWindowEvent::OwnRulesLoaded(previews) => {
                if self.web {
                    self.own_rules.loaded(previews)
                }
            }
            SettingsWindowEvent::OwnRulesLoadFailed => {
                if self.web {
                    self.own_rules.load_failed()
                }
            }
            SettingsWindowEvent::OwnRulesReloadRequested => {
                if self.web && self.has_own_rules_category() {
                    self.own_rules.start_loading();
                    self.commands
                        .push(SettingsWindowCommand::LoadOwnEffectiveRules);
                }
            }
            SettingsWindowEvent::SignInRequested => {
                if self.web && self.viewer.is_guest() {
                    self.commands.push(SettingsWindowCommand::OpenSignIn);
                }
            }
            SettingsWindowEvent::ServerCategoryChosen { server } => {
                self.wanted_category = Some((SettingsCategory::Server, Some(server)));
                self.pending_wizard = None;
            }
            SettingsWindowEvent::OwnTokensReloadRequested => {
                if self.web && !self.viewer.is_guest() {
                    self.list_own_tokens();
                }
            }
            SettingsWindowEvent::OwnTokenRevokeRequested { id } => {
                if self.web && !self.viewer.is_guest() && self.own_tokens.revoke_requested(id) {
                    self.commands
                        .push(SettingsWindowCommand::RevokeOwnToken { id });
                }
            }
            SettingsWindowEvent::OwnTokenRevoked { id } => {
                if self.web && !self.viewer.is_guest() {
                    self.own_tokens.revoked(id)
                }
            }
            SettingsWindowEvent::OwnTokenRevokeFailed { id } => {
                if self.web && !self.viewer.is_guest() {
                    self.own_tokens.revoke_failed(id)
                }
            }
            SettingsWindowEvent::OsColorSchemeChanged(scheme) => {
                self.preferences.set_os_scheme(scheme);
            }
            SettingsWindowEvent::LanguageChosen(language) => {
                self.chosen.language = true;
                if self
                    .preferences
                    .choose_language(&mut self.applied, language)
                {
                    self.preferences_changed();
                }
            }
            SettingsWindowEvent::HistoryLimitEdited(text) => {
                self.preferences.edit_history_limit(text)
            }
            SettingsWindowEvent::HistoryLimitCommitted => {
                self.chosen.history_limit = true;
                if self.preferences.commit_history_limit(&mut self.applied) {
                    self.preferences_changed();
                }
            }
            SettingsWindowEvent::HistoryClearRequested => self.preferences.clear_requested(),
            SettingsWindowEvent::HistoryClearConfirmed => {
                if self.preferences.clear_answered() {
                    self.commands.push(SettingsWindowCommand::ClearHistory);
                }
            }
            SettingsWindowEvent::HistoryClearCancelled => {
                self.preferences.clear_answered();
            }
            SettingsWindowEvent::ThumbnailSlowLinkToggled(on) => {
                if self.preferences.toggle_slow_link(&mut self.applied, on) {
                    self.write_applied();
                }
            }
            SettingsWindowEvent::ThumbnailNetworkLimitEdited(text) => {
                self.preferences.edit_network_limit(text)
            }
            SettingsWindowEvent::ThumbnailNetworkLimitCommitted => {
                if self.preferences.commit_network_limit(&mut self.applied) {
                    self.write_applied();
                }
            }
            SettingsWindowEvent::ThumbnailMountLimitSet { mount, limit } => {
                if self
                    .preferences
                    .set_mount_limit(&mut self.applied, &mount, &limit)
                {
                    self.write_applied();
                }
            }
            SettingsWindowEvent::ThumbnailMountLimitRemoved { mount } => {
                if self
                    .preferences
                    .remove_mount_limit(&mut self.applied, &mount)
                {
                    self.write_applied();
                }
            }
            SettingsWindowEvent::Opened => {
                if self.remap.is_web() {
                    return;
                }
                let urls: Vec<String> = self.server_defs.iter().map(|s| s.url.clone()).collect();
                for url in urls {
                    if self.changed_certificate(&url).is_none() {
                        self.probe_admin(&url);
                        self.ask_sync_databases(&url);
                    }
                }
            }
            SettingsWindowEvent::AdminUsersRequested { server } => {
                let action = self.admin.list(&server);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminUserCreateRequested {
                server,
                name,
                password,
            } => {
                let action = self.admin.create(&server, &name, password);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminUserDisabledSet {
                server,
                name,
                disabled,
            } => {
                let action = self.admin.set_disabled(&server, &name, disabled);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminPasswordResetRequested {
                server,
                name,
                password,
            } => {
                let action = self.admin.reset_password(&server, &name, password);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminUserDeleteRequested { server, name } => {
                self.admin.delete_requested(&server, &name)
            }
            SettingsWindowEvent::AdminUserDeleteConfirmed { server } => {
                let action = self.admin.delete_answered(&server, true);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminCredentialsRequested { server, user } => {
                let actions = self.admin.credentials(&server).map(|c| c.select(&user));
                self.credential_calls(&server, actions.unwrap_or_default());
            }
            SettingsWindowEvent::AdminTokenRevoked { server, user, id } => {
                let action = self
                    .admin
                    .credentials(&server)
                    .map(|c| c.revoke_token(&user, id));
                self.credential_calls(&server, action);
            }
            SettingsWindowEvent::AdminSessionEnded { server, user, id } => {
                let action = self
                    .admin
                    .credentials(&server)
                    .map(|c| c.end_session(&user, id));
                self.credential_calls(&server, action);
            }
            SettingsWindowEvent::AdminSignInLinkRequested { server, user } => {
                let is_admin = self.admin.is_admin_user(&server, &user);
                let action = self
                    .admin
                    .credentials(&server)
                    .and_then(|c| c.request_link(&user, is_admin));
                self.credential_calls(&server, action);
            }
            SettingsWindowEvent::AdminSignInLinkDismissed { server } => {
                if let Some(c) = self.admin.credentials(&server) {
                    c.dismiss_link();
                }
            }
            SettingsWindowEvent::AdminUserDeleteCancelled { server } => {
                self.admin.delete_answered(&server, false);
            }
            SettingsWindowEvent::AccessUserSelected { server, user } => {
                let is_admin = self.admin.is_admin_user(&server, &user);
                let rules_managed = self.admin.user_managed(&server, &user).rules;
                let actions = match self.admin.access(&server) {
                    Some(a) => a.select_user(&user, is_admin, rules_managed),
                    None => Vec::new(),
                };
                for a in actions {
                    self.admin_call(&server, Some(AdminAction::Access(a)));
                }
            }
            SettingsWindowEvent::AdminGuestAccessRequested { server } => {
                let action = self.admin.guest_access_get(&server);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminGuestAccessSet { server, enabled } => {
                let action = self.admin.guest_access_set(&server, enabled);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminPublicUrlRequested { server } => {
                let action = self.admin.public_url_get(&server);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AdminPublicUrlSet { server, url } => {
                let action = self.admin.public_url_set(&server, &url);
                self.admin_call(&server, action);
            }
            SettingsWindowEvent::AccessGuestSelected { server } => {
                let actions = match self.admin.access(&server) {
                    Some(a) => a.select_guest(),
                    None => Vec::new(),
                };
                for a in actions {
                    self.admin_call(&server, Some(AdminAction::Access(a)));
                }
            }
            SettingsWindowEvent::AccessDatabaseSelected { server, database } => {
                if let Some(a) = self.admin.access(&server) {
                    a.select_database(database);
                }
            }
            SettingsWindowEvent::AccessRuleAdded {
                server,
                database,
                path,
                effect,
                permission,
            } => {
                let action = self
                    .admin
                    .access(&server)
                    .and_then(|a| a.add_rule(&database, path, effect, permission));
                self.access_call(&server, action);
            }
            SettingsWindowEvent::AccessRuleReplaced {
                server,
                id,
                database,
                path,
                effect,
                permission,
            } => {
                let action = self
                    .admin
                    .access(&server)
                    .and_then(|a| a.replace_rule(id, &database, path, effect, permission));
                self.access_call(&server, action);
            }
            SettingsWindowEvent::AccessRuleRemoved { server, id } => {
                let action = self.admin.access(&server).and_then(|a| a.remove_rule(id));
                self.access_call(&server, action);
            }
            SettingsWindowEvent::AccessPreviewRequested { server, database } => {
                let action = self
                    .admin
                    .access(&server)
                    .and_then(|a| a.request_preview(database));
                self.access_call(&server, action);
            }
            SettingsWindowEvent::AccessPickerOpened { server, database } => {
                let action = self.admin.access(&server).map(|a| a.open_picker(&database));
                self.access_call(&server, action);
            }
            SettingsWindowEvent::AccessPickerEntered { server, path } => {
                let action = self.admin.access(&server).and_then(|a| a.enter(&path));
                self.access_call(&server, action);
            }
            SettingsWindowEvent::AccessPickerClosed { server } => {
                if let Some(a) = self.admin.access(&server) {
                    a.close_picker();
                }
            }
            SettingsWindowEvent::ServerDatabasesRequested { server } => {
                let actions = self.admin.databases(&server).map(|d| d.list());
                self.database_calls(&server, actions.into_iter().flatten());
            }
            SettingsWindowEvent::ServerDatabaseCreated { server, spec } => {
                let action = self.admin.databases(&server).and_then(|d| d.create(spec));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerDatabaseReplaced { server, spec } => {
                let action = self.admin.databases(&server).and_then(|d| d.replace(spec));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerDatabaseDeleteRequested { server, name } => {
                if let Some(d) = self.admin.databases(&server) {
                    d.delete_requested(&name);
                }
            }
            SettingsWindowEvent::ServerDatabaseDeleteConfirmed { server } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.delete_answered(true));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerDatabaseDeleteCancelled { server } => {
                if let Some(d) = self.admin.databases(&server) {
                    d.delete_answered(false);
                }
            }
            SettingsWindowEvent::ServerGlobalExcludeTextEdited { server, text } => {
                if let Some(d) = self.admin.databases(&server) {
                    d.exclude_text_edited(text);
                }
            }
            SettingsWindowEvent::ServerGlobalExcludeAdded { server, pattern } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.exclude_added(&pattern));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerGlobalExcludeRemoved { server, index } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.exclude_removed(index));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerGlobalExcludePresetAdded { server } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.exclude_preset_added());
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerGlobalExcludeUpdateAllRequested { server } => {
                let actions = self.admin.databases(&server).map(|d| d.trigger_all());
                self.database_calls(&server, actions.into_iter().flatten());
            }
            SettingsWindowEvent::ServerUpdateTriggered { server, database } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.trigger(&database));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerUpdateStopRequested { server, database } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.stop(&database));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerUpdateDetailReceived {
                server,
                database,
                report,
            } => {
                if let Some(d) = self.admin.databases(&server) {
                    d.detail(&database, report);
                }
            }
            SettingsWindowEvent::ServerAdminChanged { server, admin } => {
                let admin = admin && !self.viewer.is_guest();
                let was = self.admin.is_admin_of(&server);
                let open = self.open_category(&self.categories());
                self.admin.set_admin(&server, admin);
                if was && !admin {
                    // the folder wizard is the Admin's alone
                    if self.wizard.as_ref().is_some_and(|w| w.server() == server) {
                        self.wizard = None;
                    }
                    self.pending_wizard.take_if(|(s, _)| *s == server);
                    if self.open_category(&self.categories()) != open {
                        self.commands
                            .push(SettingsWindowCommand::NotifyAdminLost { server });
                    }
                }
            }
            SettingsWindowEvent::ServerConfigChanged { server, part, .. } => {
                self.server_config_changed(&server, part);
            }
            SettingsWindowEvent::ServerUpdateFinished {
                server,
                database,
                outcome,
                now,
            } => {
                let (notify, follow) = self
                    .admin
                    .databases(&server)
                    .map(|d| d.finish_update(&database, outcome, now))
                    .unwrap_or_default();
                self.database_calls(&server, follow);
                if notify {
                    self.commands.push(SettingsWindowCommand::NotifyUpdate {
                        server: Some(server),
                        database,
                        outcome,
                    });
                }
            }
            SettingsWindowEvent::ServerUpdateProgressRequested { server, now } => {
                let action = self.admin.databases(&server).map(|d| d.status(now));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerUpdateHistoryRequested { server, database } => {
                let action = self.admin.databases(&server).map(|d| d.history(&database));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerRemapSuggestionsSet {
                server,
                database,
                rules,
            } => {
                let action = self
                    .admin
                    .databases(&server)
                    .and_then(|d| d.set_remap(&database, rules));
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::AdminResponded {
                server,
                call,
                result,
            } => {
                let wizard = self.wizard.as_mut().filter(|w| w.server() == server);
                let by_wizard = wizard.as_ref().is_some_and(|w| w.owns(&call));
                let answered = wizard.map(|w| w.database_answered(&call, &result));
                for action in self.admin.responded(&server, &call, result, by_wizard) {
                    self.admin_call(&server, Some(action));
                }
                match answered {
                    Some(wizard::Answered::Close) => self.close_wizard_done(),
                    Some(wizard::Answered::StoreLink(link)) => {
                        self.store_wizard_link(&server, link)
                    }
                    _ => {}
                }
            }
            SettingsWindowEvent::RemapRuleAdded { server, from, to } => {
                if self
                    .remap_change_accepted(&server, RemapChange::Add(RemapRuleText::new(from, to)))
                {
                    self.remap.new_rule_added(&server);
                }
            }
            SettingsWindowEvent::RemapNewRuleEdited { server, from, to } => {
                self.remap.edit_new_rule(server, from, to)
            }
            SettingsWindowEvent::WebLinksLoaded { server, admin, own } => {
                self.web_links.loaded(&server, admin, own)
            }
            SettingsWindowEvent::WebLinksLoadFailed { server } => {
                self.web_links.load_failed(&server)
            }
            SettingsWindowEvent::WebLinksReloadRequested { server } => {
                if self.web_links_listed(&server) {
                    let command = self.web_links.reload(&server);
                    self.commands.extend(command);
                }
            }
            SettingsWindowEvent::WebLinkAdded {
                server,
                scope,
                prefix,
                url,
            } => self.edit_web_links(&server, scope, |rows| {
                rows.push(WebLinkText::new(prefix, url))
            }),
            SettingsWindowEvent::WebLinkEdited {
                server,
                scope,
                index,
                prefix,
                url,
            } => self.edit_web_links(&server, scope, |rows| {
                if let Some(row) = rows.get_mut(index) {
                    *row = WebLinkText::new(prefix, url);
                }
            }),
            SettingsWindowEvent::WebLinkRemoved {
                server,
                scope,
                index,
            } => self.edit_web_links(&server, scope, |rows| {
                if index < rows.len() {
                    rows.remove(index);
                }
            }),
            SettingsWindowEvent::WebLinksSaveRequested { server, scope } => {
                let editable = self.web_links_editable(&server, scope);
                let command = self.web_links.save(&server, scope, editable);
                self.commands.extend(command);
            }
            SettingsWindowEvent::WebLinksStored {
                server,
                scope,
                result,
            } => {
                let wizard_done = (scope == WebLinkScope::Admin)
                    .then(|| {
                        self.wizard
                            .as_mut()
                            .filter(|w| w.server() == server)
                            .and_then(|w| w.link_stored(&result))
                    })
                    .flatten();
                self.web_links.stored(&server, scope, result);
                match wizard_done {
                    Some(true) => self.close_wizard_done(),
                    // the refused link is no edit of the Web links list
                    Some(false) => self.web_links.discard_admin_edits(&server),
                    None => {}
                }
            }
            SettingsWindowEvent::WebLinkTestPathEdited { server, path } => {
                self.web_links.set_test_path(&server, path)
            }
            SettingsWindowEvent::OwnWebLinkRequested { server, prefix } => {
                // The folder's Server is normalised; the config may spell it otherwise.
                let wanted = normalise_server_url(&server);
                let listed = self
                    .web_links_servers()
                    .into_iter()
                    .map(|(url, _)| url)
                    .find(|url| wanted.is_some() && normalise_server_url(url) == wanted);
                if let Some(url) = listed {
                    self.web_links.own_requested(&url, prefix);
                    self.wanted_category = Some((SettingsCategory::WebLinks, None));
                }
            }
            SettingsWindowEvent::RemapRuleDraftRequested { server, prefix } => {
                // The link's Server is normalised; the config may spell it otherwise.
                let wanted = normalise_server_url(&server);
                let listed = self
                    .remap_servers()
                    .into_iter()
                    .map(|(url, _)| url)
                    .find(|url| wanted.is_some() && normalise_server_url(url) == wanted);
                if let Some(url) = listed {
                    self.remap.start_draft(url, prefix);
                }
            }
            SettingsWindowEvent::RemapRuleDraftTargetEdited { to } => {
                self.remap.edit_draft_target(to)
            }
            SettingsWindowEvent::RemapRuleDraftConfirmed => {
                if let Some((server, rule)) = self.remap.draft_rule() {
                    self.remap_change(&server, RemapChange::Add(rule));
                    self.remap.draft_attempted();
                }
            }
            SettingsWindowEvent::RemapRuleDraftCancelled => self.remap.cancel_draft(),
            SettingsWindowEvent::RemapRuleEdited {
                server,
                index,
                from,
                to,
            } => self.remap_change(
                &server,
                RemapChange::Edit(index, RemapRuleText::new(from, to)),
            ),
            SettingsWindowEvent::RemapRuleRemoved { server, index } => {
                self.remap_change(&server, RemapChange::Remove(index))
            }
            SettingsWindowEvent::RemapRuleMoved {
                server,
                index,
                to_index,
            } => self.remap_change(&server, RemapChange::Move(index, to_index)),
            SettingsWindowEvent::RemapTestPathEdited { server, path } => {
                self.remap.set_test_path(&server, path)
            }
            SettingsWindowEvent::RemapImportRequested { server } => {
                // suggestions are an account call
                if self.viewer.is_guest() || self.guest_server(&server).is_some() {
                    return;
                }
                let (storage, pin) = match self.server(&server) {
                    Some(def) => (Some(def.token_storage), def.tls_fingerprint),
                    None if self.web_remap_servers.contains(&server) => (None, None),
                    None => return,
                };
                if self.remap.import_requested(&server) {
                    self.commands
                        .push(SettingsWindowCommand::FetchRemapSuggestions {
                            server,
                            storage,
                            pin,
                        });
                }
            }
            SettingsWindowEvent::RemapSuggestionsReported { server, result } => {
                if let Some(present) = self.remap_rules(&server) {
                    self.remap.suggestions_reported(&server, result, &present);
                }
            }
            SettingsWindowEvent::RemapSuggestionToggled { server, index } => {
                if let Some(present) = self.remap_rules(&server) {
                    self.remap.toggle_suggestion(&server, index, &present);
                }
            }
            SettingsWindowEvent::RemapImportConfirmed { server } => {
                if let Some(mut rules) = self.remap_rules(&server)
                    && self.remap.confirm_import(&server, &mut rules)
                {
                    self.remap.refresh_checks();
                    self.remap_store(&server, rules);
                }
            }
            SettingsWindowEvent::RemapImportCancelled { server } => {
                self.remap.cancel_import(&server)
            }
            SettingsWindowEvent::RemapRulesLoaded { server, rules } => {
                self.remap.loaded(server, rules)
            }
            SettingsWindowEvent::RemapTargetChecked { path, state } => {
                self.remap.target_checked(path, state)
            }
            SettingsWindowEvent::FieldEdited { field, value } => self.field_edited(field, value),
            SettingsWindowEvent::AddDatabase => self.add_database(),
            SettingsWindowEvent::RemoveDatabaseRequested { database } => {
                let Some(d) = self.databases.iter().find(|d| d.id == database && d.live()) else {
                    return;
                };
                if d.applied.is_some() {
                    self.pending_removal_row = Some(database);
                } else {
                    // never applied: there is no Index file to ask about
                    self.databases.retain(|d| d.id != database);
                }
            }
            SettingsWindowEvent::RemoveDatabaseConfirmed { delete_index } => {
                if let Some(row) = self.pending_removal_row.take()
                    && let Some(d) = self.databases.iter_mut().find(|d| d.id == row)
                {
                    d.removal = Some(if delete_index {
                        Removal::DeleteIndex
                    } else {
                        Removal::KeepIndex
                    });
                }
            }
            SettingsWindowEvent::RemoveDatabaseCancelled => self.pending_removal_row = None,
            SettingsWindowEvent::AddRoot { database } => {
                self.add_root(database, RootState::new(String::new()));
            }
            SettingsWindowEvent::AddRootByPickingRequested { database } => {
                if self.databases.iter().any(|d| d.id == database && d.live()) {
                    self.commands.push(SettingsWindowCommand::PickFolder {
                        target: PickTarget::NewRoot(database),
                    });
                }
            }
            SettingsWindowEvent::PickFolderRequested { root } => {
                if self.root_mut(root).is_some() {
                    self.commands.push(SettingsWindowCommand::PickFolder {
                        target: PickTarget::Root(root),
                    });
                }
            }
            SettingsWindowEvent::FolderPicked { target, path } => match target {
                PickTarget::NewRoot(database) => self.add_root(database, RootState::new(path)),
                PickTarget::Root(root) => {
                    if let Some(r) = self.root_mut(root) {
                        r.set_scan_path(path);
                    }
                }
            },
            SettingsWindowEvent::RemoveRoot { root } => {
                for d in &mut self.databases {
                    d.roots.retain(|r| r.id != root);
                }
            }
            SettingsWindowEvent::OneFilesystemSet { database, value } => {
                if let Some(d) = self.database_mut(database) {
                    d.state.one_filesystem = value;
                }
            }
            SettingsWindowEvent::ExcludeAdded { root, glob } => {
                if !glob.trim().is_empty()
                    && let Some(r) = self.root_mut(root)
                {
                    r.state.exclude.push(glob);
                }
            }
            SettingsWindowEvent::ExcludeRemoved { root, index } => {
                if let Some(r) = self.root_mut(root)
                    && index < r.state.exclude.len()
                {
                    r.state.exclude.remove(index);
                }
            }
            SettingsWindowEvent::ExcludePresetAdded { root, preset } => {
                if let Some(r) = self.root_mut(root) {
                    exclusions::append_missing(&mut r.state.exclude, preset.globs());
                }
            }
            SettingsWindowEvent::RootGlobalExcludeSet { root, value } => {
                if let Some(r) = self.root_mut(root) {
                    r.state.global_exclude = value;
                }
            }
            SettingsWindowEvent::GlobalExcludeTextEdited { text } => {
                // `global_error` is only ever about the pattern that was tried
                self.global_error = None;
                self.global_add_text = text;
            }
            SettingsWindowEvent::GlobalExcludeAdded { pattern } => {
                self.global_error = None;
                let current = exclusions::read(&self.applied);
                match exclusions::with_pattern(&current, &pattern) {
                    Ok(added) => {
                        // the field is emptied; a refused pattern stays for fixing
                        self.global_add_text.clear();
                        if let Some(list) = added {
                            self.write_global_exclusions(&list);
                        }
                    }
                    Err(message) => {
                        self.global_add_text = pattern;
                        self.global_error = Some(message);
                    }
                }
            }
            SettingsWindowEvent::GlobalExcludeRemoved { index } => {
                self.global_error = None;
                let mut list = exclusions::read(&self.applied);
                if index < list.len() {
                    list.remove(index);
                    self.write_global_exclusions(&list);
                }
            }
            SettingsWindowEvent::GlobalExcludePresetAdded => {
                self.global_error = None;
                if let Some(list) = exclusions::with_preset(&exclusions::read(&self.applied)) {
                    self.write_global_exclusions(&list);
                }
            }
            SettingsWindowEvent::GlobalExcludeUpdateAllRequested => {
                let rows: Vec<DatabaseRowId> = self
                    .databases
                    .iter()
                    .filter(|d| d.live() && self.update_now_enabled(d))
                    .map(|d| d.id)
                    .collect();
                for row in rows {
                    self.start_update(row);
                }
            }
            SettingsWindowEvent::TransformChosen { database, choice } => {
                if let Some(d) = self.database_mut(database) {
                    d.state.transform = choice;
                }
            }
            SettingsWindowEvent::UpdateNowRequested { database } => {
                let Some(d) = self.databases.iter().find(|d| d.id == database) else {
                    return;
                };
                if self.update_now_enabled(d) {
                    self.start_update(database);
                }
            }
            SettingsWindowEvent::UpdateStopRequested { database } => {
                let Some(state) = self.updates.get_mut(&database) else {
                    return;
                };
                if state.control.request_stop() {
                    if let Some(name) = state.started_as.clone() {
                        self.commands
                            .push(SettingsWindowCommand::StopUpdate { database: name });
                    }
                    // a dequeued Update is gone at once
                    if !state.control.is_active() {
                        state.started_as = None;
                    }
                }
            }
            SettingsWindowEvent::UpdateProgress { database, report } => {
                if let Some(s) = self.running_update(&database) {
                    s.control.progress(report);
                } else if let Some(row) = self.applied_row(&database) {
                    // started elsewhere: `locate64 update` or the OS timer
                    let s = self.updates.entry(row).or_default();
                    s.started_as = Some(database);
                    s.control.progress(report);
                }
            }
            SettingsWindowEvent::UpdateFinished {
                database,
                result,
                now,
            } => {
                let Some(state) = self.running_update(&database) else {
                    return;
                };
                state.started_as = None;
                let outcome = match &result {
                    Ok(_) => UpdateOutcome::Succeeded,
                    Err(UpdateFailure::Cancelled) => UpdateOutcome::Cancelled,
                    Err(_) => UpdateOutcome::Failed,
                };
                let notify = state.control.finished(outcome, now);
                match result {
                    Ok(r) => {
                        state.last = Some(r);
                        state.failure = None;
                    }
                    Err(f) => state.failure = Some(f),
                }
                if notify {
                    self.commands.push(SettingsWindowCommand::NotifyUpdate {
                        server: None,
                        database,
                        outcome,
                    });
                }
            }
            SettingsWindowEvent::LastUpdateReported { database, result } => {
                let row = self
                    .databases
                    .iter()
                    .find(|d| {
                        d.applied
                            .as_ref()
                            .is_some_and(|a| a.settings.name == database)
                    })
                    .map(|d| d.id);
                if let Some(row) = row {
                    self.updates.entry(row).or_default().last = Some(result);
                }
            }
            SettingsWindowEvent::ScheduleSetRequested { request } => {
                self.commands.extend(self.schedule.set(request));
            }
            SettingsWindowEvent::ScheduleStatusRequested => {
                self.commands.extend(self.schedule.request_status());
            }
            SettingsWindowEvent::ScheduleStatusReported { result } => {
                self.schedule.status_reported(result);
            }
            SettingsWindowEvent::ScheduleChanged { result } => {
                self.commands.extend(self.schedule.changed(result));
            }
            SettingsWindowEvent::Apply => {
                let doc = self.edited_document();
                let problems = self.validate(&doc);
                if !(self.dirty() || self.write_error.is_some()) || problems.any() {
                    return;
                }
                let before = self.snapshot();
                let deletes: Vec<String> = self
                    .databases
                    .iter()
                    .filter(|d| d.removal == Some(Removal::DeleteIndex))
                    .filter_map(|d| d.applied.as_ref().map(|a| a.settings.name.clone()))
                    .collect();
                // applying is overwriting whatever changed on disk meanwhile
                self.pending_external_doc = None;
                self.push_write(doc.to_string(), Some(before), deletes);
                self.set_applied(doc);
                self.finalize_drafts();
            }
            SettingsWindowEvent::Cancel => {
                self.discard_edits();
                if let Some(doc) = self.pending_external_doc.take() {
                    self.load(doc);
                }
            }
            SettingsWindowEvent::CloseRequested => {
                if self.dirty() {
                    self.pending_close = true;
                } else {
                    self.commands.push(SettingsWindowCommand::CloseWindow);
                }
            }
            SettingsWindowEvent::CloseConfirmed => {
                if std::mem::take(&mut self.pending_close) {
                    self.discard_edits();
                    self.pending_external_doc = None;
                    self.external_error = None;
                    self.commands.push(SettingsWindowCommand::CloseWindow);
                }
            }
            SettingsWindowEvent::CloseCancelled => self.pending_close = false,
            SettingsWindowEvent::ConfigReloaded { text } => {
                self.global_error = None;
                self.config_reloaded(&text)
            }
            SettingsWindowEvent::ExternalChangeReload => {
                self.global_error = None;
                if let Some(doc) = self.pending_external_doc.take() {
                    self.discard_edits();
                    self.load(doc);
                }
            }
            SettingsWindowEvent::ExternalChangeOverwrite => self.pending_external_doc = None,
            SettingsWindowEvent::OpenConfigFileRequested => {
                if let Some(path) = self.config_path.clone() {
                    self.commands
                        .push(SettingsWindowCommand::OpenInEditor { path });
                }
            }
            SettingsWindowEvent::OpenLocalDataDirRequested => {
                if let Some(path) = self.local_data_dir.clone() {
                    self.commands
                        .push(SettingsWindowCommand::OpenFolder { path });
                }
            }
            SettingsWindowEvent::ProtocolRegistrationRequested { register } => {
                let command = self.protocol.requested(register);
                self.commands.extend(command);
            }
            SettingsWindowEvent::ProtocolRegistrationReported { registered, failed } => {
                self.protocol.reported(registered, failed)
            }
            SettingsWindowEvent::SignInSubmitted {
                url,
                username,
                password,
            } => self.begin_sign_in(&url, SignInKind::Password { username, password }),
            SettingsWindowEvent::SyncOptionsRequested { server } => {
                self.ask_sync_databases(&server)
            }
            SettingsWindowEvent::SyncDatabasesReported {
                server,
                request,
                result,
            } => self.sync.reported(&server, request, result),
            SettingsWindowEvent::SyncOptionToggled {
                server,
                database,
                option,
                on,
            } => self.sync_option_toggled(&server, &database, option, on),
            SettingsWindowEvent::SyncIndexDeletionConfirmed { server, database } => {
                // the mark may have come back (the user kept it again, or the
                // file was edited): then the Synced index is wanted
                if let Some(d) = self.sync.take_deletion(&server, &database) {
                    if self.is_marked_for(&d.url, &d.username, &d.database) {
                        self.sync.deletion_failed(&server, &database);
                        return;
                    }
                    self.commands
                        .push(SettingsWindowCommand::DeleteSyncedIndex {
                            url: d.url,
                            username: d.username,
                            pin: d.pin,
                            database: d.database,
                        });
                }
            }
            SettingsWindowEvent::SyncIndexDeletionFailed { server, database } => {
                self.sync.deletion_failed(&server, &database)
            }
            SettingsWindowEvent::SyncIndexDeletionDeclined { server, database } => {
                self.sync.take_deletion(&server, &database);
            }
            SettingsWindowEvent::ServerInfoRequested { url } => self.look_up_server_info(&url),
            SettingsWindowEvent::ServerUrlEdited { text } => {
                let url = normalise_server_url(&text);
                if self.guest_offer != url {
                    self.guest_offer = None;
                }
                // an answer for a URL the field no longer holds is stale
                if self.info_lookup != url {
                    self.info_lookup = None;
                }
            }
            SettingsWindowEvent::ServerInfoReceived { url, result } => {
                if self.info_lookup.as_deref() != Some(url.as_str()) {
                    return;
                }
                self.info_lookup = None;
                self.guest_offer = match result {
                    // a Server stored with a token or as the Guest already has
                    // nothing to continue as
                    Ok(info) if info.guest_access && !self.has_account_or_guest(&url) => Some(url),
                    _ => None,
                };
            }
            SettingsWindowEvent::GuestSignInSubmitted { url } => {
                // only for the Server the form offers it for, and never over
                // an API token
                let offered = normalise_server_url(&url)
                    .is_some_and(|u| self.guest_offer.as_deref() == Some(u.as_str()));
                if offered {
                    self.begin_sign_in(&url, SignInKind::Guest);
                }
            }
            SettingsWindowEvent::GuestSignInSucceeded { url } => self.guest_sign_in_succeeded(url),
            SettingsWindowEvent::SsoSignInSubmitted { url } => {
                self.begin_sign_in(&url, SignInKind::Sso)
            }
            SettingsWindowEvent::SsoSignInCancelled => self.sso_sign_in_cancelled(),
            SettingsWindowEvent::SignInSucceeded {
                url,
                username,
                token_id,
                token,
            } => self.sign_in_succeeded(url, &username, token_id, token),
            SettingsWindowEvent::SignInFailed { reason } => {
                if self.sign_in.as_ref().is_some_and(|s| s.in_flight(&s.url)) {
                    if reason == SignInFailure::GuestAccessOff {
                        self.guest_offer = None;
                    }
                    self.sign_in = None;
                    self.sign_in_error = Some(sign_in_failure_message(reason));
                }
            }
            SettingsWindowEvent::CertificateUntrusted { url, fingerprint } => {
                self.certificate_untrusted(url, fingerprint)
            }
            SettingsWindowEvent::TrustCertificateConfirmed { url, fingerprint } => {
                self.trust_certificate(&url, &fingerprint)
            }
            SettingsWindowEvent::TrustCertificateDeclined => {
                if self.sign_in.is_none() && self.info_trust.as_ref().is_some_and(|t| !t.confirmed)
                {
                    self.info_trust = None;
                }
                if matches!(
                    self.sign_in.as_ref().map(|s| &s.stage),
                    Some(SignInStage::AwaitingTrust(_))
                ) {
                    self.sign_in = None;
                }
            }
            SettingsWindowEvent::CertificateChanged {
                url,
                pinned,
                presented,
            } => self.certificate_changed(url, pinned, presented),
            SettingsWindowEvent::TrustNewCertificateRequested { url } => {
                self.trust_new_certificate(&url)
            }
            SettingsWindowEvent::TestConnectionRequested { url } => {
                if let Some(server) = self.guest_server(&url) {
                    if self.changed_certificate(&url).is_some() {
                        return;
                    }
                    self.set_connection(&url, ConnectionStatus::Testing);
                    self.commands
                        .push(SettingsWindowCommand::TestGuestConnection {
                            url,
                            pin: server.tls_fingerprint,
                        });
                    return;
                }
                let Some(server) = self.signed_in_server(&url) else {
                    return;
                };
                if self.changed_certificate(&url).is_some() {
                    return;
                }
                self.set_connection(&url, ConnectionStatus::Testing);
                self.commands.push(SettingsWindowCommand::TestConnection {
                    url,
                    storage: server.token_storage,
                    pin: server.tls_fingerprint,
                });
            }
            SettingsWindowEvent::ConnectionTested { url, result } => {
                let testing = self
                    .connections
                    .iter()
                    .any(|(u, c)| *u == url && *c == ConnectionStatus::Testing);
                if self.signed_in_server(&url).is_none() {
                    return;
                }
                match &result {
                    Ok(info) => self.admin.set_admin(&url, info.is_admin),
                    Err(ConnectionFailure::Unauthorized) => self.admin.set_admin(&url, false),
                    Err(_) => {}
                }
                // the answer, whatever it is, settles a waiting wizard request
                if let Some((server, edit)) = self.pending_wizard.take_if(|(s, _)| *s == url)
                    && self.admin.is_admin_of(&server)
                {
                    self.open_wizard(&server, edit);
                }
                if !testing {
                    return;
                }
                let status = match result {
                    Ok(info) => ConnectionStatus::Reachable(info),
                    Err(failure) => ConnectionStatus::Failed(failure),
                };
                self.set_connection(&url, status);
            }
            SettingsWindowEvent::GuestConnectionTested { url, result } => {
                let testing = self
                    .connections
                    .iter()
                    .any(|(u, c)| *u == url && *c == ConnectionStatus::Testing);
                if self.guest_server(&url).is_none() || !testing {
                    return;
                }
                let status = match result {
                    Ok(info) => ConnectionStatus::Reachable(info),
                    Err(failure) => ConnectionStatus::Failed(failure),
                };
                self.set_connection(&url, status);
            }
            SettingsWindowEvent::RemoveServerRequested { url } => {
                if !self.busy() && self.server(&url).is_some() {
                    self.pending_removal = Some(url);
                }
            }
            SettingsWindowEvent::RemoveServerConfirmed {
                delete_synced_indexes,
            } => {
                if self.sign_in.is_none()
                    && self.leaving.is_none()
                    && let Some(url) = self.pending_removal.take()
                {
                    self.start_leaving(
                        url,
                        LeaveKind::Remove {
                            delete_synced_indexes,
                        },
                    );
                }
            }
            SettingsWindowEvent::RemoveServerCancelled => {
                self.pending_removal = None;
                if self.leaving.as_ref().is_some_and(|l| l.revoke_failed) {
                    self.leaving = None;
                }
            }
            SettingsWindowEvent::SignOutRequested { url } => {
                if !self.busy() && self.signed_in_server(&url).is_some() {
                    self.start_leaving(url, LeaveKind::SignOut);
                }
            }
            SettingsWindowEvent::TokenRevoked {
                url,
                token_id,
                result,
            } => match (&mut self.leaving, result) {
                (Some(l), Ok(())) if l.matches(&url, token_id) => self.finish_leaving(),
                (Some(l), Err(_)) if l.matches(&url, token_id) => l.revoke_failed = true,
                _ => {}
            },
            SettingsWindowEvent::ProceedWithoutRevoking => {
                if self.leaving.as_ref().is_some_and(|l| l.revoke_failed) {
                    self.finish_leaving();
                }
            }
            SettingsWindowEvent::ConfigWritten { id } => {
                let Some(i) = self.pending_writes.iter().position(|w| w.id == id) else {
                    return;
                };
                // the answers come in order: older ones are as good as answered
                let done: Vec<PendingWrite> = self.pending_writes.drain(..=i).collect();
                // the limit is announced only now that the file has it
                if let Some(limit) = done.last().map(|w| w.history_limit)
                    && limit != self.announced_history_limit
                {
                    self.announced_history_limit = limit;
                    self.commands
                        .push(SettingsWindowCommand::HistoryLimitChanged { limit });
                }
                // a reload may have brought the Database back meanwhile
                let present: Vec<String> = read_databases(&self.applied)
                    .into_iter()
                    .map(|d| d.settings.name)
                    .collect();
                for name in done
                    .into_iter()
                    .flat_map(|w| w.delete_indexes)
                    .filter(|n| !present.contains(n))
                {
                    self.commands
                        .push(SettingsWindowCommand::DeleteIndex { database: name });
                }
                if self.pending_writes.is_empty() {
                    self.write_error = None;
                }
                self.prune_updates();
            }
            SettingsWindowEvent::ConfigWriteFailed { id } => self.config_write_failed(id),
            SettingsWindowEvent::SecretStoreFailed { url } => self.secret_store_failed(&url),
        }
    }

    /// The Remap rules of a Server, `None` for a Server that is not there
    /// (natively, one that is not in the config).
    fn remap_rules(&self, server: &str) -> Option<Vec<RemapRuleText>> {
        if self.remap.is_web() {
            Some(self.remap.web_rules(server).cloned().unwrap_or_default())
        } else {
            self.server(server).map(|s| s.remap)
        }
    }

    /// Every Server's rules, in the order the section lists them.
    fn remap_servers(&self) -> Vec<(String, Vec<RemapRuleText>)> {
        if self.remap.is_web() {
            self.remap.web_servers()
        } else {
            self.server_defs
                .iter()
                .map(|s| (s.url.clone(), s.remap.clone()))
                .collect()
        }
    }

    /// What the wizard reads of the rest of the model.
    fn wizard_context(&self, server: &str) -> wizard::Context {
        wizard::Context {
            databases: self.admin.listed_roots(server),
            global: self.admin.global_patterns(server),
            managed: self.admin.managed_names(server),
            links: self.web_links.admin_status(server),
        }
    }

    /// Opens the wizard of an administered Server; the calls that follow.
    fn open_wizard(&mut self, server: &str, edit: Option<FolderWizardTarget>) {
        // one open for this Server stays as it is: what was typed is kept
        if self.wizard.as_ref().is_some_and(|w| w.server() == server) {
            return;
        }
        if !self.admin.is_admin_of(server) {
            // not known yet: the connection test answers soon
            self.pending_wizard = self
                .signed_in_server(server)
                .map(|_| (server.to_string(), edit));
            if self.pending_wizard.is_some() {
                self.wanted_category = Some((SettingsCategory::IndexedFolders, None));
            }
            return;
        }
        // Add a folder… from anywhere shows Indexed folders behind the wizard
        self.wanted_category = Some((SettingsCategory::IndexedFolders, None));
        let ctx = self.wizard_context(server);
        let Some((wizard, path)) = FolderWizard::open(server, edit, &ctx) else {
            return;
        };
        self.wizard = Some(wizard);
        self.wizard_dismissed.remove(server);
        self.browse_command(Some(path));
        if ctx.databases.is_none() {
            let actions = self.admin.databases(server).map(|d| d.list());
            self.database_calls(server, actions.into_iter().flatten());
        }
        let load = self.web_links.load_needed([server]);
        self.commands.extend(load);
    }

    /// The wizard is over: its Server's list is read again before it may open
    /// the wizard by itself.
    fn close_wizard_done(&mut self) {
        if let Some(w) = self.wizard.take() {
            self.wizard_dismissed.insert(w.server().to_string());
        }
    }

    /// Adds the wizard's link to the Admin's list and stores it; when the list
    /// cannot take it now, the wizard says why.
    fn store_wizard_link(&mut self, server: &str, link: WebLinkText) {
        match self.web_links.store_appended(server, link) {
            Some((index, command)) => {
                if let Some(w) = self.wizard.as_mut() {
                    w.link_row(index);
                }
                self.commands.push(command);
            }
            None => {
                let ctx = self.wizard_context(server);
                if let Some(w) = self.wizard.as_mut() {
                    w.link_unavailable(&ctx);
                }
            }
        }
    }

    /// Finish: the Database call, or the link store when the Database is in.
    fn finish_wizard(&mut self) {
        let Some(server) = self.wizard.as_ref().map(|w| w.server().to_string()) else {
            return;
        };
        let ctx = self.wizard_context(&server);
        let Some(step) = self.wizard.as_mut().and_then(|w| w.finish(&ctx)) else {
            return;
        };
        match step {
            wizard::FinishStep::Close => self.close_wizard_done(),
            wizard::FinishStep::Link(link) => self.store_wizard_link(&server, link),
            wizard::FinishStep::Database(action) => {
                // the same checks as the Databases form: a name is trimmed, a
                // Database the seed manages is refused with the reason
                let (sent, refusal) = match self.admin.databases(&server) {
                    Some(d) => {
                        let sent = match action {
                            ServerDatabaseAction::Create(spec) => d.create(spec),
                            ServerDatabaseAction::Replace(spec) => d.replace(spec),
                            _ => None,
                        };
                        (sent, d.error())
                    }
                    None => (None, None),
                };
                if let Some(w) = self.wizard.as_mut() {
                    w.database_call(sent.clone(), refusal);
                }
                self.database_calls(&server, sent);
            }
        }
    }

    /// Opens the wizard of an Admin's empty Server when Indexed folders is
    /// the open category.
    fn open_wizard_for_empty_server(&mut self) {
        if self.wizard.is_some() || self.databases.iter().any(DatabaseDraft::live) {
            return;
        }
        let categories = self.categories();
        if self.open_category(&categories).0 != SettingsCategory::IndexedFolders {
            return;
        }
        let empty = categories
            .iter()
            .find(|c| c.category == SettingsCategory::IndexedFolders)
            .and_then(|_| self.admin.view())
            .into_iter()
            .flat_map(|a| a.servers)
            .find(|s| {
                !self.wizard_dismissed.contains(&s.server)
                    && self
                        .admin
                        .listed_roots(&s.server)
                        .is_some_and(|d| d.is_empty())
            })
            .map(|s| s.server);
        if let Some(server) = empty {
            self.open_wizard(&server, None);
        }
    }

    fn browse_command(&mut self, path: Option<String>) {
        let (Some(path), Some(w)) = (path, self.wizard.as_ref()) else {
            return;
        };
        self.commands.push(SettingsWindowCommand::BrowseFolder {
            server: w.server().to_string(),
            path,
            storage: TokenStorage::default(),
            pin: None,
        });
    }

    fn database_calls(
        &mut self,
        server: &str,
        actions: impl IntoIterator<Item = ServerDatabaseAction>,
    ) {
        for action in actions {
            self.admin_call(server, Some(AdminAction::Databases(action)));
        }
    }

    fn credential_calls(
        &mut self,
        server: &str,
        actions: impl IntoIterator<Item = CredentialAction>,
    ) {
        for action in actions {
            self.admin_call(server, Some(AdminAction::Credentials(action)));
        }
    }

    fn access_call(&mut self, server: &str, action: Option<AccessAction>) {
        self.admin_call(server, action.map(AdminAction::Access));
    }

    /// Emits an Admin call, with the Server's token storage and pin (the web
    /// has no Server entry: its defaults).
    fn admin_call(&mut self, server: &str, action: Option<AdminAction>) {
        let Some(action) = action else { return };
        let (storage, pin) = self
            .server(server)
            .map(|d| (d.token_storage, d.tls_fingerprint))
            .unwrap_or_default();
        self.commands.push(SettingsWindowCommand::AdminRequest {
            server: server.to_string(),
            storage,
            pin,
            action,
        });
    }

    /// Tells the host when the theme or language in effect changed.
    fn announce_preferences(&mut self) {
        let now = self.preferences.effective(&self.applied);
        if now.theme != self.announced.theme {
            self.commands
                .push(SettingsWindowCommand::ThemeChanged { theme: now.theme });
        }
        if now.scheme != self.announced.scheme {
            self.commands
                .push(SettingsWindowCommand::ColorSchemeChanged { scheme: now.scheme });
        }
        if now.language != self.announced.language {
            self.commands.push(SettingsWindowCommand::LanguageChanged {
                language: now.language,
            });
        }
        self.announced = now;
    }

    fn remap_change(&mut self, server: &str, change: RemapChange) {
        self.remap_change_accepted(server, change);
    }

    /// Applies the change; whether it was accepted.
    fn remap_change_accepted(&mut self, server: &str, change: RemapChange) -> bool {
        let Some(mut rules) = self.remap_rules(server) else {
            return false;
        };
        let accepted = self.remap.change(server, &mut rules, change);
        if accepted {
            // a target may have changed: look at every target again
            self.remap.refresh_checks();
            self.remap_store(server, rules);
        }
        accepted
    }

    /// Keeps the Server's rules: in the browser on the web, otherwise in the
    /// config file at once (not on Apply; unapplied edits are not written).
    fn remap_store(&mut self, server: &str, rules: Vec<RemapRuleText>) {
        if self.remap.is_web() {
            let command = self.remap.store_command(server, rules);
            self.commands.push(command);
        } else {
            write_rules(&mut self.applied, server, &rules);
            self.write_applied();
        }
    }

    fn request_remap_checks(&mut self) {
        let servers = self.remap_servers();
        let commands = self.remap.checks_needed(&servers);
        self.commands.extend(commands);
    }

    /// The running Update that was started under `name`.
    fn running_update(&mut self, name: &str) -> Option<&mut UpdateState> {
        self.updates
            .values_mut()
            .find(|u| u.running() && u.started_as.as_deref() == Some(name))
    }

    /// The row of the applied Database named `name`.
    fn applied_row(&self, name: &str) -> Option<DatabaseRowId> {
        self.databases
            .iter()
            .find(|d| d.applied.as_ref().is_some_and(|a| a.settings.name == name))
            .map(|d| d.id)
    }

    /// Drops the update state of rows that are gone for good.
    fn prune_updates(&mut self) {
        let rows: Vec<DatabaseRowId> = self.databases.iter().map(|d| d.id).collect();
        self.updates.retain(|id, _| rows.contains(id));
    }

    /// The Update reads the config file, so only a Database that is applied,
    /// unedited and has no write in flight can be updated, once at a time.
    fn update_now_enabled(&self, d: &DatabaseDraft) -> bool {
        d.applied.as_ref().is_some_and(|_| {
            !d.changed()
                && self.pending_writes.is_empty()
                && !self.updates.get(&d.id).is_some_and(UpdateState::running)
        })
    }

    /// Starts an Update of an applied Database unless one is running.
    fn start_update(&mut self, row: DatabaseRowId) {
        let Some(name) = self
            .databases
            .iter()
            .find(|d| d.id == row)
            .and_then(|d| d.applied.as_ref())
            .map(|a| a.settings.name.clone())
        else {
            return;
        };
        let state = self.updates.entry(row).or_default();
        if !state.control.request_start() {
            return;
        }
        state.started_as = Some(name.clone());
        state.failure = None;
        self.commands
            .push(SettingsWindowCommand::StartUpdate { database: name });
    }

    /// Writes the global exclusion list to the config file at once.
    fn write_global_exclusions(&mut self, list: &[String]) {
        exclusions::write(&mut self.applied, list);
        self.write_applied();
    }

    fn database_view(&self, d: &DatabaseDraft, p: DbProblems) -> DatabaseView {
        let applied = d.applied.as_ref().map(|a| &a.settings);
        let update = self.updates.get(&d.id);
        // the edit differs from the config, or the Index was built with
        // another Transform than the config names
        let edited =
            applied.is_some_and(|a| a.resolved_transform_id() != d.state.resolved_transform_id());
        let stale = applied
            .zip(update.and_then(|u| u.last.as_ref()))
            .is_some_and(|(a, last)| last.transform_id.as_deref() != a.resolved_transform_id());
        DatabaseView {
            id: d.id,
            name: d.state.name.clone(),
            error: p.database,
            roots: d
                .roots
                .iter()
                .zip(p.roots)
                .map(|(r, p)| RootView {
                    id: r.id,
                    scan_path: r.state.scan_path.clone(),
                    published_path: r.state.published_path.clone(),
                    published_is_default: !r.state.published_edited,
                    published_path_help: Message::plain("settings-databases-published-path-help"),
                    scan_path_error: p.scan,
                    published_path_error: p.published,
                    global_exclude: r.state.global_exclude,
                    exclude: r
                        .state
                        .exclude
                        .iter()
                        .zip(p.excludes)
                        .map(|(g, error)| ExcludeView {
                            glob: g.clone(),
                            error,
                        })
                        .collect(),
                })
                .collect(),
            one_filesystem: d.state.one_filesystem,
            one_filesystem_warning: (!d.state.one_filesystem).then_some(Message::plain(
                "settings-databases-warning-one-filesystem-off",
            )),
            transform: d.state.transform,
            transform_custom_id: d.state.transform_id.clone(),
            transform_choices: TRANSFORM_CHOICES.to_vec(),
            transform_error: p.transform,
            transform_notice: (edited || stale)
                .then_some(Message::plain("settings-databases-transform-needs-update")),
            update: UpdateView {
                row: UpdateRowView {
                    // "Update now" also needs an applied, unedited Database
                    can_start: self.update_now_enabled(d)
                        && update.is_none_or(|u| u.control.can_start()),
                    ..update.map(|u| u.control.row_view()).unwrap_or_default()
                },
                details: update.map(|u| u.control.details()).unwrap_or_default(),
                last: update.and_then(|u| u.last.clone()),
                failure: update
                    .and_then(|u| u.failure.as_ref())
                    .map(update_failure_message),
            },
        }
    }

    fn discard_edits(&mut self) {
        self.pending_removal_row = None;
        let mut databases = std::mem::take(&mut self.databases);
        databases.retain(|d| d.applied.is_some());
        for d in &mut databases {
            if let Some(a) = d.applied.clone() {
                d.state = a.settings;
                d.removal = None;
                d.roots = self.root_drafts(&a.roots);
            }
        }
        self.databases = databases;
    }

    fn root_drafts(&mut self, states: &[RootState]) -> Vec<RootDraft> {
        states
            .iter()
            .enumerate()
            .map(|(i, state)| RootDraft {
                id: self.new_root_id(),
                applied_index: Some(i),
                state: state.clone(),
            })
            .collect()
    }

    fn new_row_id(&mut self) -> DatabaseRowId {
        let id = DatabaseRowId(self.next_row_id);
        self.next_row_id += 1;
        id
    }

    fn new_root_id(&mut self) -> RootRowId {
        let id = RootRowId(self.next_root_id);
        self.next_root_id += 1;
        id
    }

    fn database_mut(&mut self, id: DatabaseRowId) -> Option<&mut DatabaseDraft> {
        self.databases.iter_mut().find(|d| d.id == id && d.live())
    }

    fn root_mut(&mut self, id: RootRowId) -> Option<&mut RootDraft> {
        self.databases
            .iter_mut()
            .filter(|d| d.live())
            .flat_map(|d| d.roots.iter_mut())
            .find(|r| r.id == id)
    }

    fn field_edited(&mut self, field: FieldId, value: String) {
        match field {
            FieldId::DatabaseName(row) => {
                if let Some(d) = self.database_mut(row) {
                    d.state.name = value;
                }
            }
            FieldId::TransformId(row) => {
                if let Some(d) = self.database_mut(row) {
                    d.state.transform_id = value;
                }
            }
            FieldId::ScanPath(root) => {
                if let Some(r) = self.root_mut(root) {
                    r.set_scan_path(value);
                }
            }
            FieldId::PublishedPath(root) => {
                if let Some(r) = self.root_mut(root) {
                    // emptying the field goes back to following the Scan path
                    r.state.published_edited = !value.is_empty();
                    r.state.published_path = if value.is_empty() {
                        canonical_published_path(&r.state.scan_path)
                    } else {
                        value
                    };
                }
            }
            FieldId::Exclude(root, index) => {
                if let Some(r) = self.root_mut(root)
                    && let Some(g) = r.state.exclude.get_mut(index)
                {
                    *g = value;
                }
            }
        }
    }

    fn add_database(&mut self) {
        let taken: Vec<&str> = self
            .databases
            .iter()
            .map(|d| d.state.name.as_str())
            .collect();
        let name = (1..)
            .map(|n| match n {
                1 => "database".to_string(),
                n => format!("database-{n}"),
            })
            .find(|n| !taken.contains(&n.as_str()))
            .unwrap_or_default();
        let id = self.new_row_id();
        self.databases.push(DatabaseDraft {
            id,
            applied: None,
            state: DbSettings {
                name,
                one_filesystem: true,
                transform: TransformPreset::None,
                transform_id: String::new(),
            },
            roots: Vec::new(),
            removal: None,
        });
    }

    fn add_root(&mut self, database: DatabaseRowId, state: RootState) {
        let id = self.new_root_id();
        if let Some(d) = self.database_mut(database) {
            d.roots.push(RootDraft {
                id,
                applied_index: None,
                state,
            });
        }
    }

    /// The edits are applied: removed rows go, the rest becomes the applied state.
    fn finalize_drafts(&mut self) {
        self.pending_removal_row = None;
        self.databases.retain(DatabaseDraft::live);
        for d in &mut self.databases {
            d.applied = Some(d.edited());
            for (i, r) in d.roots.iter_mut().enumerate() {
                r.applied_index = Some(i);
            }
        }
    }

    /// Drafts for the Databases of `doc`; rows of Databases whose name is in
    /// `reuse` keep their identity.
    fn drafts_for(
        &mut self,
        doc: &DocumentMut,
        reuse: &[(String, DatabaseRowId)],
    ) -> Vec<DatabaseDraft> {
        let mut drafts = Vec::new();
        for state in read_databases(doc) {
            let id = match reuse.iter().find(|(n, _)| *n == state.settings.name) {
                Some((_, id)) => *id,
                None => self.new_row_id(),
            };
            drafts.push(DatabaseDraft {
                id,
                state: state.settings.clone(),
                roots: self.root_drafts(&state.roots),
                applied: Some(state),
                removal: None,
            });
        }
        drafts
    }

    fn config_reloaded(&mut self, text: &str) {
        let doc: DocumentMut = match text.parse() {
            Ok(doc) => doc,
            Err(_) => {
                self.external_error =
                    Some(Message::plain("settings-error-external-config-invalid"));
                return;
            }
        };
        self.external_error = None;
        // our own write coming back (any of those in flight), or a touch that
        // changed nothing
        let echo =
            text == self.applied.to_string() || self.pending_writes.iter().any(|w| w.text == text);
        if echo {
            self.pending_external_doc = None;
        } else if self.dirty() {
            self.pending_external_doc = Some(doc);
        } else {
            self.pending_external_doc = None;
            self.load(doc);
        }
    }

    /// Takes `doc` as the applied document. Rows of Databases that keep their
    /// name keep their identity.
    fn load(&mut self, doc: DocumentMut) {
        let old: Vec<(String, DatabaseRowId)> = self
            .databases
            .iter()
            .filter_map(|d| d.applied.as_ref().map(|a| (a.settings.name.clone(), d.id)))
            .collect();
        self.pending_removal_row = None;
        self.databases = self.drafts_for(&doc, &old);
        self.set_applied(doc);
        // a Server the file brings (or a User it changes) has not been asked
        let unasked: Vec<String> = self
            .server_defs
            .iter()
            .filter(|s| s.token_id.is_some() && !self.sync.has_listing(&s.url))
            .map(|s| s.url.clone())
            .collect();
        for url in unasked {
            self.ask_sync_databases(&url);
        }
        // the file's content wins over writes still in flight, so a failure
        // of one must not restore an older snapshot; a write error stays
        // (it may be a Server change that still wants its retry)
        for w in &mut self.pending_writes {
            w.before_apply = None;
        }
        self.prune_updates();
        let urls: Vec<String> = self.server_defs.iter().map(|s| s.url.clone()).collect();
        self.connections.retain(|(u, _)| urls.contains(u));
    }

    fn begin_sign_in(&mut self, url: &str, kind: SignInKind) {
        if self.busy() {
            return;
        }
        let Some(url) = normalise_server_url(url) else {
            self.sign_in_error = None;
            self.storing = None;
            self.info_trust = self.info_trust.take().filter(|t| t.confirmed);
            self.url_error = Some(Message::plain("settings-servers-error-invalid-url"));
            return;
        };
        // a Server that has a token has no Guest to continue as; nothing else
        // is touched (a secret store that may still fail keeps its rollback)
        if matches!(kind, SignInKind::Guest) && self.has_account_or_guest(&url) {
            return;
        }
        // a prompt nobody confirmed is not carried into another sign-in
        self.info_trust = self.info_trust.take().filter(|t| t.confirmed);
        self.sign_in_error = None;
        self.storing = None;
        self.url_error = None;
        if self.changed_certificate(&url).is_some() {
            self.sign_in_error = Some(certificate_changed_message());
            return;
        }
        self.guest_offer = self.guest_offer.take().filter(|o| *o == url);
        let pin = self.pin_for(&url);
        // a fingerprint confirmed in the lookup is written when this works
        let confirmed = self
            .info_trust
            .as_ref()
            .filter(|t| {
                t.confirmed
                    && t.url == url
                    && self
                        .server(&url)
                        .is_none_or(|s| s.tls_fingerprint.is_none())
            })
            .map(|t| t.fingerprint.clone());
        self.start_sign_in(SignIn {
            url,
            kind,
            pin,
            confirmed,
            stage: SignInStage::InFlight,
        });
    }

    /// The add-Server form's URL was entered: ask the Server what it offers.
    fn look_up_server_info(&mut self, url: &str) {
        let Some(url) = normalise_server_url(url) else {
            self.info_lookup = None;
            self.guest_offer = None;
            self.info_trust = None;
            return;
        };
        // the same URL again (Return, then the field losing focus): the answer
        // is awaited or already shown
        if self.info_lookup.as_ref() == Some(&url) || self.guest_offer.as_ref() == Some(&url) {
            return;
        }
        if self.guest_offer.as_ref().is_some_and(|o| *o != url) {
            self.guest_offer = None;
        }
        if self.info_trust.as_ref().is_some_and(|t| t.url != url) {
            self.info_trust = None;
        }
        // the prompt for this URL is open: another lookup could only swap
        // the fingerprint under the user's eyes (and clicking Trust may blur
        // the URL field and send this very request)
        if self.info_trust.as_ref().is_some_and(|t| !t.confirmed) {
            return;
        }
        if self.changed_certificate(&url).is_some() {
            // the previous URL's answer must not stay
            self.info_lookup = None;
            self.guest_offer = None;
            return;
        }
        let pin = self.pin_for(&url);
        self.info_lookup = Some(url.clone());
        self.commands
            .push(SettingsWindowCommand::LookUpServerInfo { url, pin });
    }

    /// The certificate to accept for `url`: the stored pin, or the one the
    /// user confirmed for the Add Server lookup.
    fn pin_for(&self, url: &str) -> Option<Fingerprint> {
        self.server(url)
            .and_then(|s| s.tls_fingerprint)
            .or_else(|| {
                self.info_trust
                    .as_ref()
                    .filter(|t| t.confirmed && t.url == url)
                    .map(|t| t.fingerprint.clone())
            })
    }

    /// Whether the Server entry now holds a pin the in-flight sign-in to
    /// `url` was not sent with: its answer is about another certificate.
    fn pin_replaced_meanwhile(&self, url: &str) -> bool {
        let stored = self.server(url).and_then(|s| s.tls_fingerprint);
        stored.is_some() && stored != self.sign_in.as_ref().and_then(|s| s.pin.clone())
    }

    /// Ends the in-flight sign-in without writing anything.
    fn drop_stale_sign_in(&mut self) {
        self.sign_in = None;
        self.info_trust = None;
        self.sign_in_error = Some(certificate_changed_message());
    }

    /// The Server was reached as the Guest: keep it, with no token.
    fn guest_sign_in_succeeded(&mut self, url: String) {
        if !self
            .sign_in
            .as_ref()
            .is_some_and(|s| s.in_flight(&url) && matches!(s.kind, SignInKind::Guest))
        {
            return;
        }
        // the file changed while the request was out: what it holds now is
        // not overwritten
        if self.signed_in_server(&url).is_some() {
            self.sign_in = None;
            return;
        }
        if self.pin_replaced_meanwhile(&url) {
            return self.drop_stale_sign_in();
        }
        let confirmed_pin = self.sign_in.take().and_then(|s| s.confirmed);
        self.guest_offer = None;
        self.info_trust = None;
        set_server(&mut self.applied, &url, "", None, TokenStorage::File, true);
        if let Some(pin) = &confirmed_pin {
            set_pin(&mut self.applied, &url, pin);
        }
        self.connections.retain(|(u, _)| *u != url);
        self.write_applied();
    }

    fn sso_sign_in_cancelled(&mut self) {
        let Some(sign_in) = &self.sign_in else {
            return;
        };
        if !matches!(sign_in.kind, SignInKind::Sso) {
            return;
        }
        if sign_in.is_in_flight() {
            self.commands.push(SettingsWindowCommand::CancelSsoSignIn {
                url: sign_in.url.clone(),
            });
        }
        self.sign_in = None;
        self.sign_in_error = Some(sign_in_failure_message(SignInFailure::Cancelled));
    }

    fn start_sign_in(&mut self, sign_in: SignIn) {
        self.commands.push(match &sign_in.kind {
            SignInKind::Password { username, password } => SettingsWindowCommand::SignIn {
                url: sign_in.url.clone(),
                username: username.clone(),
                password: password.clone(),
                token_name: self.token_name.clone(),
                pin: sign_in.pin.clone(),
            },
            SignInKind::Sso => SettingsWindowCommand::SsoSignIn {
                url: sign_in.url.clone(),
                token_name: self.token_name.clone(),
                pin: sign_in.pin.clone(),
            },
            SignInKind::Guest => SettingsWindowCommand::ConnectAsGuest {
                url: sign_in.url.clone(),
                pin: sign_in.pin.clone(),
            },
        });
        self.sign_in = Some(sign_in);
    }

    fn certificate_untrusted(&mut self, url: String, fingerprint: Fingerprint) {
        // only the answer to a sign-in to a Server that has no pin yet
        let known_pin = self
            .server(&url)
            .is_some_and(|s| s.tls_fingerprint.is_some());
        if let Some(sign_in) = &mut self.sign_in
            && sign_in.in_flight(&url)
            && sign_in.pin.is_none()
            && !known_pin
        {
            sign_in.stage = SignInStage::AwaitingTrust(fingerprint);
            return;
        }
        // the Add Server lookup of a self-signed Server: the same prompt
        if self.sign_in.is_none()
            && self.info_lookup.as_deref() == Some(url.as_str())
            && !known_pin
            && self.pin_for(&url).is_none()
        {
            self.info_lookup = None;
            self.info_trust = Some(InfoTrust {
                url,
                fingerprint,
                confirmed: false,
            });
        }
    }

    fn trust_certificate(&mut self, url: &str, shown: &Fingerprint) {
        if self.sign_in.is_none() {
            return self.trust_lookup_certificate(url, shown);
        }
        let Some(mut sign_in) = self.sign_in.take() else {
            return;
        };
        let SignInStage::AwaitingTrust(fingerprint) = &sign_in.stage else {
            self.sign_in = Some(sign_in);
            return;
        };
        // only what the user was shown can be trusted
        if sign_in.url != url || fingerprint != shown {
            self.sign_in = Some(sign_in);
            return;
        }
        let fingerprint = fingerprint.clone();
        sign_in.pin = Some(fingerprint.clone());
        sign_in.confirmed = Some(fingerprint);
        sign_in.stage = SignInStage::InFlight;
        self.start_sign_in(sign_in);
    }

    /// The user confirmed the certificate the lookup met: ask again with it
    /// as the pin, and keep it for the sign-in.
    fn trust_lookup_certificate(&mut self, url: &str, shown: &Fingerprint) {
        let Some(trust) = self
            .info_trust
            .as_mut()
            .filter(|t| !t.confirmed && t.url == url && t.fingerprint == *shown)
        else {
            return;
        };
        trust.confirmed = true;
        let (url, pin) = (trust.url.clone(), trust.fingerprint.clone());
        self.info_lookup = Some(url.clone());
        self.commands.push(SettingsWindowCommand::LookUpServerInfo {
            url,
            pin: Some(pin),
        });
    }

    fn certificate_changed(&mut self, url: String, pinned: Fingerprint, presented: Fingerprint) {
        // the certificate confirmed for the lookup changed again
        if self
            .info_trust
            .as_ref()
            .is_some_and(|t| t.confirmed && t.url == url && t.fingerprint == pinned)
        {
            self.info_trust = None;
            self.info_lookup = None;
            self.guest_offer = None;
            self.sign_in_error = Some(certificate_changed_message());
            // a sign-in that went out with that pin is over too
            if self
                .sign_in
                .as_ref()
                .is_some_and(|s| s.in_flight(&url) && s.confirmed.as_ref() == Some(&pinned))
            {
                self.sign_in = None;
            }
            // the entry may hold the very pin that was just confirmed: then
            // the change is the stored pin's too
            if self.server(&url).and_then(|s| s.tls_fingerprint).as_ref() != Some(&pinned) {
                return;
            }
        }
        // a certificate the user confirmed a moment ago changed again
        if self
            .sign_in
            .as_ref()
            .is_some_and(|s| s.in_flight(&url) && s.confirmed.as_ref() == Some(&pinned))
        {
            self.sign_in = None;
            self.sign_in_error = Some(certificate_changed_message());
            return;
        }
        // only a report about the pin that is stored counts
        if self.server(&url).and_then(|s| s.tls_fingerprint).as_ref() != Some(&pinned) {
            return;
        }
        self.changed_certificates.retain(|(u, _)| *u != url);
        self.changed_certificates
            .push((url.clone(), CertificateChange { pinned, presented }));
        // whatever was in flight to that Server is over
        if self.sign_in.as_ref().is_some_and(|s| s.in_flight(&url)) {
            self.sign_in = None;
            self.sign_in_error = Some(certificate_changed_message());
        }
        self.connections
            .retain(|(u, c)| *u != url || *c != ConnectionStatus::Testing);
        // an Admin call that was out got this instead of its answer
        self.admin.calls_lost(&url);
        self.sync.lost(&url);
        if let Some(l) = &mut self.leaving
            && l.url == url
        {
            l.revoke_failed = true;
        }
    }

    fn trust_new_certificate(&mut self, url: &str) {
        let Some(change) = self.changed_certificate(url) else {
            return;
        };
        self.changed_certificates.retain(|(u, _)| u != url);
        set_pin(&mut self.applied, url, &change.presented);
        self.write_applied();
        self.ask_sync_databases(url);
    }

    /// The unresolved certificate change of the Server at `url`; one against
    /// a pin that is gone does not count.
    fn changed_certificate(&self, url: &str) -> Option<CertificateChange> {
        let pin = self.server(url)?.tls_fingerprint?;
        self.changed_certificates
            .iter()
            .find(|(u, c)| u == url && c.pinned == pin)
            .map(|(_, c)| c.clone())
    }

    fn sign_in_succeeded(&mut self, url: String, username: &str, token_id: i64, token: Secret) {
        if !self.sign_in.as_ref().is_some_and(|s| s.in_flight(&url)) {
            return;
        }
        if self.pin_replaced_meanwhile(&url) {
            // The Server issued a token, and the model has no command to
            // discard it (RevokeToken authenticates with the stored token,
            // which this one is not): it stays with the Server, in the
            // user's token list. A host that fails a StoreSecret discards
            // its token itself (the GUI's SettingsHost::discard_token).
            return self.drop_stale_sign_in();
        }
        let confirmed_pin = self.sign_in.take().and_then(|s| s.confirmed);
        self.info_trust = None;
        self.guest_offer = None;
        self.storing = Some(Storing {
            url: url.clone(),
            existed: self.server(&url).is_some(),
            was_guest: self.guest_server(&url).is_some(),
        });
        // the old token goes first: the host authenticates the revoke with
        // the secret that StoreSecret is about to replace
        if let Some(old) = self.server(&url)
            && let Some(old_id) = old.token_id
        {
            self.commands.push(SettingsWindowCommand::RevokeToken {
                url: url.clone(),
                token_id: old_id,
                storage: old.token_storage,
                pin: confirmed_pin.clone().or(old.tls_fingerprint),
            });
        }
        let storage = if self.keychain {
            TokenStorage::Keychain
        } else {
            TokenStorage::File
        };
        self.commands.push(SettingsWindowCommand::StoreSecret {
            url: url.clone(),
            secret: token,
            storage,
        });
        if let Some(old) = self.server(&url)
            && old.token_storage != storage
        {
            self.commands.push(SettingsWindowCommand::DeleteSecret {
                url: url.clone(),
                storage: old.token_storage,
            });
        }
        set_server(
            &mut self.applied,
            &url,
            username,
            Some(token_id),
            storage,
            false,
        );
        if let Some(pin) = &confirmed_pin {
            set_pin(&mut self.applied, &url, pin);
        }
        self.connections.retain(|(u, _)| *u != url);
        self.write_applied();
        // who the new token belongs to: is the Admin section shown? Asked
        // after the token is stored and the entry written.
        self.probe_admin(&url);
        self.ask_sync_databases(&url);
    }

    /// Asks the Server who the signed-in token belongs to (`GET
    /// /api/v1/user`), for `ConnectionInfo::is_admin`; the connection status
    /// shown is not touched.
    fn probe_admin(&mut self, url: &str) {
        if let Some(server) = self.signed_in_server(url) {
            self.commands.push(SettingsWindowCommand::TestConnection {
                url: url.to_string(),
                storage: server.token_storage,
                pin: server.tls_fingerprint,
            });
        }
    }

    fn secret_store_failed(&mut self, url: &str) {
        let Some(storing) = self.storing.take() else {
            return;
        };
        if storing.url != url || self.server(url).is_none() {
            return;
        }
        if storing.was_guest {
            // back to what it was: a guest Server, not a signed-out User's
            set_server(&mut self.applied, url, "", None, TokenStorage::File, true);
        } else if storing.existed {
            clear_token(&mut self.applied, url);
        } else {
            remove_server(&mut self.applied, url);
        }
        self.connections.retain(|(u, _)| u != url);
        self.sign_in_error = Some(Message::plain("settings-servers-error-store-secret"));
        self.write_applied();
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            applied: self.applied.clone(),
            databases: self.databases.clone(),
        }
    }

    fn set_applied(&mut self, doc: DocumentMut) {
        self.applied = doc;
        (self.server_defs, self.remap_problems) = parse_servers(&self.applied);
        self.sync.retain(&self.server_defs);
    }

    /// Takes a failed Apply back: the rows' applied state, Root indices and
    /// pending removals return to what they were, and removed rows come back.
    /// What the user typed since stays.
    fn restore(&mut self, before: Snapshot) {
        self.set_applied(before.applied);
        for (pos, old) in before.databases.into_iter().enumerate() {
            match self.databases.iter_mut().find(|d| d.id == old.id) {
                Some(d) => {
                    d.applied = old.applied;
                    d.removal = old.removal;
                    for r in &mut d.roots {
                        r.applied_index = old
                            .roots
                            .iter()
                            .find(|o| o.id == r.id)
                            .and_then(|o| o.applied_index);
                    }
                }
                None => {
                    let at = pos.min(self.databases.len());
                    self.databases.insert(at, old);
                }
            }
        }
    }

    fn push_write(
        &mut self,
        text: String,
        before_apply: Option<Snapshot>,
        delete_indexes: Vec<String>,
    ) {
        let id = self.next_write_id;
        self.next_write_id += 1;
        self.pending_writes.push(PendingWrite {
            id,
            text: text.clone(),
            before_apply,
            delete_indexes,
            history_limit: history_limit_from_text(&text),
        });
        self.commands
            .push(SettingsWindowCommand::WriteConfig { id, text });
    }

    fn config_write_failed(&mut self, id: u64) {
        let Some(i) = self.pending_writes.iter().position(|w| w.id == id) else {
            return;
        };
        let failed = self.pending_writes.remove(i);
        // a later write carries this one's state too: it decides
        if i < self.pending_writes.len() {
            let mut deletes = failed.delete_indexes;
            deletes.append(&mut self.pending_writes[i].delete_indexes);
            self.pending_writes[i].delete_indexes = deletes;
            return;
        }
        if let Some(before) = failed.before_apply {
            self.restore(before);
        }
        self.write_error = Some(Message::plain("settings-error-config-write-failed"));
    }

    fn start_leaving(&mut self, url: String, kind: LeaveKind) {
        self.storing = None;
        let Some(server) = self.server(&url) else {
            return;
        };
        let token_id = server.token_id;
        let storage = server.token_storage;
        // no request goes to a Server with a changed certificate, so its
        // token cannot be revoked now
        let blocked = self.changed_certificate(&url).is_some();
        self.leaving = Some(Leaving {
            url: url.clone(),
            kind,
            token_id,
            revoke_failed: blocked && token_id.is_some(),
        });
        match token_id {
            Some(_) if blocked => {}
            Some(token_id) => self.commands.push(SettingsWindowCommand::RevokeToken {
                url,
                token_id,
                storage,
                pin: server.tls_fingerprint,
            }),
            None => self.finish_leaving(),
        }
    }

    /// The revoke is done (or skipped): clean up and write the config.
    fn finish_leaving(&mut self) {
        let Some(leaving) = self.leaving.take() else {
            return;
        };
        let url = leaving.url;
        self.pending_wizard.take_if(|(s, _)| *s == url);
        let Some(server) = self.server(&url) else {
            return;
        };
        if !server.guest {
            self.commands.push(SettingsWindowCommand::DeleteSecret {
                url: url.clone(),
                storage: server.token_storage,
            });
        }
        match leaving.kind {
            LeaveKind::Remove {
                delete_synced_indexes,
            } => {
                if delete_synced_indexes {
                    self.commands
                        .push(SettingsWindowCommand::DeleteSyncedIndexes {
                            url: url.clone(),
                            username: server.username.clone(),
                            pin: server.tls_fingerprint.clone(),
                        });
                }
                remove_server(&mut self.applied, &url);
            }
            LeaveKind::SignOut => clear_token(&mut self.applied, &url),
        }
        self.connections.retain(|(u, _)| *u != url);
        self.admin.set_admin(&url, false);
        self.write_applied();
    }

    /// The Servers of the last applied document.
    fn servers(&self) -> Vec<ServerDef> {
        self.server_defs.clone()
    }

    fn server(&self, url: &str) -> Option<ServerDef> {
        self.server_defs.iter().find(|s| s.url == url).cloned()
    }

    /// Whether a Server operation is under way: sign-in, removal
    /// confirmation, or sign-out / removal.
    fn busy(&self) -> bool {
        self.sign_in.is_some() || self.pending_removal.is_some() || self.leaving.is_some()
    }

    /// The Server at `url` when it is used as the Guest.
    fn guest_server(&self, url: &str) -> Option<ServerDef> {
        self.server(url).filter(|s| s.guest)
    }

    /// The Server is stored with an API token or as the Guest.
    fn has_account_or_guest(&self, url: &str) -> bool {
        self.server(url)
            .is_some_and(|s| s.token_id.is_some() || s.guest)
    }

    fn signed_in_server(&self, url: &str) -> Option<ServerDef> {
        self.server(url).filter(|s| s.token_id.is_some())
    }

    fn set_connection(&mut self, url: &str, status: ConnectionStatus) {
        match self.connections.iter_mut().find(|(u, _)| u == url) {
            Some((_, s)) => *s = status,
            None => self.connections.push((url.to_string(), status)),
        }
    }

    /// Writes a sync toggle to the config at once (not on Apply, like the
    /// Remap rules). Only a Server with an API token has them, and only a
    /// Database the Server listed or the config marks.
    fn sync_option_toggled(&mut self, url: &str, database: &str, option: SyncOption, on: bool) {
        let Some(server) = self.signed_in_server(url) else {
            return;
        };
        if !self.sync.knows(&server, database) {
            return;
        }
        let marked = server.synced.iter().find(|s| s.database == database);
        match (option, marked) {
            (SyncOption::Keep, None) if on => {
                sync_options::write_mark(&mut self.applied, url, database);
                self.sync.withdraw_offer(url, database);
            }
            (SyncOption::Keep, Some(_)) if !on => {
                remove_synced(&mut self.applied, url, database);
                self.sync.offer_deletion(&server, database);
            }
            (SyncOption::FoldedNames, Some(m)) if m.folded_names != on => {
                sync_options::write_option(&mut self.applied, url, database, option, on)
            }
            (SyncOption::Automatic, Some(m)) if m.automatic != on => {
                sync_options::write_option(&mut self.applied, url, database, option, on)
            }
            _ => return,
        }
        self.write_applied();
    }

    /// Whether the config marks `database` of the Server for `username`: the
    /// applied one, or one that changed on disk and waits for the user's
    /// answer (the Synced index is wanted by whoever reads that file).
    fn is_marked_for(&self, url: &str, username: &str, database: &str) -> bool {
        sync_options::is_marked(&self.server_defs, url, username, database)
            || self.pending_external_doc.as_ref().is_some_and(|doc| {
                sync_options::is_marked(&parse_servers(doc).0, url, username, database)
            })
    }

    /// Asks the Server for its Databases, unless it is not signed in to (a
    /// guest Server has no User, so nothing of its own to sync) or its
    /// certificate changed.
    fn ask_sync_databases(&mut self, url: &str) {
        if self.changed_certificate(url).is_some() {
            return;
        }
        if let Some(def) = self.signed_in_server(url) {
            let request = self.sync.requested(&def);
            self.commands
                .push(SettingsWindowCommand::FetchSyncDatabases {
                    server: url.to_string(),
                    request,
                    storage: def.token_storage,
                    pin: def.tls_fingerprint,
                });
        }
    }

    fn sync_view(&self) -> Vec<SyncServerView> {
        self.sync.view(&self.server_defs)
    }

    /// The Servers with a Web links list: the page's own on the web, the
    /// signed-in ones natively; each with whether the viewer is its Admin.
    /// None for the Guest.
    fn web_links_servers(&self) -> Vec<(String, bool)> {
        if self.viewer.is_guest() {
            return Vec::new();
        }
        let urls: Vec<String> = if self.web {
            self.web_link_servers.clone()
        } else {
            self.server_defs
                .iter()
                .filter(|s| !s.guest && s.token_id.is_some())
                .map(|s| s.url.clone())
                .collect()
        };
        urls.into_iter()
            .map(|url| {
                let admin = self.admin.is_admin_of(&url);
                (url, admin)
            })
            .collect()
    }

    /// What the window shows of `part` of `server` is asked for again.
    fn server_config_changed(&mut self, server: &str, part: ServerConfigPart) {
        if !self.admin.is_admin_of(server) && part != ServerConfigPart::WebLinks {
            return;
        }
        match part {
            ServerConfigPart::Databases => {
                if self.admin.listed_roots(server).is_some() {
                    let actions = self.admin.databases(server).map(|d| d.list());
                    self.database_calls(server, actions.into_iter().flatten());
                }
                let action = self.admin.access(server).and_then(|a| a.list_databases());
                self.access_call(server, action);
            }
            ServerConfigPart::Users => {
                let action = self.admin.list(server);
                self.admin_call(server, action);
            }
            ServerConfigPart::Access => {
                let actions = self
                    .admin
                    .access(server)
                    .map(|a| a.reload())
                    .unwrap_or_default();
                for action in actions {
                    self.access_call(server, Some(action));
                }
            }
            ServerConfigPart::WebLinks => {
                if self.web_links_listed(server) {
                    let command = self.web_links.reload_if_clean(server);
                    self.commands.extend(command);
                }
            }
            ServerConfigPart::SavedSearches => {}
            ServerConfigPart::Settings => {
                let action = self.admin.guest_access_get(server);
                self.admin_call(server, action);
                let action = self.admin.public_url_refresh(server);
                self.admin_call(server, action);
                if self.admin.listed_roots(server).is_some() {
                    let actions = self.admin.databases(server).map(|d| d.list());
                    self.database_calls(server, actions.into_iter().flatten());
                }
            }
        }
    }

    fn web_links_listed(&self, server: &str) -> bool {
        self.web_links_servers()
            .iter()
            .any(|(url, _)| url == server)
    }

    /// Whether the viewer may edit the list: their own always, the Admin's
    /// when they are its Admin.
    fn web_links_editable(&self, server: &str, scope: WebLinkScope) -> bool {
        self.web_links_servers()
            .iter()
            .find(|(url, _)| url == server)
            .is_some_and(|(_, admin)| scope == WebLinkScope::Own || *admin)
    }

    fn edit_web_links(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        change: impl FnOnce(&mut Vec<WebLinkText>),
    ) {
        let editable = self.web_links_editable(server, scope);
        self.web_links.edit(server, scope, editable, change);
    }

    /// Asks for the lists of each Server listed and not asked yet, once the
    /// Web links category is the one open.
    fn request_web_links(&mut self) {
        let categories = self.categories();
        if self.open_category(&categories).0 != SettingsCategory::WebLinks {
            return;
        }
        let servers = self.web_links_servers();
        let commands = self
            .web_links
            .load_needed(servers.iter().map(|(url, _)| url.as_str()));
        self.commands.extend(commands);
    }

    fn web_links_view(&self) -> Option<WebLinksView> {
        (!self.viewer.is_guest()).then(|| self.web_links.view(&self.web_links_servers()))
    }

    /// The Remap section's view; a Guest (or a guest Server) has no account to
    /// fetch suggested rules with.
    fn remap_view(&self) -> RemapView {
        let mut view = self.remap.view(self.remap_servers(), &self.remap_problems);
        for server in &mut view.servers {
            if self.viewer.is_guest() || self.guest_server(&server.url).is_some() {
                server.import_enabled = false;
            }
        }
        view
    }

    /// Starts listing the User's own tokens.
    fn list_own_tokens(&mut self) {
        self.own_tokens.start_loading();
        self.commands.push(SettingsWindowCommand::ListOwnTokens);
    }

    /// Whether this viewer has "What you can search" / "What guests see" (not an Admin).
    fn has_own_rules_category(&self) -> bool {
        self.categories()
            .iter()
            .any(|c| c.category == SettingsCategory::WhatYouCanSearch)
    }

    /// Fetches the viewer's own rules the first time their category is open.
    fn load_own_rules_if_open(&mut self) {
        if !self.web {
            return;
        }
        let categories = self.categories();
        if self.open_category(&categories).0 == SettingsCategory::WhatYouCanSearch
            && self.own_rules.first_request()
        {
            self.commands
                .push(SettingsWindowCommand::LoadOwnEffectiveRules);
        }
    }

    /// Keeps a changed theme, language or History limit: in the browser's
    /// storage on the web (`StorePreferences`), in the config file otherwise.
    fn preferences_changed(&mut self) {
        if self.web {
            let stored = self.preferences.stored(&self.applied);
            self.commands
                .push(SettingsWindowCommand::StorePreferences(stored));
        } else {
            self.write_applied();
        }
    }

    /// Writes the last applied document (without unapplied edits).
    fn write_applied(&mut self) {
        self.set_applied(self.applied.clone());
        self.push_write(self.applied.to_string(), None, Vec::new());
    }

    /// Takes the side effects queued since the last call. The Web links
    /// commands leave the section without the Server's token storage and pin;
    /// they are filled in here, the way an Admin call has them (the web has no
    /// Server entry: its defaults).
    pub fn drain_commands(&mut self) -> Vec<SettingsWindowCommand> {
        let mut commands = std::mem::take(&mut self.commands);
        for command in &mut commands {
            if let SettingsWindowCommand::LoadWebLinks {
                server,
                storage,
                pin,
            }
            | SettingsWindowCommand::BrowseFolder {
                server,
                storage,
                pin,
                ..
            }
            | SettingsWindowCommand::StoreAdminWebLinks {
                server,
                storage,
                pin,
                ..
            }
            | SettingsWindowCommand::StoreOwnWebLinks {
                server,
                storage,
                pin,
                ..
            } = command
            {
                (*storage, *pin) = self
                    .server(server)
                    .map(|d| (d.token_storage, d.tls_fingerprint))
                    .unwrap_or_default();
            }
        }
        commands
    }

    /// The current view state.
    pub fn view(&self) -> ViewState {
        let categories = self.categories();
        let open = self.open_category(&categories);
        let problems = self.validate(&self.edited_document());
        let apply_enabled = (self.dirty() || self.write_error.is_some()) && !problems.any();
        let global_exclusions = GlobalExclusionsView {
            patterns: exclusions::read(&self.applied),
            error: self.global_error.clone().or(problems.global.clone()),
            hint: Message::plain("settings-global-exclusions-hint"),
            add_text: self.global_add_text.clone(),
            update_all_enabled: self
                .databases
                .iter()
                .any(|d| d.live() && self.update_now_enabled(d)),
        };
        ViewState {
            global_exclusions,
            databases: self
                .databases
                .iter()
                .zip(problems.databases)
                .filter(|(d, _)| d.live())
                .map(|(d, p)| self.database_view(d, p))
                .collect(),
            pending_database_removal: self.pending_removal_row,
            form_errors: problems.form,
            dirty: self.dirty(),
            apply_enabled,
            servers: self
                .servers()
                .into_iter()
                .map(|s| ServerView {
                    signed_in: s.token_id.is_some(),
                    guest: s.guest,
                    test_enabled: (s.token_id.is_some() || s.guest)
                        && self.leaving.is_none()
                        && self.changed_certificate(&s.url).is_none(),
                    certificate_changed: self.changed_certificate(&s.url),
                    pinned_fingerprint: s.tls_fingerprint.clone(),
                    sign_out_enabled: s.token_id.is_some() && !self.busy(),
                    remove_enabled: !self.busy(),
                    connection: self
                        .connections
                        .iter()
                        .find(|(u, _)| *u == s.url)
                        .map(|(_, c)| c.clone())
                        .unwrap_or_default(),
                    url: s.url,
                    username: s.username,
                })
                .collect(),
            server_sign_in_pending: self.sign_in.as_ref().is_some_and(SignIn::is_in_flight),
            server_sign_in_sso_pending: self
                .sign_in
                .as_ref()
                .is_some_and(|s| s.is_in_flight() && matches!(s.kind, SignInKind::Sso)),
            server_sign_in_error: self.sign_in_error.clone(),
            server_url_error: self.url_error.clone(),
            guest_offer: self
                .guest_offer
                .clone()
                .filter(|u| !self.has_account_or_guest(u)),
            pending_certificate: self
                .sign_in
                .as_ref()
                .and_then(|s| match &s.stage {
                    SignInStage::AwaitingTrust(fingerprint) => Some(CertificatePrompt {
                        url: s.url.clone(),
                        fingerprint: fingerprint.clone(),
                    }),
                    SignInStage::InFlight => None,
                })
                .or_else(|| {
                    self.info_trust
                        .as_ref()
                        .filter(|t| !t.confirmed)
                        .map(|t| CertificatePrompt {
                            url: t.url.clone(),
                            fingerprint: t.fingerprint.clone(),
                        })
                }),
            token_storage_note: (!self.keychain)
                .then_some(Message::plain("settings-servers-token-in-file")),
            pending_server_removal: self.pending_removal.clone(),
            server_leaving: self.leaving.as_ref().map(|l| l.url.clone()),
            server_revoke_error: self
                .leaving
                .as_ref()
                .filter(|l| l.revoke_failed)
                .map(|_| Message::plain("settings-servers-error-revoke-failed")),
            sign_in_enabled: !self.busy(),
            config_write_error: self.write_error.clone(),
            pending_close_confirmation: self.pending_close,
            pending_external_change: self.pending_external_doc.is_some(),
            external_config_error: self.external_error.clone(),
            open_config_enabled: self.config_path.is_some(),
            local_data_dir: self.local_data_dir.clone(),
            schedule: self.schedule.view(),
            remap: self.remap_view(),
            web_links: self.web_links_view(),
            sync: self.sync_view(),
            pending_sync_index_deletions: self.sync.pending_deletions(),
            protocol: self.protocol.view(),
            own_tokens: (self.web && !self.viewer.is_guest()).then(|| self.own_tokens.view()),
            own_rules: (self.web && self.own_rules.requested())
                .then(|| self.own_rules.view(self.viewer.is_guest())),
            // Without repeats: natively each administered Server has its own
            // Server category holding `Admin`, scoped by `category_server`.
            sections: {
                let mut all = Vec::new();
                for section in categories.iter().flat_map(|c| &c.sections) {
                    if !all.contains(section) {
                        all.push(*section);
                    }
                }
                all
            },
            category: open.0,
            category_server: open.1,
            categories,
            appearance: self.preferences.appearance_view(&self.applied),
            history: self.preferences.history_view(&self.applied),
            thumbnails: self.preferences.thumbnails_view(&self.applied),
            admin: self.admin.view(),
            folder_wizard: self
                .wizard
                .as_ref()
                .map(|w| w.view(&self.wizard_context(w.server()))),
        }
    }

    /// The categories of this viewer and platform, in list order.
    fn categories(&self) -> Vec<CategoryView> {
        use SettingsCategory as C;
        use SettingsSection as S;
        let guest = self.viewer.is_guest();
        let admin_servers: Vec<String> = if guest {
            Vec::new()
        } else {
            self.admin
                .view()
                .map(|a| a.servers.into_iter().map(|s| s.server).collect())
                .unwrap_or_default()
        };
        let admin = !admin_servers.is_empty();

        let mut general = vec![S::Appearance, S::History];
        if !self.web {
            if self.preferences.has_thumbnails() {
                general.push(S::Thumbnails);
            }
            if self.protocol.view().is_some() {
                general.push(S::Protocol);
            }
        } else {
            // The Guest has no Web links category, but the Remap rules kept in
            // this browser still apply to its Hits: they live in General.
            if guest {
                general.push(S::Remap);
            }
            if self.local_search {
                general.push(S::SearchLocally);
            }
        }

        let mut folders = Vec::new();
        if !self.web {
            folders.extend([S::Databases, S::Schedule]);
        }
        if admin {
            folders.push(S::ServerDatabases);
        }

        let account = if !self.web {
            vec![S::Servers]
        } else {
            vec![S::ApiTokens, S::SavedSearches]
        };

        let entry = |category, server: Option<String>, sections| CategoryView {
            label: Message::plain(category_ids(category, guest).0),
            note: Message::plain(category_ids(category, guest).1),
            category,
            server,
            sections,
        };
        let mut list = Vec::new();
        if guest {
            list.push(entry(C::SignIn, None, vec![S::SignIn]));
        }
        list.push(entry(C::General, None, general));
        if guest {
            list.push(entry(C::WhatYouCanSearch, None, vec![S::OwnRules]));
            return list;
        }
        if !self.web || admin {
            list.push(entry(C::IndexedFolders, None, folders));
        } else {
            list.push(entry(C::WhatYouCanSearch, None, vec![S::OwnRules]));
        }
        list.push(entry(C::WebLinks, None, vec![S::WebLinks, S::Remap]));
        list.push(entry(C::Account, None, account));
        if self.web {
            if admin {
                list.push(entry(C::Server, None, vec![S::Admin]));
            }
        } else {
            for server in admin_servers {
                list.push(entry(C::Server, Some(server), vec![S::Admin]));
            }
        }
        list
    }

    /// The category open: the one asked for if this viewer has it, else the first.
    fn open_category(&self, categories: &[CategoryView]) -> (SettingsCategory, Option<String>) {
        let found = self.wanted_category.as_ref().and_then(|(c, server)| {
            categories
                .iter()
                .find(|x| x.category == *c && (server.is_none() || x.server == *server))
        });
        let open = found.or(categories.first()).expect("a General category");
        (open.category, open.server.clone())
    }

    fn dirty(&self) -> bool {
        self.databases.iter().any(DatabaseDraft::changed)
    }

    /// The applied document with the edits made. Rows whose edited name is
    /// shared with another row are left out: they cannot coexist in a TOML
    /// table, and [`Self::validate`] reports them separately.
    fn edited_document(&self) -> DocumentMut {
        let mut doc = self.applied.clone();
        let kept: Vec<&DatabaseDraft> = self
            .databases
            .iter()
            .filter(|d| d.live() && !self.is_duplicate(d))
            .collect();
        if doc.get("databases").is_none() {
            if kept.is_empty() {
                return doc;
            }
            let mut t = Table::new();
            t.set_implicit(true);
            doc.as_table_mut().insert("databases", Item::Table(t));
        }
        let Some(table) = doc.get_mut("databases").and_then(Item::as_table_like_mut) else {
            return doc;
        };
        // every applied entry comes out, the kept ones go back in row order
        // (a rename or removal is just a different set of keys)
        let mut items: Vec<(DatabaseRowId, Item)> = Vec::new();
        for d in &self.databases {
            if let Some(a) = &d.applied
                && let Some(item) = table.remove(&a.settings.name)
            {
                items.push((d.id, item));
            }
        }
        for d in kept {
            let mut item = match items.iter().position(|(id, _)| *id == d.id) {
                Some(i) => items.swap_remove(i).1,
                None => Item::Table(Table::new()),
            };
            update_database(&mut item, d);
            table.insert(&d.state.name, item);
        }
        doc
    }

    fn is_duplicate(&self, d: &DatabaseDraft) -> bool {
        d.live()
            && self
                .databases
                .iter()
                .any(|o| o.live() && o.id != d.id && o.state.name == d.state.name)
    }

    /// What is wrong with `doc` (from [`Self::edited_document`]).
    fn validate(&self, doc: &DocumentMut) -> Problems {
        let mut problems = Problems {
            databases: self
                .databases
                .iter()
                .map(|d| DbProblems {
                    database: None,
                    transform: None,
                    roots: d
                        .roots
                        .iter()
                        .map(|r| RootProblems {
                            scan: None,
                            published: None,
                            excludes: vec![None; r.state.exclude.len()],
                        })
                        .collect(),
                })
                .collect(),
            form: Vec::new(),
            global: None,
        };
        for (i, d) in self.databases.iter().enumerate() {
            if self.is_duplicate(d) {
                problems.databases[i].database = Some(Message {
                    id: "settings-error-duplicate-database-name",
                    args: vec![("name", MessageArg::Text(d.state.name.clone()))],
                });
            }
        }
        match Config::parse(&doc.to_string()) {
            Ok(_) => {}
            Err(ConfigError::Invalid {
                database,
                root,
                code,
                problem,
            }) => {
                if let Some(i) = self
                    .databases
                    .iter()
                    .position(|d| d.live() && d.state.name == database)
                {
                    self.map_config_problem(&mut problems.databases[i], i, root, code, problem);
                }
            }
            Err(ConfigError::InvalidRemap { code, .. }) => {
                problems.form.push(problem_message(code))
            }
            Err(ConfigError::InvalidGlobalExclusion { pattern, message }) => {
                problems.global = Some(exclusions::invalid(pattern, message));
            }
            Err(ConfigError::Syntax(msg)) => problems.form.push(config_problem(msg)),
        }
        problems
    }

    /// Puts a Config problem on the field it belongs to.
    fn map_config_problem(
        &self,
        slot: &mut DbProblems,
        db_index: usize,
        root: Option<String>,
        code: ConfigProblem,
        problem: String,
    ) {
        let d = &self.databases[db_index];
        let root_index = match (&root, &code) {
            (_, ConfigProblem::EmptyScanPath) => {
                d.roots.iter().position(|r| r.state.scan_path.is_empty())
            }
            (Some(path), _) => d.roots.iter().position(|r| r.state.scan_path == *path),
            (None, _) => None,
        };
        let message = |id: &'static str| Message {
            id,
            args: vec![("problem", MessageArg::Text(problem.clone()))],
        };
        match (code, root_index) {
            (ConfigProblem::DatabaseName, _) => {
                slot.database = Some(message("settings-error-database-name-invalid"));
            }
            (ConfigProblem::Transform, _) => {
                slot.transform = Some(message("settings-error-transform-invalid"));
            }
            (ConfigProblem::NoRoots, _) => slot.database = Some(message("settings-error-no-roots")),
            (ConfigProblem::EmptyScanPath, Some(j)) => {
                slot.roots[j].scan = Some(message("settings-error-scan-path-empty"));
            }
            (ConfigProblem::RelativeScanPath, Some(j)) => {
                slot.roots[j].scan = Some(message("settings-error-scan-path-relative"));
            }
            (ConfigProblem::EmptyPublishedPath, Some(j)) => {
                slot.roots[j].published = Some(message("settings-error-published-path-empty"));
            }
            (ConfigProblem::RelativePublishedPath, Some(j)) => {
                slot.roots[j].published = Some(message("settings-error-published-path-relative"));
            }
            (ConfigProblem::DuplicatePublishedPath { root: j }, _) if j < slot.roots.len() => {
                slot.roots[j].published = Some(message("settings-error-published-path-duplicate"));
            }
            (ConfigProblem::OverlappingRoots { root: j, other }, _)
                if j < slot.roots.len() && other < d.roots.len() =>
            {
                let other = d.roots[other].state.scan_path.clone();
                slot.roots[j].scan = Some(Message {
                    id: "settings-error-roots-overlap",
                    args: vec![
                        ("other", MessageArg::Text(other)),
                        ("problem", MessageArg::Text(problem)),
                    ],
                });
            }
            (ConfigProblem::InvalidExclusion { pattern: glob }, Some(j)) => {
                let k = d.roots[j].state.exclude.iter().position(|g| *g == glob);
                let msg = Message {
                    id: "settings-error-glob-invalid",
                    args: vec![
                        ("glob", MessageArg::Text(glob)),
                        ("problem", MessageArg::Text(problem.clone())),
                    ],
                };
                match k {
                    Some(k) => slot.roots[j].excludes[k] = Some(msg),
                    None => slot.database = Some(msg),
                }
            }
            // a Root that cannot be found: show it on the Database
            _ => slot.database = Some(config_problem(problem)),
        }
    }
}

struct RootProblems {
    scan: Option<Message>,
    published: Option<Message>,
    excludes: Vec<Option<Message>>,
}

struct DbProblems {
    database: Option<Message>,
    transform: Option<Message>,
    roots: Vec<RootProblems>,
}

struct Problems {
    /// One per row of `SettingsWindow::databases`.
    databases: Vec<DbProblems>,
    form: Vec<Message>,
    /// What is wrong with the global exclusion list.
    global: Option<Message>,
}

impl Problems {
    fn any(&self) -> bool {
        !self.form.is_empty()
            || self.global.is_some()
            || self.databases.iter().any(|d| {
                d.database.is_some()
                    || d.transform.is_some()
                    || d.roots.iter().any(|r| {
                        r.scan.is_some()
                            || r.published.is_some()
                            || r.excludes.iter().any(Option::is_some)
                    })
            })
    }
}

fn update_failure_message(f: &UpdateFailure) -> Message {
    match f {
        UpdateFailure::Locked => Message::plain("settings-databases-update-locked"),
        UpdateFailure::Cancelled => Message::plain("settings-databases-update-cancelled"),
        UpdateFailure::Failed { problem } => Message {
            id: "settings-databases-update-failed",
            args: vec![("problem", MessageArg::Text(problem.clone()))],
        },
    }
}

/// A problem the core Config module reported, carried verbatim.
fn config_problem(problem: String) -> Message {
    Message {
        id: "settings-error-config-invalid",
        args: vec![("problem", MessageArg::Text(problem))],
    }
}

/// The Databases of `doc` as the Settings window edits them.
fn read_databases(doc: &DocumentMut) -> Vec<DbState> {
    let Some(table) = doc.get("databases").and_then(Item::as_table_like) else {
        return Vec::new();
    };
    table
        .iter()
        .map(|(name, item)| {
            let entry = item.as_table_like();
            let flag = |key: &str, default: bool| {
                entry
                    .and_then(|e| e.get(key))
                    .and_then(Item::as_bool)
                    .unwrap_or(default)
            };
            let value = entry
                .and_then(|e| e.get("transform"))
                .and_then(Item::as_str)
                .unwrap_or("none");
            let transform = TransformPreset::from_config_value(value);
            let transform_id = match transform {
                TransformPreset::Custom => value.to_string(),
                _ => String::new(),
            };
            DbState {
                settings: DbSettings {
                    name: name.to_string(),
                    one_filesystem: flag("one_filesystem", true),
                    transform,
                    transform_id,
                },
                roots: entry.map(read_roots).unwrap_or_default(),
            }
        })
        .collect()
}

fn read_roots(entry: &dyn TableLike) -> Vec<RootState> {
    let Some(item) = entry.get("roots") else {
        return Vec::new();
    };
    let tables: Vec<&dyn TableLike> = if let Some(a) = item.as_array_of_tables() {
        a.iter().map(|t| t as &dyn TableLike).collect()
    } else if let Some(a) = item.as_array() {
        a.iter()
            .filter_map(|v| v.as_inline_table().map(|t| t as &dyn TableLike))
            .collect()
    } else {
        Vec::new()
    };
    tables
        .into_iter()
        .map(|t| {
            let text = |key: &str| t.get(key).and_then(Item::as_str).map(str::to_string);
            let scan_path = text("scan_path").unwrap_or_default();
            let published = text("published_path");
            RootState {
                published_edited: published.is_some(),
                published_path: published.unwrap_or_else(|| canonical_published_path(&scan_path)),
                scan_path,
                global_exclude: t
                    .get("global_exclude")
                    .and_then(Item::as_bool)
                    .unwrap_or(true),
                exclude: exclusions::string_array(t.get("exclude")),
            }
        })
        .collect()
}

/// Writes what the user changed in `d` into its entry, leaving the rest
/// (comments, unknown keys, untouched Roots) as it was.
fn update_database(item: &mut Item, d: &DatabaseDraft) {
    let Some(entry) = item.as_table_like_mut() else {
        return;
    };
    let prev = d.applied.as_ref();
    if prev.is_none_or(|p| p.settings.one_filesystem) != d.state.one_filesystem {
        set_value(entry, "one_filesystem", Value::from(d.state.one_filesystem));
    }
    let prev_transform = prev.and_then(|p| p.settings.transform_value());
    if prev_transform != d.state.transform_value() {
        match d.state.transform_value() {
            Some(v) => set_value(entry, "transform", Value::from(v)),
            None => {
                entry.remove("transform");
            }
        }
    }
    let prev_roots = prev.map(|p| p.roots.as_slice()).unwrap_or_default();
    if !d.roots.iter().map(|r| &r.state).eq(prev_roots.iter()) {
        write_roots(entry, prev_roots, &d.roots);
    }
}

/// Sets `key` to `value`, keeping the comment of an existing value.
pub(super) fn set_value(entry: &mut dyn TableLike, key: &str, mut value: Value) {
    if let Some(old) = entry.get(key).and_then(Item::as_value) {
        *value.decor_mut() = old.decor().clone();
    }
    entry.insert(key, Item::Value(value));
}

fn write_roots(entry: &mut dyn TableLike, applied: &[RootState], drafts: &[RootDraft]) {
    if drafts.is_empty() {
        entry.remove("roots");
        return;
    }
    let prev_of = |r: &RootDraft| r.applied_index.and_then(|i| applied.get(i));
    if let Some(array) = entry.get("roots").and_then(Item::as_array) {
        // `roots = [{ ... }]`: stay inline
        let existing: Vec<toml_edit::InlineTable> = array
            .iter()
            .filter_map(|v| v.as_inline_table().cloned())
            .collect();
        let mut out = Array::new();
        for r in drafts {
            let mut table = r
                .applied_index
                .and_then(|i| existing.get(i))
                .cloned()
                .unwrap_or_default();
            write_root(&mut table, prev_of(r), &r.state);
            out.push(table);
        }
        set_value(entry, "roots", Value::Array(out));
        return;
    }
    let existing: Vec<Table> = entry
        .get("roots")
        .and_then(Item::as_array_of_tables)
        .map(|a| a.iter().cloned().collect())
        .unwrap_or_default();
    let mut out = ArrayOfTables::new();
    for r in drafts {
        let mut table = r
            .applied_index
            .and_then(|i| existing.get(i))
            .cloned()
            .unwrap_or_default();
        write_root(&mut table, prev_of(r), &r.state);
        out.push(table);
    }
    entry.insert("roots", Item::ArrayOfTables(out));
}

fn write_root(table: &mut dyn TableLike, prev: Option<&RootState>, state: &RootState) {
    let stale = |key: &str, changed: bool| changed || !table.contains_key(key);
    let scan = stale(
        "scan_path",
        prev.is_none_or(|p| p.scan_path != state.scan_path),
    );
    let published = stale(
        "published_path",
        prev.is_none_or(|p| p.published_path != state.published_path),
    );
    let exclude = if state.exclude.is_empty() {
        prev.is_some_and(|p| !p.exclude.is_empty())
    } else {
        stale("exclude", prev.is_none_or(|p| p.exclude != state.exclude))
    };
    if scan {
        set_value(table, "scan_path", Value::from(state.scan_path.as_str()));
    }
    if !state.published_edited {
        table.remove("published_path");
    } else if published {
        set_value(
            table,
            "published_path",
            Value::from(state.published_path.as_str()),
        );
    }
    if prev.is_none_or(|p| p.global_exclude) != state.global_exclude {
        if state.global_exclude {
            table.remove("global_exclude");
        } else {
            set_value(table, "global_exclude", Value::from(false));
        }
    }
    if state.exclude.is_empty() {
        if exclude {
            table.remove("exclude");
        }
    } else if exclude {
        let array: Array = state.exclude.iter().map(String::as_str).collect();
        set_value(table, "exclude", Value::Array(array));
    }
}

/// Marks a Server signed out: the entry stays, its token id goes.
fn clear_token(doc: &mut DocumentMut, url: &str) {
    if let Some(entry) = doc
        .get_mut("servers")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.get_mut(url))
        .and_then(Item::as_table_like_mut)
    {
        entry.remove("token_id");
    }
}

fn remove_server(doc: &mut DocumentMut, url: &str) {
    let Some(servers) = doc.get_mut("servers").and_then(Item::as_table_like_mut) else {
        return;
    };
    servers.remove(url);
    if servers.is_empty() {
        doc.remove("servers");
    }
}

/// The Servers in `doc`'s `[servers]` table; none when that table is bad.
fn parse_servers(doc: &DocumentMut) -> (Vec<ServerDef>, Vec<(String, usize, RemapProblem)>) {
    let (servers, errors) = Config::parse_servers_lenient(&doc.to_string()).unwrap_or_default();
    let problems = errors
        .into_iter()
        .filter_map(|e| match e {
            ConfigError::InvalidRemap {
                server,
                index,
                code,
            } => Some((server, index, code)),
            _ => None,
        })
        .collect();
    (servers, problems)
}

fn certificate_changed_message() -> Message {
    Message::plain("settings-servers-error-certificate-changed")
}

fn sign_in_failure_message(reason: SignInFailure) -> Message {
    match reason {
        SignInFailure::InvalidCredentials => {
            Message::plain("settings-servers-error-invalid-credentials")
        }
        SignInFailure::TooManyAttempts { retry_after } => Message {
            id: "settings-servers-error-too-many-attempts",
            args: vec![("retry_after", MessageArg::Number(retry_after))],
        },
        SignInFailure::Unreachable => Message::plain("settings-servers-error-unreachable"),
        SignInFailure::ServerError => Message::plain("settings-servers-error-server"),
        SignInFailure::Cancelled => Message::plain("settings-servers-error-sso-cancelled"),
        SignInFailure::TimedOut => Message::plain("settings-servers-error-sso-timed-out"),
        SignInFailure::SsoUnavailable => Message::plain("settings-servers-error-sso-unavailable"),
        SignInFailure::SsoRefused => Message::plain("settings-servers-error-sso-refused"),
        SignInFailure::GuestAccessOff => Message::plain("settings-servers-error-guest-access-off"),
    }
}

/// A category's message ids, `(name, note)`: `settings-category-{stem}` and
/// `settings-category-{note stem}-note`.
fn category_ids(category: SettingsCategory, guest: bool) -> (&'static str, &'static str) {
    macro_rules! ids {
        ($stem:literal) => {
            ids!($stem, $stem)
        };
        ($stem:literal, $note:literal) => {
            (
                concat!("settings-category-", $stem),
                concat!("settings-category-", $note, "-note"),
            )
        };
    }
    match category {
        SettingsCategory::General if guest => ids!("general", "general-guest"),
        SettingsCategory::General => ids!("general"),
        SettingsCategory::IndexedFolders => ids!("indexed-folders"),
        SettingsCategory::WebLinks => ids!("web-links"),
        SettingsCategory::Account => ids!("account"),
        SettingsCategory::Server => ids!("server"),
        SettingsCategory::WhatYouCanSearch if guest => ids!("what-guests-see"),
        SettingsCategory::WhatYouCanSearch => ids!("what-you-can-search"),
        SettingsCategory::SignIn => ids!("sign-in"),
    }
}
