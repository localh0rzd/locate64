//! The settings model: all Settings-window behaviour, free of I/O and UI.
//!
//! Same shape as the search-window model: the host feeds it
//! [`SettingsWindowEvent`]s, reads the [`ViewState`] and drains [`SettingsWindowCommand`]s.
//! Edits go to a format-preserving TOML document so that comments, key order
//! and unknown keys survive; validation is the core [`Config`] module's.

mod access;
mod admin;
mod closing;
mod config_patch;
mod credentials;
mod exclusions;
mod field_commit;
mod managed;
mod own_rules;
mod own_tokens;
mod preferences;
mod protocol;
mod remap;
mod save_marks;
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
use crate::window_state::WindowState;
use crate::{
    Config, ConfigError, ConfigProblem, Fingerprint, RemapProblem, ServerDef, TokenStorage,
    TransformPreset,
};
pub use access::{
    AccessAction, AccessEffect, AccessPermission, AccessRuleForm, AccessRuleView, AccessView,
    DatabasePreview, ListedRule, PickerEntry, PickerView, PreviewAccess, PreviewAllow, PreviewNode,
    PreviewNodeKind, PreviewView, RuleSpec,
};
pub use admin::{
    AccessPrincipal, AdminAction, AdminCall, AdminFailure, AdminOutcome, AdminServerView,
    AdminUserView, AdminView, GuestAccessAction, GuestAccessView, ListedUser, NewUserForm,
    PasswordResetForm, PublicUrlAction, PublicUrlView,
};
use admin::{AdminSection, problem};
use closing::Closing;
pub use closing::{CloseAnswer, CloseQuestionView, FooterButton, FooterView};
use config_patch::ConfigPatch;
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
use save_marks::Marks;
pub use save_marks::{SaveMark, SavedKey};
use schedule::ScheduleSection;
pub use schedule::{
    EVERY_HOURS_CHOICES, ScheduleFailure, ScheduleParseError, ScheduleRequest, ScheduleSetting,
    ScheduleState, ScheduleStatus, ScheduleView, parse_daily, parse_every,
};
pub use server_databases::{
    ServerDatabase, ServerDatabaseAction, ServerDatabaseForm, ServerDatabaseSpec,
    ServerDatabaseStatus, ServerDatabaseView, ServerDatabasesView, ServerFieldProblem,
    ServerGlobalExclusions, ServerGlobalExclusionsView, ServerPathProblem, ServerRemapSuggestion,
    ServerRootSpec, ServerUpdateOutcome, ServerUpdateRecord, ServerUpdateRecordView,
    ServerUpdateState, ServerUpdateTrigger,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::SystemTime;
use sync_options::SyncSection;
pub use sync_options::{
    SyncDatabaseInfo, SyncDatabaseView, SyncIndexRemoval, SyncOption, SyncServerView,
};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};
use web_links::{WebLinkChange, WebLinksSection};
pub use web_links::{
    WebLinkField, WebLinkFieldError, WebLinkListView, WebLinkMatch, WebLinkProblem,
    WebLinkRemovalView, WebLinkRowView, WebLinkScope, WebLinkTestView, WebLinkText,
    WebLinksFailure, WebLinksServerView, WebLinksView,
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
    /// "Opening files": Web links and Remap rules ("Paths on this computer").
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
/// that sends it to the Server, and so must a User form the Admin is typing in,
/// which the view gives back to the input it came from. It exposes the value,
/// so nothing else should enable the feature or serialize a `Secret` into a
/// log or a view.
#[derive(Clone, Default, PartialEq, Eq)]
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
    /// The Server takes a user name and password (`sign_in_methods` holds
    /// "password"; a Server that does not say, does).
    pub password: bool,
    /// The Server has SSO sign-in (`sign_in_methods` holds "oidc").
    pub sso: bool,
}

impl ServerInfo {
    /// What a Server says that allows a password sign-in and nothing else.
    pub fn password_only(guest_access: bool) -> Self {
        ServerInfo {
            guest_access,
            password: true,
            sso: false,
        }
    }
}

/// Where the Add Server dialog is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum AddServerStep {
    /// Step one: the URL and Connect.
    Url,
    /// The Server is being asked what it offers (or the user is asked to
    /// trust its certificate first).
    Connecting,
    /// Step two: exactly what the Server offers.
    Offers,
    /// Step two: the Server could not be reached (`reason`).
    Unreachable,
}

/// The Add Server dialog, as the UI shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AddServerView {
    /// The dialog is up.
    pub open: bool,
    pub step: AddServerStep,
    /// What the URL field holds (step one).
    pub url_text: String,
    /// The Server steps two and "connecting" are about, normalised.
    pub url: String,
    /// Step two offers the password form.
    pub password: bool,
    /// Step two offers "Sign in with SSO".
    pub sso: bool,
    /// Step two offers "Continue as guest".
    pub guest: bool,
    /// Why the Server cannot be reached (step `Unreachable`).
    pub reason: Option<Message>,
}

/// What a Server's `server-info` offered the Add Server dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AddServerOffers {
    password: bool,
    sso: bool,
    guest: bool,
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

/// Opaque identity of a Database row, stable across edits and saves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct DatabaseRowId(u32);

/// Opaque identity of a Root row, stable across edits and saves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct RootRowId(u32);

impl RootRowId {
    /// The id of a Root that belongs to no row (the file's own Roots, set
    /// against the edited ones): counted down from the top, where the ids of
    /// rows never come.
    fn unshown(i: usize) -> Self {
        RootRowId(u32::MAX - i as u32)
    }
}

/// A text field the user can edit.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    /// The History limit of the General page. It is typed in with
    /// `HistoryLimitEdited`; only its conflict mark and the answers to it
    /// (`FieldFileValueUsed`, `FieldMineKept`) go by this id.
    HistoryLimit,
    /// The thumbnail size limit for network mounts, as [`Self::HistoryLimit`].
    NetworkLimit,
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

pub use crate::error_list::PathError;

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
    /// The version of the Index found when the Update had ended
    /// (`Index::version`): an opaque number that says whether two are of the
    /// same Update, not which is later. `None` if no Index could be read.
    // Not serialised: it is a random u64, which a JavaScript number cannot
    // hold, and the web has no local Databases to compare it for.
    #[cfg_attr(feature = "json", serde(default, skip_serializing))]
    pub index_version: Option<u64>,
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
    /// A text field was typed in: it now reads `value`. Nothing is saved
    /// until [`SettingsWindowEvent::FieldCommitted`]; what is typed stays in
    /// the field, also when it is not valid.
    FieldEdited {
        /// The field.
        field: FieldId,
        /// Its new value.
        value: String,
    },
    /// The user is done with a text field: it lost the focus, or Return was
    /// pressed. The text is taken and, when valid and different from what the
    /// config has, written: one `WriteConfig` per commit. A field the file
    /// changed meanwhile (`FieldConflictView`) is not taken: the user decides.
    /// Also the retry after a failed write, even though the text did not change.
    FieldCommitted {
        /// The field.
        field: FieldId,
    },
    /// "Use the file's value" on a field in conflict: the typed text goes.
    FieldFileValueUsed {
        /// The field.
        field: FieldId,
    },
    /// "Keep mine" on a field in conflict: the typed text is committed.
    FieldMineKept {
        /// The field.
        field: FieldId,
    },
    /// Add a Database (named after a free default, without Roots).
    AddDatabase,
    /// The user asked to remove a Database (asks what to do with its Index file).
    RemoveDatabaseRequested {
        /// The Database row.
        database: DatabaseRowId,
    },
    /// The user confirmed the pending removal. The Database is removed from the
    /// config at once; its Index file is deleted after the config was written,
    /// if `delete_index`.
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
    /// The user typed in a Root's "add exclusion" field. The text is pending
    /// until it is added.
    ExcludeTextEdited {
        /// The Root row.
        root: RootRowId,
        /// The text of the add field now.
        text: String,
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
    /// The schedule's time or hour field was typed in. Nothing is set until
    /// it is committed.
    ScheduleTextEdited {
        /// The mode chosen and the field's text.
        request: ScheduleRequest,
    },
    /// The schedule's mode was chosen. It sets nothing yet, but is pending
    /// until it is committed: the field holds the text if it fits the mode,
    /// else one that does (`ScheduleView::typed`).
    ScheduleModeChosen {
        /// The mode chosen and the field's text.
        request: ScheduleRequest,
    },
    /// The schedule's text was committed (Return or focus lost), or (`Off`)
    /// "Remove the timer" was chosen. A commit acts only on text typed since
    /// it was last sent (see `ScheduleView`). Schedules are not part of the
    /// config document.
    ScheduleSetRequested {
        /// The mode chosen and the field's text.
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
    /// A field of the Remap rule at `index` was typed into, with both its
    /// texts. Nothing is written (a half-typed target must not be); the edit
    /// is pending until `RemapRuleEdited` commits it.
    RemapRuleTyped {
        /// The Server's base URL.
        server: String,
        /// The rule's position.
        index: usize,
        /// The Published-path prefix typed so far.
        from: String,
        /// The target typed so far.
        to: String,
    },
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
    /// A list's add form was confirmed: the row is added at the end and, when
    /// valid, the list stored. This and the other events of a list up to
    /// `WebLinkRemoveCancelled` are ignored for a list the viewer may not edit
    /// (the Admin's, for a User) and until the lists loaded.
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
    /// A list's add form was typed into: it is pending while it holds text.
    WebLinkNewTyped {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The prefix as typed.
        prefix: String,
        /// The URL as typed.
        url: String,
    },
    /// A row was typed into: it is pending, nothing is sent.
    WebLinkTyped {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The row (`WebLinkRowView::id`).
        id: u64,
        /// The prefix as typed.
        prefix: String,
        /// The URL as typed.
        url: String,
    },
    /// The row's edit was committed (Return or the focus leaving): the list
    /// is stored, after the store already on its way. A row with a problem
    /// stays, marked (`WebLinkRowView`), and its text is not sent.
    WebLinkEdited {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The row (`WebLinkRowView::id`).
        id: u64,
        /// The prefix as typed.
        prefix: String,
        /// The URL as typed.
        url: String,
    },
    /// The Remove button of a row: the user is asked
    /// (`WebLinkListView::removal`).
    WebLinkRemoved {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
        /// The row (`WebLinkRowView::id`).
        id: u64,
    },
    /// The removal was confirmed: the list is stored without the row.
    WebLinkRemoveConfirmed {
        /// The Server's base URL.
        server: String,
        /// The list.
        scope: WebLinkScope,
    },
    /// The removal was cancelled.
    WebLinkRemoveCancelled {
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
    /// The page loaded on `/settings` with this fragment (the address's hash,
    /// the whole of it): the dialog opens on its `cat` category, or the first
    /// when there is none or this viewer does not have it. Other keys are
    /// for the search window and ignored.
    WindowStateRestored {
        /// The fragment, without the `#`.
        state: String,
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
    /// Native: the "add a per-mount limit" fields were typed in. Nothing is
    /// written until they are committed.
    ThumbnailMountLimitEdited {
        /// The mount's path.
        mount: String,
        /// The limit in MB, as typed.
        limit: String,
    },
    /// Native: those fields were committed (Return, or focus left both):
    /// adds or changes the mount's limit. Nothing while either is empty.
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
    /// Admin: the "Add User" form changed (on every change), or was closed
    /// (`None`). What it holds is pending until it is submitted or dropped.
    AdminUserFormEdited {
        /// The Server's base URL.
        server: String,
        /// What it holds.
        form: Option<NewUserForm>,
    },
    /// Admin: the "Reset password" form of a User was opened or changed, or
    /// was closed (`None`).
    AdminPasswordFormEdited {
        /// The Server's base URL.
        server: String,
        /// What it holds.
        form: Option<PasswordResetForm>,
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
    /// Admin: the dialog that shows a User's tokens and sessions was closed.
    AdminCredentialsClosed {
        /// The Server's base URL.
        server: String,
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
    /// Admin: the Public URL field was typed in. Nothing is sent until it is
    /// committed.
    AdminPublicUrlEdited {
        /// The Server's base URL.
        server: String,
        /// The field's text.
        url: String,
    },
    /// Admin: the Public URL field was committed (Return or focus lost).
    /// Emits `AdminRequest { PublicUrl(Set) }` for text typed since it was
    /// last sent that differs from what the Server holds; empty clears it.
    /// Nothing while it is locked.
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
    /// The editor of a Server Database's suggested Remap rules changed (on
    /// every change): what it holds, or `None` to drop it (cancelled). Rules
    /// that are the stored ones are dropped too.
    ServerRemapSuggestionsEdited {
        /// The Server's base URL.
        server: String,
        /// The Database.
        database: String,
        /// All the rules.
        rules: Option<Vec<ServerRemapSuggestion>>,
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
    /// The user submitted the Add Server dialog.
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
    /// sign-in and after a reload that brings a signed-in Server). Emits
    /// `FetchSyncDatabases`. Ignored for a Server without an API token
    /// (a guest Server has no User) and for unknown ones.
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
    /// A sync toggle was switched. Writes the config at once, except that
    /// turning "keep" off changes nothing yet: it asks (`SyncIndexRemoval`).
    /// The two options only apply to a kept Synced index.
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
    /// The user confirmed that a Synced index is not to be kept: the config is
    /// written and, with `delete_index`, `DeleteSyncedIndex` follows.
    SyncIndexRemovalConfirmed {
        /// The Server's base URL, as in the question.
        server: String,
        /// The Database's name, as in the question.
        database: String,
        /// Whether to also delete what was synced to this computer.
        delete_index: bool,
    },
    /// The host's answer to `DeleteSyncedIndex` when the deletion failed (it
    /// sends nothing when it worked). The Server's section says so.
    SyncIndexDeletionFailed {
        /// The Server's base URL, as in the command.
        server: String,
        /// The Database's name, as in the command.
        database: String,
    },
    /// The user backed out: the Synced index stays kept.
    SyncIndexRemovalCancelled {
        /// The Server's base URL, as in the question.
        server: String,
        /// The Database's name, as in the question.
        database: String,
    },
    /// Connect: the model asks the Server what it offers
    /// (`LookUpServerInfo`). Nothing happens while a lookup is under way.
    ServerInfoRequested {
        /// The Server's base URL, as typed.
        url: String,
    },
    /// "Add Server\u{2026}" (`url` is `None`: step one) or "Sign in" on a guest
    /// Server row (`url` is its URL: step two, the offers are asked at once).
    /// Whatever an earlier opening left is gone.
    AddServerOpened {
        /// The Server to sign in to, when the dialog opens at step two.
        url: Option<String>,
    },
    /// The Add Server dialog was closed (Esc, Cancel, the title bar): an
    /// answer still to come is ignored, an SSO sign-in under way is
    /// cancelled.
    AddServerClosed,
    /// "Back" on step two (or Cancel while connecting): to step one with
    /// the URL as it was typed; an answer still to come is ignored.
    AddServerBack,
    /// The Add Server dialog's URL text was edited (every change, not only a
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
    /// The host could not write the config file. A failed edit is taken back
    /// as an unsaved edit that the next commit tries again; after a failed
    /// Server change the model keeps its state and the next commit retries
    /// the write.
    ConfigWriteFailed {
        /// The `id` of the `WriteConfig` command.
        id: u64,
    },
    /// Esc, the title bar's × (on the web also the backdrop): closes the
    /// window when nothing is pending, and asks the close question otherwise.
    CloseRequested,
    /// The footer's button: with something pending it commits every pending
    /// field, submits every open form with content (empty ones are closed),
    /// waits for the answers and closes; if anything is invalid, refused or
    /// fails the window stays. With nothing pending it closes.
    FooterPressed,
    /// The answer to the close question.
    CloseQuestionAnswered {
        /// What the user chose.
        answer: CloseAnswer,
    },
    /// The inline Database form changed (on every change), or was closed
    /// (`None`).
    ServerDatabaseFormEdited {
        /// The Server's base URL.
        server: String,
        /// What it holds.
        form: Option<ServerDatabaseForm>,
    },
    /// The inline Access rule form changed (on every change), or was closed
    /// (`None`).
    AccessRuleFormEdited {
        /// The Server's base URL.
        server: String,
        /// What it holds.
        form: Option<AccessRuleForm>,
    },
    /// The config file changed on disk (the host watches it); `text` is its
    /// new content. The host may also report the model's own writes (any of
    /// the recent ones, in any order: they change nothing). The values shown
    /// follow the file, except text being edited in a field the file changed
    /// too, which is put in conflict.
    ConfigReloaded {
        /// The file's new content.
        text: String,
    },
    /// The watcher read the file and found `text`, the content it already
    /// knew (so it reports no change). When that is what the window wrote
    /// last and no write is in flight, the older texts of ours are history:
    /// a hand edit may bring one back. When it is something else than the
    /// window thinks the file has, the file is that, even if it is one of
    /// the window's older texts: it is taken as a change.
    ConfigObserved {
        /// What the file holds.
        text: String,
    },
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
    /// The host did not write the config file: it no longer held the `base`
    /// text of the `WriteConfig` (someone else changed it since the command
    /// was planned), and `current` is what it holds now. The window takes that
    /// as an outside change, puts its own unsaved and unconfirmed changes on
    /// top of it and writes again, a few times at most.
    ConfigWriteRefused {
        /// The `id` of the `WriteConfig` command.
        id: u64,
        /// The file's text now.
        current: String,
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
        /// The id of the token that could not be stored: a failure of an older sign-in
        /// must not undo the entry of a newer one.
        token_id: i64,
    },
}

/// A side effect the host should perform.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum SettingsWindowCommand {
    /// Write the config file (atomically) with this document, but only if the
    /// file still holds `base`, the text this document was planned on. If it
    /// holds anything else, write nothing and answer `ConfigWriteRefused` with
    /// its text. A file that does not exist counts as the empty text (so the
    /// first write of a config has the base `""`).
    WriteConfig {
        /// Identifies the write in `ConfigWritten`, `ConfigWriteFailed` and
        /// `ConfigWriteRefused`.
        id: u64,
        /// The whole TOML document.
        text: String,
        /// What the file held when `text` was planned: the file's text as the
        /// window last knew it, or the text of the write before this one.
        base: String,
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
    /// The user left the dialog while a `SignIn` or `ConnectAsGuest` to this
    /// Server was out. Answer nothing for it (the model has moved on), and
    /// when the Server did issue an API token for it, discard that token.
    /// A newer `SignIn` or `ConnectAsGuest` to the same Server takes the
    /// older one's place the same way.
    CancelSignIn {
        /// The Server's base URL.
        url: String,
    },
    /// An API token the model has no use for (a sign-in answered after it was
    /// given up): revoke it, authenticating with it. No answer is expected.
    DiscardToken {
        /// The Server's base URL.
        url: String,
        /// The token's id.
        token_id: i64,
        /// The token's value.
        token: Secret,
        /// The certificate the Server is trusted with, if it is pinned.
        pin: Option<Fingerprint>,
    },
    /// Store the API token (in the OS keychain or the `0600` token file).
    StoreSecret {
        /// The Server's base URL (the entry's key).
        url: String,
        /// The id of the token: when it cannot be stored, the host revokes exactly this one
        /// (with `secret`) and answers `SecretStoreFailed` with the same id.
        token_id: i64,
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
    /// The file's value, while the glob is being edited and the file changed
    /// it too: offer `FieldFileValueUsed` and `FieldMineKept`.
    pub conflict: Option<String>,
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
    /// The file's Scan path, while the one being edited is in conflict with it.
    pub scan_path_conflict: Option<String>,
    /// The file's Published path (empty: it follows the Scan path), while the
    /// one being edited is in conflict with it.
    pub published_path_conflict: Option<String>,
    /// The exclusion globs in order.
    pub exclude: Vec<ExcludeView>,
    /// What the "add exclusion" field holds.
    pub add_text: String,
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
    /// The name the config file holds it under, which its files are named by;
    /// `None` for a Database that is not written yet.
    // Not serialised: only a host that reads the files itself looks them up by
    // it, and the web shows `name`.
    #[cfg_attr(feature = "json", serde(skip))]
    pub applied_name: Option<String>,
    /// The file's name, while the one being edited is in conflict with it.
    pub name_conflict: Option<String>,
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
    /// The file's custom Transform ID, while the one being edited is in
    /// conflict with it.
    pub transform_custom_id_conflict: Option<String>,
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
    /// The "Saved" and "Saving" marks by [`SavedKey::id`]; see
    /// [`SavedKey`] for how to look one up.
    pub marks: BTreeMap<String, SaveMark>,
    /// The footer: Close or Save.
    pub footer: FooterView,
    /// The close question, while it awaits its answer.
    pub close_question: Option<CloseQuestionView>,
    /// Databases in config-file order.
    pub databases: Vec<DatabaseView>,
    /// Problems with the document as a whole.
    pub form_errors: Vec<Message>,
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
    /// The Add Server dialog offers "Continue as guest" for this Server URL
    /// (its `server-info` said `guest_access`).
    pub guest_offer: Option<String>,
    /// A failure about a Server that the open dialog is not about (a token
    /// that could not be stored after the dialog moved on): the Servers
    /// section shows it.
    pub servers_error: Option<Message>,
    /// The Add Server dialog.
    pub add_server: AddServerView,
    /// A certificate awaits the user's confirmation before it is pinned.
    pub pending_certificate: Option<CertificatePrompt>,
    /// Shown on the Add Server dialog when there is no keychain, so tokens go
    /// to a file.
    pub token_storage_note: Option<Message>,
    /// The Server whose removal awaits confirmation.
    pub pending_server_removal: Option<String>,
    /// The Server being signed out of or removed, waiting for its revoke.
    pub server_leaving: Option<String>,
    /// Why that revoke failed; offer "proceed anyway".
    pub server_revoke_error: Option<Message>,
    /// Whether the Add Server dialog can be submitted now.
    pub sign_in_enabled: bool,
    /// Why the last config write failed.
    pub config_write_error: Option<Message>,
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
    /// The Synced indexes whose "keep" was turned off and that await the
    /// user's answer, oldest first. They are kept until then.
    pub pending_sync_index_removals: Vec<SyncIndexRemoval>,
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
    /// The Settings part of the Window state: `cat=<category>` while the
    /// dialog is open, empty while it is closed (or was never opened).
    pub window_state: String,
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

    /// The Published path was typed; emptying the field goes back to
    /// following the Scan path.
    fn set_published_text(&mut self, value: String) {
        self.published_edited = !value.is_empty();
        self.published_path = if value.is_empty() {
            canonical_published_path(&self.scan_path)
        } else {
            value
        };
    }

    /// What the Published field holds in the config: `None` while it follows
    /// the Scan path.
    fn published_in_config(&self) -> Option<&str> {
        self.published_edited
            .then_some(self.published_path.as_str())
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

/// A Database as in the last written document.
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
    /// For each glob of `state.exclude`, its index in the applied Root's list
    /// (`None`: not written yet), so that a refused glob goes back to the
    /// glob it replaced however the list was changed around it.
    exclude_at: Vec<Option<usize>>,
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

/// A Database as a text of ours has it.
#[derive(Clone, PartialEq, Eq)]
struct OurState {
    row: DatabaseRowId,
    state: DbState,
    /// The row of each Root of `state`, in order.
    roots: Vec<Option<RootRowId>>,
}

/// The Databases of a text the file may hold by our doing.
#[derive(Clone)]
struct OurText {
    /// The write that gave the file this text, or was planned on it.
    write: u64,
    databases: Vec<OurState>,
}

impl RootDraft {
    /// Takes the Root at `index` of `base` as the one written for this draft.
    fn line_up(&mut self, index: Option<usize>, base: Option<&DbState>) {
        self.applied_index = index;
        self.exclude_at = match index.and_then(|i| base?.roots.get(i)) {
            Some(b) => align_globs(&b.exclude, &self.state.exclude),
            None => vec![None; self.state.exclude.len()],
        };
    }

    /// A Root as the config has it.
    fn written(id: RootRowId, index: usize, state: RootState) -> RootDraft {
        RootDraft {
            id,
            applied_index: Some(index),
            exclude_at: (0..state.exclude.len()).map(Some).collect(),
            state,
        }
    }

    /// A Root that is not written yet.
    fn added(id: RootRowId, state: RootState) -> RootDraft {
        RootDraft {
            id,
            applied_index: None,
            exclude_at: vec![None; state.exclude.len()],
            state,
        }
    }

    /// Keeps `exclude_at` as long as the list (globs added at the end).
    fn globs_appended(&mut self) {
        self.exclude_at.resize(self.state.exclude.len(), None);
    }

    fn remove_exclude(&mut self, index: usize) {
        if index < self.state.exclude.len() {
            self.state.exclude.remove(index);
        }
        if index < self.exclude_at.len() {
            self.exclude_at.remove(index);
        }
    }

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

/// How many of the latest writes' documents are remembered, to tell the file
/// watcher's report of them from an outside change.
const ECHOES_KEPT: usize = 8;

/// How many writes in a row the host may refuse (the file keeps changing
/// under the window) before the window stops writing again by itself and shows
/// the error; the next change the user commits tries again.
const MAX_REFUSED_WRITES_IN_A_ROW: u32 = 4;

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
    /// See `ViewState::servers_error`.
    servers_error: Option<Message>,
    /// The Server `servers_error` names: only a sign-in to it takes the message back.
    servers_error_url: Option<String>,
    /// The certificates sign-ins were sent with that the user gave up, by Server: a token such
    /// a sign-in minted late is revoked with the same pin.
    given_up_pins: BTreeMap<String, Fingerprint>,
    url_error: Option<Message>,
    /// The URL a `server-info` lookup is under way for.
    info_lookup: Option<String>,
    /// The Add Server dialog is up.
    add_open: bool,
    /// What the dialog's URL field holds.
    add_text: String,
    /// The Server the dialog's second step is about.
    add_url: Option<String>,
    /// What that Server offers, once it said.
    add_offers: Option<AddServerOffers>,
    /// Why that Server cannot be reached.
    add_unreachable: Option<Message>,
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
    /// Closing is under way (see `closing`).
    closing: Option<Closing>,
    /// The close question awaits its answer.
    close_question: Option<CloseQuestionView>,
    /// The close question lists commits still queued: Discard drops them.
    asked_queued: bool,
    next_write_id: u64,
    /// Oldest first, the Databases of the newest text a confirmed write left
    /// and of those the writes not answered yet were planned on and made.
    /// When the file turns out to hold something else, only those of writes
    /// planned on that are left. Empty once none is in flight.
    our_unconfirmed_texts: Vec<OurText>,
    /// Writes with a lower id were issued before, or by, the last reported
    /// change.
    first_write_since_reload: u64,
    /// What the file held when the host last said, by any of its answers or
    /// reports. `disk` is what the next write is planned on and may be older.
    told: String,
    write_error: Option<Message>,
    /// What the file holds once the writes in flight have landed: the text
    /// last read from it, or the text of the newest write. The base of the
    /// next write.
    disk: String,
    /// Writes in a row that the host refused because the file had changed.
    refused_in_a_row: u32,
    /// What writes that ended without landing changed outside the Databases
    /// (a failed one, one given up on): it goes on top of the next text the
    /// file is loaded from, until a write lands. The next write made carries
    /// in its own changes what it still has of it and `told` lacks.
    unsaved: ConfigPatch,
    /// Index files of Databases whose removal landed, to delete once no write
    /// is in flight and no Database has the name.
    landed_deletions: BTreeSet<String>,
    next_row_id: u32,
    next_root_id: u32,
    pending_removal_row: Option<DatabaseRowId>,
    /// Why the last pattern typed into the Global exclusions block was refused.
    global_error: Option<Message>,
    /// The text of the Global exclusions add field.
    global_add_text: String,
    /// What the Roots' "add exclusion" fields hold.
    exclude_texts: BTreeMap<RootRowId, String>,
    local_data_dir: Option<PathBuf>,
    config_path: Option<PathBuf>,
    /// What was typed in text fields and is not committed yet.
    typing: BTreeMap<FieldId, String>,
    /// The fields of `typing` whose value the file changed too: their
    /// `databases` state holds the file's value meanwhile. Not committed
    /// until the user chooses.
    conflicts: BTreeSet<FieldId>,
    /// The documents of the latest writes: what the file watcher reports of
    /// them, in any order, is no outside change.
    echoes: Vec<String>,
    /// Update state per Database name.
    updates: BTreeMap<DatabaseRowId, UpdateState>,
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
    /// The dialog is open (since `SettingsOpened`, `CategoryChosen` or a
    /// restored Window state, until `SettingsClosed`).
    dialog_open: bool,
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
    marks: Marks,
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

/// A `WriteConfig` in flight. A save of edits remembers the state before it,
/// to go back to if it fails (the edits stay as unsaved ones); Server changes
/// have side effects that already happened, so they are never taken back.
struct PendingWrite {
    id: u64,
    /// The text the file holds if this write and the ones carried into it all
    /// fail: the base of the oldest of them.
    disk_before: String,
    /// The text written.
    text: String,
    /// What the write changed outside the Databases, to put on a new file.
    patch: ConfigPatch,
    /// A newer write was planned on a newer file text and carries all this one
    /// had: this one's answer settles only its own bookkeeping.
    superseded: bool,
    /// The states before this write and the ones carried into it, oldest
    /// first.
    before_apply: Vec<Snapshot>,
    /// Index files to delete once the write worked.
    delete_indexes: Vec<String>,
    /// The `[history] limit` of `text`.
    history_limit: u32,
}

struct Snapshot {
    applied: DocumentMut,
    databases: Vec<DatabaseDraft>,
}

/// What is known of the file besides what it holds now.
struct Known<'a> {
    /// The text before the writes in flight.
    before: &'a str,
    /// The texts of the writes it may hold without their answer.
    unconfirmed: &'a [String],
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
    /// The token being stored.
    token_id: i64,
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

impl ViewState {
    /// The mark next to `key`, if it has one.
    pub fn mark(&self, key: &SavedKey) -> Option<SaveMark> {
        if let SavedKey::Field(FieldId::Exclude(root, index)) = key {
            let mut roots = self.databases.iter().flat_map(|d| &d.roots);
            let glob = roots
                .find(|r| r.id == *root)?
                .exclude
                .get(*index)?
                .glob
                .clone();
            return self.mark(&SavedKey::Exclusion { root: *root, glob });
        }
        self.marks.get(&key.id()).copied()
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
            exclude_texts: BTreeMap::new(),
            config_path: platform.config_path,
            local_data_dir: platform.local_data_dir,
            typing: BTreeMap::new(),
            conflicts: BTreeSet::new(),
            echoes: Vec::new(),
            updates: BTreeMap::new(),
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
            dialog_open: false,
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
            servers_error: None,
            servers_error_url: None,
            given_up_pins: BTreeMap::new(),
            sign_in_error: None,
            url_error: None,
            info_lookup: None,
            add_open: false,
            add_text: String::new(),
            add_url: None,
            add_offers: None,
            add_unreachable: None,
            info_trust: None,
            changed_certificates: Vec::new(),
            pending_removal: None,
            leaving: None,
            storing: None,
            pending_writes: Vec::new(),
            closing: None,
            close_question: None,
            asked_queued: false,
            next_write_id: 1,
            our_unconfirmed_texts: Vec::new(),
            first_write_since_reload: 1,
            write_error: None,
            disk: config_text.to_string(),
            told: config_text.to_string(),
            refused_in_a_row: 0,
            marks: Marks::default(),
            unsaved: ConfigPatch::default(),
            landed_deletions: BTreeSet::new(),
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
        let reloads = matches!(event, SettingsWindowEvent::ConfigReloaded { .. });
        let before = self.marks_before(&event);
        self.handle(event);
        // with no write in flight the file has none of our texts to come
        if self.pending_writes.is_empty() {
            self.our_unconfirmed_texts.clear();
        }
        // an edit typed for a rule goes with the rule
        let rules = self.remap_servers();
        self.remap.retain_typed(&rules);
        self.announce_preferences();
        if reloads {
            // an answer from before the reload may be out of date
            self.remap.refresh_checks();
        }
        self.request_remap_checks();
        self.request_web_links();
        self.keep_wizard_for_admins();
        self.open_wizard_for_empty_server();
        self.marks_after(before);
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
        let event = self.refused_but_landed(event);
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
                // it may reach a window that is open (a category asked for): a limit waiting
                // for "Use the file's value / Keep mine" stays
                self.wanted_category = category.map(|c| (c, None));
                self.dialog_open = true;
                self.pending_wizard = None;
                self.wizard_dismissed.clear();
                self.load_own_rules_if_open();
            }
            SettingsWindowEvent::WindowStateRestored { state } => {
                let category = WindowState::from_fragment(&state).category;
                self.handle(SettingsWindowEvent::SettingsOpened { category });
            }
            SettingsWindowEvent::SettingsClosed => {
                // a valid limit nobody decided on is kept (the focus would have kept it); an
                // invalid one or one in conflict goes
                self.handle(SettingsWindowEvent::HistoryLimitCommitted);
                self.handle(SettingsWindowEvent::ThumbnailNetworkLimitCommitted);
                self.drop_typed_limits();
                // a complete per-mount limit is kept, as the focus would have
                if self.preferences.save_mount_limit(&mut self.applied) {
                    self.write_applied();
                }
                self.preferences.drop_mount_limit();
                self.schedule.discard();
                self.admin.drop_typed_public_urls();
                // the host's forms went with its dialog
                self.drop_forms();
                self.close_question = None;
                self.closing = None;
                self.wanted_category = None;
                self.dialog_open = false;
            }
            SettingsWindowEvent::CategoryChosen(category) => {
                self.wanted_category = Some((category, None));
                self.dialog_open = true;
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
                self.preferences.edit_history_limit(text);
                self.limit_retyped(FieldId::HistoryLimit);
            }
            SettingsWindowEvent::HistoryLimitCommitted => {
                // a field in conflict is the user's to decide, not the focus's
                if self.conflicts.contains(&FieldId::HistoryLimit) {
                    return;
                }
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
                self.preferences.edit_network_limit(text);
                self.limit_retyped(FieldId::NetworkLimit);
            }
            SettingsWindowEvent::ThumbnailNetworkLimitCommitted => {
                if self.conflicts.contains(&FieldId::NetworkLimit) {
                    return;
                }
                if self.preferences.commit_network_limit(&mut self.applied) {
                    self.write_applied();
                }
            }
            SettingsWindowEvent::ThumbnailMountLimitEdited { mount, limit } => {
                self.preferences.edit_mount_limit(mount, limit);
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
            SettingsWindowEvent::AdminUserFormEdited { server, form } => {
                self.admin.new_user_edited(&server, form)
            }
            SettingsWindowEvent::AdminPasswordFormEdited { server, form } => {
                self.admin.password_reset_edited(&server, form)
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
            SettingsWindowEvent::AdminCredentialsClosed { server } => {
                if let Some(c) = self.admin.credentials(&server) {
                    c.close();
                }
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
            SettingsWindowEvent::AdminPublicUrlEdited { server, url } => {
                self.admin.public_url_edited(&server, url);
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
                let action = self.admin.access(&server).and_then(|a| {
                    let action = a.add_rule(&database, path, effect, permission)?;
                    a.form_sent(&action);
                    Some(action)
                });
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
                let action = self.admin.access(&server).and_then(|a| {
                    let action = a.replace_rule(id, &database, path, effect, permission)?;
                    a.form_sent(&action);
                    Some(action)
                });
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
                let action = self.admin.databases(&server).and_then(|d| {
                    let action = d.create(spec)?;
                    d.form_sent(&action);
                    Some(action)
                });
                self.database_calls(&server, action);
            }
            SettingsWindowEvent::ServerDatabaseReplaced { server, spec } => {
                let action = self.admin.databases(&server).and_then(|d| {
                    let action = d.replace(spec)?;
                    d.form_sent(&action);
                    Some(action)
                });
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
            SettingsWindowEvent::ServerRemapSuggestionsEdited {
                server,
                database,
                rules,
            } => {
                if let Some(d) = self.admin.databases(&server) {
                    d.remap_edited(&database, rules);
                }
            }
            SettingsWindowEvent::AdminResponded {
                server,
                call,
                result,
            } => {
                let closing = self
                    .closing
                    .is_some()
                    .then(|| (call.clone(), result.clone()));
                // signing out drops the Server's state, and with it an address
                // whose Set is not answered yet, whichever call the 401 was for
                if result == Err(AdminFailure::NotSignedIn)
                    && self.admin.public_url_on_the_way(&server)
                {
                    self.close_failed();
                }
                self.marks.call_answered(&server, &call, &result);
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
                if let Some((call, result)) = closing {
                    self.close_answered(&server, &call, &result);
                    self.finish_close();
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
                let again = self.web_links.loaded(&server, admin, own);
                self.commands.extend(again);
            }
            SettingsWindowEvent::WebLinksLoadFailed { server } => {
                let again = self.web_links.load_failed(&server);
                self.commands.extend(again);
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
            } => {
                let link = WebLinkText::new(prefix, url);
                self.web_links_change(&server, scope, WebLinkChange::Add(link))
            }
            SettingsWindowEvent::WebLinkNewTyped {
                server,
                scope,
                prefix,
                url,
            } => {
                let link = WebLinkText::new(prefix, url);
                self.web_links_change(&server, scope, WebLinkChange::NewTyped(link))
            }
            SettingsWindowEvent::WebLinkTyped {
                server,
                scope,
                id,
                prefix,
                url,
            } => {
                let link = WebLinkText::new(prefix, url);
                self.web_links_change(&server, scope, WebLinkChange::Typed(id, link))
            }
            SettingsWindowEvent::WebLinkEdited {
                server,
                scope,
                id,
                prefix,
                url,
            } => {
                let link = WebLinkText::new(prefix, url);
                self.web_links_change(&server, scope, WebLinkChange::Commit(id, link))
            }
            SettingsWindowEvent::WebLinkRemoved { server, scope, id } => {
                self.web_links_change(&server, scope, WebLinkChange::Remove(id))
            }
            SettingsWindowEvent::WebLinkRemoveConfirmed { server, scope } => {
                self.web_links_change(&server, scope, WebLinkChange::RemoveConfirmed)
            }
            SettingsWindowEvent::WebLinkRemoveCancelled { server, scope } => {
                self.web_links_change(&server, scope, WebLinkChange::RemoveCancelled)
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
                let failed = result.is_err();
                if !failed {
                    for (id, text) in self.web_links.sent_changes(&server, scope) {
                        let server = server.clone();
                        let key = SavedKey::WebLink { server, scope, id };
                        self.marks.saved(key, Some(text));
                    }
                }
                let commands = self.web_links.stored(&server, scope, result);
                self.commands.extend(commands);
                if wizard_done == Some(true) {
                    self.close_wizard_done();
                }
                self.web_link_answered(failed);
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
                    self.wanted_category = Some((SettingsCategory::WebLinks, None));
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
            SettingsWindowEvent::RemapRuleTyped {
                server,
                index,
                from,
                to,
            } => {
                if let Some(rule) = self
                    .remap_rules(&server)
                    .and_then(|rules| rules.get(index).cloned())
                {
                    self.remap
                        .typed(server, index, rule, RemapRuleText::new(from, to));
                }
            }
            SettingsWindowEvent::RemapRuleEdited {
                server,
                index,
                from,
                to,
            } => {
                let text = RemapRuleText::new(from, to);
                // kept as typed, so that a refused edit stays pending
                if let Some(rule) = self
                    .remap_rules(&server)
                    .and_then(|rules| rules.get(index).cloned())
                {
                    self.remap.typed(server.clone(), index, rule, text.clone());
                }
                self.remap_change(&server, RemapChange::Edit(index, text));
            }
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
            SettingsWindowEvent::FieldEdited { field, value } => self.field_typed(field, value),
            SettingsWindowEvent::FieldCommitted { field } => {
                // a field in conflict is the user's to decide, not the focus's
                if !self.conflicts.contains(&field) {
                    self.take_typing(&field);
                    self.save();
                }
            }
            SettingsWindowEvent::FieldFileValueUsed { field } => {
                if self.conflicts.contains(&field) {
                    self.preferences.drop_limit_text(&field);
                    // the file dropped it while it was typed in: it goes
                    match field {
                        FieldId::ScanPath(root)
                            if self
                                .root_mut(root)
                                .is_some_and(|r| r.applied_index.is_none()) =>
                        {
                            for d in &mut self.databases {
                                d.roots.retain(|r| r.id != root);
                            }
                        }
                        FieldId::Exclude(root, k)
                            if self.root_mut(root).is_some_and(|r| {
                                r.exclude_at.get(k).is_some_and(Option::is_none)
                            }) =>
                        {
                            if let Some(r) = self.root_mut(root) {
                                r.remove_exclude(k);
                            }
                            self.exclude_removed(root, k);
                        }
                        _ => {}
                    }
                    self.conflicts.remove(&field);
                    self.typing.remove(&field);
                    self.forget_fields();
                }
            }
            SettingsWindowEvent::FieldMineKept { field } => {
                if matches!(field, FieldId::HistoryLimit | FieldId::NetworkLimit)
                    && !self.preferences.typed_limit_valid(&field)
                {
                    // text the field does not take cannot be kept: it stays
                    // with its error, in conflict
                } else if field == FieldId::HistoryLimit && self.conflicts.remove(&field) {
                    self.chosen.history_limit = true;
                    if self.preferences.commit_history_limit(&mut self.applied) {
                        self.preferences_changed();
                    }
                } else if field == FieldId::NetworkLimit && self.conflicts.remove(&field) {
                    if self.preferences.commit_network_limit(&mut self.applied) {
                        self.write_applied();
                    }
                } else if self.conflicts.remove(&field) {
                    self.take_typing(&field);
                    self.save();
                }
            }
            SettingsWindowEvent::AddDatabase => {
                self.add_database();
                self.save();
            }
            SettingsWindowEvent::RemoveDatabaseRequested { database } => {
                let Some(d) = self.databases.iter().find(|d| d.id == database && d.live()) else {
                    return;
                };
                if d.applied.is_some() {
                    self.pending_removal_row = Some(database);
                } else {
                    // never written: there is no Index file to ask about
                    self.databases.retain(|d| d.id != database);
                    // no write carries this removal: going back to the state
                    // before an unanswered one must not bring the row back
                    for s in self
                        .pending_writes
                        .iter_mut()
                        .flat_map(|w| &mut w.before_apply)
                    {
                        s.databases.retain(|d| d.id != database);
                    }
                    self.forget_fields();
                    // another one may have been waiting for its name
                    self.save();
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
                    self.save();
                }
            }
            SettingsWindowEvent::RemoveDatabaseCancelled => self.pending_removal_row = None,
            SettingsWindowEvent::AddRoot { database } => {
                self.add_root(database, RootState::new(String::new()));
                self.save();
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
            SettingsWindowEvent::FolderPicked { target, path } => {
                match target {
                    PickTarget::NewRoot(database) => self.add_root(database, RootState::new(path)),
                    PickTarget::Root(root) => {
                        // the picked folder replaces what was typed
                        self.typing.remove(&FieldId::ScanPath(root));
                        self.conflicts.remove(&FieldId::ScanPath(root));
                        if let Some(r) = self.root_mut(root) {
                            r.set_scan_path(path);
                        }
                    }
                }
                self.save();
            }
            SettingsWindowEvent::RemoveRoot { root } => {
                for d in &mut self.databases {
                    d.roots.retain(|r| r.id != root);
                }
                self.forget_fields();
                self.save();
            }
            SettingsWindowEvent::OneFilesystemSet { database, value } => {
                if let Some(d) = self.database_mut(database) {
                    d.state.one_filesystem = value;
                }
                self.save();
            }
            SettingsWindowEvent::ExcludeTextEdited { root, text } => {
                self.exclude_texts.insert(root, text);
            }
            SettingsWindowEvent::ExcludeAdded { root, glob } => {
                self.exclude_texts.remove(&root);
                if !glob.trim().is_empty()
                    && let Some(r) = self.root_mut(root)
                {
                    r.state.exclude.push(glob);
                    r.globs_appended();
                    self.save();
                }
            }
            SettingsWindowEvent::ExcludeRemoved { root, index } => {
                if let Some(r) = self.root_mut(root)
                    && index < r.state.exclude.len()
                {
                    r.remove_exclude(index);
                    self.exclude_removed(root, index);
                    self.save();
                }
            }
            SettingsWindowEvent::ExcludePresetAdded { root, preset } => {
                if let Some(r) = self.root_mut(root) {
                    exclusions::append_missing(&mut r.state.exclude, preset.globs());
                    r.globs_appended();
                }
                self.save();
            }
            SettingsWindowEvent::RootGlobalExcludeSet { root, value } => {
                if let Some(r) = self.root_mut(root) {
                    r.state.global_exclude = value;
                }
                self.save();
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
                if choice != TransformPreset::Custom {
                    // the ID that was being typed has no field any more
                    self.typing.remove(&FieldId::TransformId(database));
                    self.conflicts.remove(&FieldId::TransformId(database));
                }
                self.save();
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
            SettingsWindowEvent::ScheduleTextEdited { request } => self.schedule.edited(request),
            SettingsWindowEvent::ScheduleModeChosen { request } => {
                self.schedule.mode_chosen(request)
            }
            SettingsWindowEvent::ScheduleSetRequested { request } => {
                self.commands.extend(self.schedule.set(request));
            }
            SettingsWindowEvent::ScheduleStatusRequested => {
                self.commands.extend(self.schedule.request_status());
            }
            SettingsWindowEvent::ScheduleStatusReported { result } => {
                self.commands.extend(self.schedule.status_reported(result));
                self.finish_close();
            }
            SettingsWindowEvent::ScheduleChanged { result } => {
                let changing = self.schedule.changing();
                let ok = result.is_ok();
                let (command, failed) = self.schedule.changed(result);
                if ok && changing && !self.schedule.changing() {
                    self.marks.saved(SavedKey::Schedule, None);
                }
                self.commands.extend(command);
                if failed {
                    self.close_failed();
                }
                self.finish_close();
            }
            SettingsWindowEvent::CloseRequested => self.close_requested(),
            SettingsWindowEvent::FooterPressed => self.footer_pressed(),
            SettingsWindowEvent::CloseQuestionAnswered { answer } => {
                self.close_question_answered(answer)
            }
            SettingsWindowEvent::ServerDatabaseFormEdited { server, form } => {
                if let Some(d) = self.admin.databases(&server) {
                    d.form_edited(form);
                }
            }
            SettingsWindowEvent::AccessRuleFormEdited { server, form } => {
                if let Some(a) = self.admin.access(&server) {
                    a.form_edited(form);
                }
            }
            SettingsWindowEvent::ConfigReloaded { text } => {
                self.heard(&text);
                self.global_error = None;
                if self.config_reloaded(&text, true) {
                    // what the host found for a write issued before this is
                    // older than what the file has now
                    self.first_write_since_reload = self.next_write_id;
                }
            }
            SettingsWindowEvent::ConfigObserved { text } => {
                self.heard(&text);
                if self.pending_writes.is_empty() {
                    if text == self.applied.to_string() {
                        self.echoes.clear();
                    } else if text != self.disk {
                        // the file is not what we think it is, and one of our
                        // older texts is what it has: a hand edit put it back
                        self.config_reloaded(&text, false);
                    }
                }
            }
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
            SettingsWindowEvent::SyncIndexRemovalConfirmed {
                server,
                database,
                delete_index,
            } => {
                if let Some(d) = self.sync.take_removal(&server, &database) {
                    remove_synced(&mut self.applied, &server, &database);
                    // the write goes first: the host deletes nothing the file marks
                    self.write_applied();
                    if delete_index {
                        self.commands
                            .push(SettingsWindowCommand::DeleteSyncedIndex {
                                url: d.url,
                                username: d.username,
                                pin: d.pin,
                                database: d.database,
                            });
                    }
                }
            }
            SettingsWindowEvent::SyncIndexDeletionFailed { server, database } => {
                self.sync.deletion_failed(&server, &database)
            }
            SettingsWindowEvent::SyncIndexRemovalCancelled { server, database } => {
                self.sync.take_removal(&server, &database);
            }
            SettingsWindowEvent::ServerInfoRequested { url } => self.look_up_server_info(&url),
            SettingsWindowEvent::AddServerOpened { url } => self.open_add_server(url),
            SettingsWindowEvent::AddServerClosed => self.close_add_server(),
            SettingsWindowEvent::AddServerBack => {
                self.reset_add_server();
                self.url_error = None;
            }
            SettingsWindowEvent::ServerUrlEdited { text } => {
                let url = normalise_server_url(&text);
                self.add_text = text;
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
                self.add_url = Some(url.clone());
                match result {
                    Ok(info) => {
                        // a Server stored with a token or as the Guest already
                        // has nothing to continue as
                        let guest = info.guest_access && !self.has_account_or_guest(&url);
                        self.add_offers = Some(AddServerOffers {
                            password: info.password,
                            sso: info.sso,
                            guest,
                        });
                    }
                    Err(_) => {
                        self.add_unreachable =
                            Some(Message::plain("settings-servers-error-unreachable"));
                    }
                }
            }
            SettingsWindowEvent::GuestSignInSubmitted { url } => {
                // only for the Server the form offers it for, and never over
                // an API token
                let offered = normalise_server_url(&url)
                    .is_some_and(|u| self.guest_offered_for().as_deref() == Some(u.as_str()));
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
                    if reason == SignInFailure::GuestAccessOff
                        && let Some(offers) = &mut self.add_offers
                    {
                        offers.guest = false;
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
                if let Some(written) = done.last() {
                    self.told.clone_from(&written.text);
                }
                self.refused_in_a_row = 0;
                for w in &done {
                    self.marks.landed(w.id);
                }
                // the limit is announced only now that the file has it
                if let Some(limit) = done.last().map(|w| w.history_limit)
                    && limit != self.announced_history_limit
                {
                    self.announced_history_limit = limit;
                    self.commands
                        .push(SettingsWindowCommand::HistoryLimitChanged { limit });
                }
                // the removal landed. Writes still in flight may change what
                // the file has (a Database of that name): the Index goes
                // when the last of them is answered, if the name is free
                self.landed_deletions
                    .extend(done.into_iter().flat_map(|w| w.delete_indexes));
                // the file has had this write: what was there before it is
                // history
                if let Some(newest) = self
                    .our_unconfirmed_texts
                    .iter()
                    .rposition(|t| t.write <= id)
                {
                    self.our_unconfirmed_texts.drain(..newest);
                }
                // edits whose own write failed were not in this one: they
                // are written again now, and the error stands if that fails
                self.unsaved = ConfigPatch::default();
                if self.pending_writes.is_empty() {
                    // before the next write: it may give a Database the name
                    self.flush_landed_deletions();
                    self.write_error = None;
                    let plan = self.plan();
                    if self.edited_document(&plan.written).to_string() != self.applied.to_string() {
                        self.save();
                    }
                }
                self.prune_updates();
                self.finish_close();
            }
            SettingsWindowEvent::ConfigWriteFailed { id } => self.config_write_failed(id),
            SettingsWindowEvent::ConfigWriteRefused { id, current } => {
                self.heard(&current);
                self.config_write_refused(id, &current)
            }
            SettingsWindowEvent::SecretStoreFailed { url, token_id } => {
                self.secret_store_failed(&url, token_id)
            }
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
        self.marks.call_sent(server, &action);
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
    /// config file at once.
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

    /// The Update reads the config file, so only a Database that is written,
    /// unedited and has no write in flight can be updated, once at a time.
    fn update_now_enabled(&self, d: &DatabaseDraft) -> bool {
        d.applied.as_ref().is_some_and(|_| {
            !self.row_edited(d)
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
        // what is typed shows over what is committed; a field in conflict
        // also offers the file's value (what the committed state holds then)
        let text = |field: FieldId, committed: &str| {
            self.typing
                .get(&field)
                .cloned()
                .unwrap_or_else(|| committed.to_string())
        };
        let conflict =
            |field: FieldId, file: &str| self.conflicts.contains(&field).then(|| file.to_string());
        DatabaseView {
            id: d.id,
            name: text(FieldId::DatabaseName(d.id), &d.state.name),
            applied_name: applied.map(|a| a.name.clone()),
            name_conflict: conflict(FieldId::DatabaseName(d.id), &d.state.name),
            error: p.database,
            roots: d
                .roots
                .iter()
                .zip(p.roots)
                .map(|(r, p)| RootView {
                    id: r.id,
                    scan_path: text(FieldId::ScanPath(r.id), &r.state.scan_path),
                    scan_path_conflict: conflict(
                        FieldId::ScanPath(r.id),
                        if self.root_held(r) {
                            ""
                        } else {
                            &r.state.scan_path
                        },
                    ),
                    published_path: text(FieldId::PublishedPath(r.id), &r.state.published_path),
                    published_path_conflict: conflict(
                        FieldId::PublishedPath(r.id),
                        r.state.published_in_config().unwrap_or_default(),
                    ),
                    published_is_default: !r.state.published_edited,
                    published_path_help: Message::plain("settings-databases-published-path-help"),
                    scan_path_error: p.scan,
                    published_path_error: p.published,
                    global_exclude: r.state.global_exclude,
                    add_text: self.exclude_texts.get(&r.id).cloned().unwrap_or_default(),
                    exclude: r
                        .state
                        .exclude
                        .iter()
                        .zip(p.excludes)
                        .enumerate()
                        .map(|(k, (g, error))| ExcludeView {
                            glob: text(FieldId::Exclude(r.id, k), g),
                            error,
                            conflict: conflict(
                                FieldId::Exclude(r.id, k),
                                if self.glob_held(r, k) { "" } else { g },
                            ),
                        })
                        .collect(),
                })
                .collect(),
            one_filesystem: d.state.one_filesystem,
            one_filesystem_warning: (!d.state.one_filesystem).then_some(Message::plain(
                "settings-databases-warning-one-filesystem-off",
            )),
            transform: d.state.transform,
            transform_custom_id: text(FieldId::TransformId(d.id), &d.state.transform_id),
            transform_custom_id_conflict: conflict(
                FieldId::TransformId(d.id),
                &d.state.transform_id,
            ),
            transform_choices: TRANSFORM_CHOICES.to_vec(),
            transform_error: p.transform,
            transform_notice: (edited || stale)
                .then_some(Message::plain("settings-databases-transform-needs-update")),
            update: UpdateView {
                row: UpdateRowView {
                    // "Update now" also needs a written, unedited Database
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

    fn root_drafts(&mut self, states: &[RootState]) -> Vec<RootDraft> {
        states
            .iter()
            .enumerate()
            .map(|(i, state)| RootDraft::written(self.new_root_id(), i, state.clone()))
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

    /// The text `field` has as committed, `None` for a field that is gone.
    fn field_text(&self, field: &FieldId) -> Option<String> {
        let live = |row: &DatabaseRowId| self.databases.iter().find(|d| d.id == *row && d.live());
        let root = |id: &RootRowId| {
            self.databases
                .iter()
                .filter(|d| d.live())
                .flat_map(|d| d.roots.iter())
                .find(|r| r.id == *id)
        };
        match field {
            FieldId::DatabaseName(row) => live(row).map(|d| d.state.name.clone()),
            FieldId::TransformId(row) => live(row).map(|d| d.state.transform_id.clone()),
            FieldId::ScanPath(id) => root(id).map(|r| r.state.scan_path.clone()),
            FieldId::PublishedPath(id) => root(id).map(|r| r.state.published_path.clone()),
            FieldId::Exclude(id, index) => {
                root(id).and_then(|r| r.state.exclude.get(*index).cloned())
            }
            // typed in through their own events
            FieldId::HistoryLimit | FieldId::NetworkLimit => None,
        }
    }

    /// A text field was typed in. Typing back the committed text is no edit.
    fn field_typed(&mut self, field: FieldId, value: String) {
        let Some(committed) = self.field_text(&field) else {
            return;
        };
        if value == committed {
            self.typing.remove(&field);
            self.conflicts.remove(&field);
        } else {
            self.typing.insert(field, value);
        }
    }

    /// Moves what was typed in `field` to the edited state (it is written, or
    /// refused with its error, by the next [`Self::save`]).
    fn take_typing(&mut self, field: &FieldId) {
        if let Some(value) = self.typing.remove(field) {
            self.set_field(field.clone(), value);
        }
    }

    fn set_field(&mut self, field: FieldId, value: String) {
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
                    r.state.set_published_text(value);
                }
            }
            FieldId::Exclude(root, index) => {
                if let Some(r) = self.root_mut(root)
                    && let Some(g) = r.state.exclude.get_mut(index)
                {
                    *g = value;
                }
            }
            FieldId::HistoryLimit | FieldId::NetworkLimit => {}
        }
    }

    /// Forgets typed text and conflicts of fields that are gone.
    fn forget_fields(&mut self) {
        let gone: Vec<FieldId> = self
            .typing
            .keys()
            .filter(|f| self.field_text(f).is_none())
            .cloned()
            .collect();
        for f in gone {
            self.typing.remove(&f);
            self.conflicts.remove(&f);
        }
    }

    /// The glob at `index` of a Root was removed: the typed text and
    /// conflicts of the ones behind it move up.
    fn exclude_removed(&mut self, root: RootRowId, index: usize) {
        let moved = |f: FieldId| match f {
            FieldId::Exclude(r, i) if r == root && i == index => None,
            FieldId::Exclude(r, i) if r == root && i > index => Some(FieldId::Exclude(r, i - 1)),
            f => Some(f),
        };
        self.typing = std::mem::take(&mut self.typing)
            .into_iter()
            .filter_map(|(f, v)| Some((moved(f)?, v)))
            .collect();
        self.conflicts = std::mem::take(&mut self.conflicts)
            .into_iter()
            .filter_map(moved)
            .collect();
    }

    /// Whether the row has edits that are not in the config: typed text, or
    /// changes that were refused or whose write failed.
    fn row_edited(&self, d: &DatabaseDraft) -> bool {
        d.changed()
            || self.typing.keys().any(|f| match f {
                FieldId::DatabaseName(id) | FieldId::TransformId(id) => *id == d.id,
                FieldId::ScanPath(r) | FieldId::PublishedPath(r) | FieldId::Exclude(r, _) => {
                    d.roots.iter().any(|x| x.id == *r)
                }
                FieldId::HistoryLimit | FieldId::NetworkLimit => false,
            })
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
            d.roots.push(RootDraft::added(id, state));
        }
    }

    /// `written` (from [`Self::plan`]) went into the config: removed rows
    /// go, the rows written become the written state, the rest stays an edit.
    fn finalize(&mut self, written: &[DatabaseDraft]) {
        if self
            .pending_removal_row
            .is_some_and(|row| self.databases.iter().any(|d| d.id == row && !d.live()))
        {
            self.pending_removal_row = None;
        }
        self.databases.retain(DatabaseDraft::live);
        for d in &mut self.databases {
            let Some(w) = written.iter().find(|w| w.id == d.id) else {
                continue;
            };
            d.applied = Some(w.edited());
            for r in &mut d.roots {
                let written = w.roots.iter().position(|x| x.id == r.id);
                r.applied_index = written;
                r.exclude_at = globs_as_written(r, written.map(|x| &w.roots[x]));
            }
        }
        if let Some(write) = self.pending_writes.last().map(|p| p.id) {
            self.remember_text(write, databases_of(&self.databases));
        }
        self.forget_fields();
    }

    /// Keeps the Databases of a text of ours, unless they are the newest kept.
    fn remember_text(&mut self, write: u64, databases: Vec<OurState>) {
        if self
            .our_unconfirmed_texts
            .last()
            .is_none_or(|t| t.databases != databases)
        {
            self.our_unconfirmed_texts
                .push(OurText { write, databases });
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

    /// `echo_ok`: a text of ours that comes back is our own write's echo, not a change.
    /// Returns whether `text` was news: readable, and not a text of ours.
    fn config_reloaded(&mut self, text: &str, echo_ok: bool) -> bool {
        let doc: DocumentMut = match text.parse() {
            Ok(doc) => doc,
            Err(_) => {
                self.external_error =
                    Some(Message::plain("settings-error-external-config-invalid"));
                return false;
            }
        };
        self.external_error = None;
        // our own write coming back (any of the recent ones, in any order),
        // or a touch that changed nothing
        let echo =
            echo_ok && (text == self.applied.to_string() || self.echoes.iter().any(|e| e == text));
        // once nothing is in flight and the newest write has been reported,
        // older texts of ours are history: a hand edit may bring one back
        if echo
            && self.pending_writes.is_empty()
            && self.echoes.last().is_some_and(|newest| newest == text)
        {
            self.echoes.drain(..self.echoes.len() - 1);
        }
        if echo {
            return false;
        }
        if !self.pending_writes.is_empty() {
            // writes in flight were planned on an older text: what they
            // changed goes on top of the file's, and one write carries it all
            self.rebase(text, doc);
            return true;
        }
        let mut doc = doc;
        let mut unsaved = std::mem::take(&mut self.unsaved);
        // a limit the unsaved edits set and the file changed too is the file's
        let known = self.disk.clone();
        let limit_conflicts =
            self.limits_in_conflict(text, &known, &doc, std::slice::from_ref(&unsaved), &[]);
        for (field, _) in &limit_conflicts {
            unsaved = self.preferences.without_limit(field, &unsaved);
        }
        unsaved.apply(&mut doc);
        self.load(doc);
        for (field, ours) in limit_conflicts {
            self.put_limit_back(field, ours);
        }
        self.disk = text.to_string();
        self.echoes.clear();
        // an edit that was refused may be valid with what the file has now
        if !self.save() {
            self.unsaved = unsaved;
        }
        true
    }

    /// `current` is what the file holds and the writes in flight were not
    /// planned on it (the host refused one, or the watcher found a change that
    /// came before they landed). It is taken as the file's text, and what the
    /// window changed and has not seen confirmed goes on top of it: the
    /// unsaved and unconfirmed Database edits come back as edits and are
    /// merged like any outside change (a field changed on both sides is
    /// marked), the other changes of those writes are applied to it again.
    /// Then one write carries it all, planned on `current`.
    fn rebase(&mut self, current: &str, doc: DocumentMut) {
        let mut patches = Vec::new();
        let mut before = Vec::new();
        let known = self
            .pending_writes
            .first()
            .map_or_else(|| self.disk.clone(), |w| w.disk_before.clone());
        self.supersede_pending(&mut patches, &mut before);
        let unconfirmed = self.pending_texts();
        self.rebase_with(
            current,
            Known {
                before: &known,
                unconfirmed: &unconfirmed,
            },
            doc,
            patches,
            before,
            true,
        );
    }

    /// The texts of the writes not answered yet.
    fn pending_texts(&self) -> Vec<String> {
        self.pending_writes.iter().map(|w| w.text.clone()).collect()
    }

    /// The writes in flight stay (their answers are stale news) but their
    /// changes are collected: the patches of all of them, the states before
    /// the ones not yet superseded.
    fn supersede_pending(&mut self, patches: &mut Vec<ConfigPatch>, before: &mut Vec<Snapshot>) {
        for w in self.pending_writes.iter_mut() {
            patches.push(w.patch.clone());
            if !w.superseded {
                before.append(&mut w.before_apply);
                w.superseded = true;
            }
        }
    }

    fn rebase_with(
        &mut self,
        current: &str,
        known: Known<'_>,
        doc: DocumentMut,
        mut patches: Vec<ConfigPatch>,
        before: Vec<Snapshot>,
        save: bool,
    ) {
        patches.insert(0, std::mem::take(&mut self.unsaved));
        // the oldest sets the written state the file is merged with; the
        // removals the later writes carried stand (unless the window gives
        // up: then the removals come back like those of a failed write)
        let mut before = before.into_iter();
        if let Some(oldest) = before.next() {
            self.restore(oldest, save);
        }
        for later in before.filter(|_| save) {
            for (pos, old) in later.databases.into_iter().enumerate() {
                if old.removal.is_none() {
                    continue;
                }
                match self.databases.iter_mut().find(|d| d.id == old.id) {
                    Some(d) => d.removal = old.removal,
                    None => {
                        let at = pos.min(self.databases.len());
                        self.databases.insert(at, old);
                    }
                }
            }
        }
        // a limit that both we and the file changed, to different values: the
        // file's stays, ours is back as typed text, in conflict
        let limit_conflicts =
            self.limits_in_conflict(current, known.before, &doc, &patches, known.unconfirmed);
        // our changes go on the file's text first: the sections that follow
        // the document (Servers, their listings) must see them. A limit in
        // conflict is taken out of them, so that it is not written over the file's
        // now or by a later write.
        for (field, _) in &limit_conflicts {
            patches = patches
                .iter()
                .map(|p| self.preferences.without_limit(field, p))
                .collect();
        }
        let mut merged = doc.clone();
        for patch in &patches {
            patch.apply(&mut merged);
        }
        self.load(merged);
        // the file is `current` now: of our texts it can only still get those
        // of the writes planned on that
        let next = self
            .pending_writes
            .iter()
            .find(|w| w.disk_before == current)
            .map_or(u64::MAX, |w| w.id);
        self.our_unconfirmed_texts.retain(|t| t.write >= next);
        for (field, text) in limit_conflicts {
            self.put_limit_back(field, text);
        }
        self.disk = current.to_string();
        self.echoes.retain(|e| e != current);
        self.echoes.push(current.to_string());
        if save {
            // a write that would not load is not made: the changes stay
            // unsaved, to be put on whatever the file is next
            if !self.save() {
                for patch in patches {
                    self.unsaved.append(patch);
                }
            }
        } else {
            for patch in patches {
                self.unsaved.append(patch);
            }
            self.refused_in_a_row = 0;
            self.write_error = Some(Message::plain("settings-error-config-write-failed"));
        }
    }

    /// The host reports that the file holds `text`. An unreadable one tells
    /// nothing about what the file has: what was told before stands.
    fn heard(&mut self, text: &str) {
        if text.parse::<DocumentMut>().is_ok() {
            self.told = text.to_string();
        }
    }

    /// A write that was not executed hands its changes to the next one (the
    /// later writes were planned on top of it, their own patches do not have
    /// them).
    fn hand_on_patch(&mut self, at: usize, mut patch: ConfigPatch) {
        if let Some(next) = self.pending_writes.get_mut(at) {
            patch.append(std::mem::take(&mut next.patch));
            next.patch = patch;
        }
    }

    /// The answer to a write that a newer one replaced (it was taken out of
    /// the queue at `at`): its changes go on with the next write, and the text
    /// the host found, if there is one worth reading, is news.
    fn superseded_answered(&mut self, at: usize, answered: PendingWrite, news: Option<&str>) {
        // the Indexes it owed go with the write that carries its changes
        if let Some(next) = self.pending_writes.get_mut(at) {
            for name in answered.delete_indexes {
                if !next.delete_indexes.contains(&name) {
                    next.delete_indexes.push(name);
                }
            }
        } else {
            // none is left to carry them: they are owed all the same
            self.landed_deletions.extend(answered.delete_indexes);
        }
        // a limit that the file changed too is not handed on to be written over it
        let mut patch = answered.patch;
        let mut limit_conflicts = Vec::new();
        if let Some(doc) = news.and_then(|n| n.parse::<DocumentMut>().ok()) {
            limit_conflicts = self.limits_in_conflict(
                news.unwrap_or_default(),
                &answered.disk_before,
                &doc,
                std::slice::from_ref(&patch),
                &self.pending_texts(),
            );
            for (field, _) in &limit_conflicts {
                patch = self.preferences.without_limit(field, &patch);
            }
        }
        self.hand_on_patch(at, patch);
        if let Some(current) = news {
            self.config_reloaded(current, true);
        }
        for (field, ours) in limit_conflicts {
            self.put_limit_back(field, ours);
        }
        self.finish_close();
    }

    /// A write is refused when the text it was based on is not the file's, but
    /// the file may hold what it wanted all the same (an earlier write left it
    /// there, and the later ones are planned on it): that is a write done.
    fn refused_but_landed(&mut self, event: SettingsWindowEvent) -> SettingsWindowEvent {
        match event {
            SettingsWindowEvent::ConfigWriteRefused { id, current }
                if self
                    .pending_writes
                    .iter()
                    .any(|w| w.id == id && !w.superseded && w.text == current) =>
            {
                // the file is our text: it can be read
                self.external_error = None;
                SettingsWindowEvent::ConfigWritten { id }
            }
            event => event,
        }
    }

    /// The host did not write: the file is not what the write was planned on.
    fn config_write_refused(&mut self, id: u64, current: &str) {
        let Some(i) = self.pending_writes.iter().position(|w| w.id == id) else {
            // answered already; the text may still be news
            self.config_reloaded(current, true);
            return;
        };
        if self.pending_writes[i].superseded {
            // the write that replaced it was planned on a newer text. This
            // file may be newer still, unless a newer write that has not been
            // replaced is still to be answered: its answer is the news. What
            // was found for a write issued before the last reload is not
            let stale = id < self.first_write_since_reload;
            let answered = self.pending_writes.remove(i);
            // that text never was the file's
            self.echoes.retain(|e| *e != answered.text);
            let decided = self.pending_writes.iter().skip(i).any(|w| !w.superseded);
            self.superseded_answered(i, answered, (!decided && !stale).then_some(current));
            return;
        }
        let Ok(doc) = current.parse::<DocumentMut>() else {
            // an outside edit left the file unreadable: nothing is merged and
            // nothing is written over it; the edits stay unsaved with the error
            self.external_error = Some(Message::plain("settings-error-external-config-invalid"));
            self.config_write_failed(id);
            return;
        };
        self.external_error = None;
        // the refused write and the ones before it are answered; the ones
        // after it will be refused too, their changes are carried on
        let gone: Vec<PendingWrite> = self.pending_writes.drain(..=i).collect();
        let known = gone[0].disk_before.clone();
        // the refused text never was the file's: a file that has it later is
        // a hand edit, not our echo
        if let Some(refused) = gone.last() {
            self.echoes.retain(|e| *e != refused.text);
        }
        let mut patches = Vec::new();
        let mut before = Vec::new();
        // the writes before the refused one may have landed, and so may those
        // still pending
        let mut unconfirmed: Vec<String> = gone[..gone.len() - 1]
            .iter()
            .map(|w| w.text.clone())
            .collect();
        unconfirmed.extend(self.pending_texts());
        // the file the writes are rebased on: an Index file whose Database it
        // still (or again) has is not deleted
        let has: Vec<String> = read_databases(&doc)
            .into_iter()
            .map(|d| d.settings.name)
            .collect();
        for mut w in gone {
            // the refused writes are not executed; a deletion they carried is
            // owed all the same (the rebuilt write carries the removal)
            self.landed_deletions
                .extend(w.delete_indexes.drain(..).filter(|n| !has.contains(n)));
            patches.push(std::mem::take(&mut w.patch));
            before.append(&mut w.before_apply);
        }
        self.supersede_pending(&mut patches, &mut before);
        self.refused_in_a_row += 1;
        let again = self.refused_in_a_row <= MAX_REFUSED_WRITES_IN_A_ROW;
        self.rebase_with(
            current,
            Known {
                before: &known,
                unconfirmed: &unconfirmed,
            },
            doc,
            patches,
            before,
            again,
        );
        self.finish_close();
    }

    /// Takes `doc` as the written document. Values follow it, except text
    /// being edited in a field the file changed too: that field is put in
    /// conflict. Rows of Databases that keep their name (or that the file
    /// renamed) keep their identity.
    fn load(&mut self, doc: DocumentMut) {
        let limits_before = self.preferences.limits(&self.applied);
        let ext = read_databases(&doc);
        let mut old = std::mem::take(&mut self.databases);
        self.compare_with_our_texts(&mut old, &ext);
        let matches = match_databases(&old, &ext);
        let mut taken: Vec<Option<DatabaseDraft>> = old.into_iter().map(Some).collect();
        let mut rows = Vec::new();
        for (k, state) in ext.iter().enumerate() {
            let old_row = matches
                .iter()
                .position(|m| *m == Some(k))
                .and_then(|i| taken[i].take());
            rows.push(match old_row {
                Some(row) => self.merged_row(row, state),
                None => {
                    let id = self.new_row_id();
                    DatabaseDraft {
                        id,
                        state: state.settings.clone(),
                        roots: self.root_drafts(&state.roots),
                        applied: Some(state.clone()),
                        removal: None,
                    }
                }
            });
        }
        // rows that were never written stay as the user's drafts, unless the
        // user removed them
        rows.extend(
            taken
                .into_iter()
                .flatten()
                .filter(|d| d.applied.is_none() && d.live()),
        );
        self.databases = rows;
        if self
            .pending_removal_row
            .is_some_and(|row| !self.databases.iter().any(|d| d.id == row))
        {
            self.pending_removal_row = None;
        }
        self.forget_fields();
        self.set_applied(doc);
        self.merge_limits(limits_before);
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
            w.before_apply.clear();
        }
        self.prune_updates();
        let urls: Vec<String> = self.server_defs.iter().map(|s| s.url.clone()).collect();
        self.connections.retain(|(u, _)| urls.contains(u));
    }

    /// Our own writes are not outside changes. The file (`ext`) is held
    /// against the one of our texts it is closest to, all rows against the
    /// same one, so that no two of them claim a name: a row whose Database
    /// the file has exactly as that text does is compared with that, its
    /// Roots lined up with it. So is one changed by hand on top of ours when
    /// the name it was last compared under is gone or another row's.
    fn compare_with_our_texts(&self, old: &mut [DatabaseDraft], ext: &[DbState]) {
        // the Databases the text has and the file lacks or has differently,
        // and the names only the file has
        let distance = |text: &&OurText| {
            let ours = text.databases.iter().filter(|o| !ext.contains(&o.state));
            let theirs = ext.iter().filter(|e| {
                let same_name = |o: &OurState| o.state.settings.name == e.settings.name;
                !text.databases.iter().any(same_name)
            });
            ours.count() + theirs.count()
        };
        // of equally close ones the oldest: a row that comes back is seen, one
        // that goes is not
        let Some(text) = self.our_unconfirmed_texts.iter().min_by_key(distance) else {
            return;
        };
        let exact: Vec<&str> = text
            .databases
            .iter()
            .filter(|o| ext.contains(&o.state))
            .map(|o| o.state.settings.name.as_str())
            .collect();
        // an entry of that name that no row has exactly
        let free =
            |name: &str| ext.iter().any(|e| e.settings.name == name) && !exact.contains(&name);
        for ours in &text.databases {
            let Some(d) = old.iter_mut().find(|d| d.id == ours.row) else {
                continue;
            };
            // changed by hand on top of ours: the row stays with what it was
            // last compared with, unless that name is not there for it
            let current = d.applied.as_ref().map(|a| a.settings.name.as_str());
            let keeps_its_name = current.is_some_and(free);
            let as_renamed = free(&ours.state.settings.name);
            if !ext.contains(&ours.state) && (keeps_its_name || !as_renamed) {
                continue;
            }
            for r in &mut d.roots {
                let index = ours.roots.iter().position(|id| *id == Some(r.id));
                r.line_up(index, Some(&ours.state));
            }
            d.applied = Some(ours.state.clone());
        }
    }

    /// The limits our `patches` change that the file (`current`, `doc`) changed
    /// too since the text we knew, to another value: with our value as text.
    fn limits_in_conflict(
        &self,
        current: &str,
        known: &str,
        doc: &DocumentMut,
        patches: &[ConfigPatch],
        unconfirmed: &[String],
    ) -> Vec<(FieldId, String)> {
        let Ok(known_doc) = known.parse::<DocumentMut>() else {
            return Vec::new();
        };
        if known == current {
            return Vec::new();
        }
        let mut ours_doc = doc.clone();
        for patch in patches {
            patch.apply(&mut ours_doc);
        }
        let base = self.preferences.limits(&known_doc);
        let file = self.preferences.limits(doc);
        let ours = self.preferences.limits(&ours_doc);
        // a limit one of our writes not yet confirmed gave the file is ours
        let written: Vec<(u32, u32)> = unconfirmed
            .iter()
            .filter_map(|t| t.parse().ok())
            .map(|d| self.preferences.limits(&d))
            .collect();
        [
            (
                FieldId::HistoryLimit,
                base.0,
                file.0,
                ours.0,
                written.iter().any(|w| w.0 == file.0),
            ),
            (
                FieldId::NetworkLimit,
                base.1,
                file.1,
                ours.1,
                written.iter().any(|w| w.1 == file.1),
            ),
        ]
        .into_iter()
        .filter(|(_, base, file, ours, written)| {
            !written && ours != base && file != base && ours != file
        })
        .map(|(field, _, _, ours, _)| (field, ours.to_string()))
        .collect()
    }

    /// The General limits after the file changed: one being typed in that the
    /// file changed too (to something else) is put in conflict, one typed to
    /// what the file now has is settled.
    fn merge_limits(&mut self, before: (u32, u32)) {
        let now = self.preferences.limits(&self.applied);
        let fields = [
            (FieldId::HistoryLimit, before.0, now.0),
            (FieldId::NetworkLimit, before.1, now.1),
        ];
        for (field, was, is) in fields {
            let typed = self.preferences.typed_limit(&field).map(str::to_string);
            match typed {
                None => {
                    self.conflicts.remove(&field);
                }
                Some(t) if t.trim() == is.to_string() => {
                    self.preferences.drop_limit_text(&field);
                    self.conflicts.remove(&field);
                }
                Some(_) if was != is => {
                    self.conflicts.insert(field);
                }
                Some(_) => {}
            }
        }
    }

    /// The limit `field` of ours lost to the file's value: our value is typed again in the
    /// field (unless something newer is typed there) and the field is in conflict, unless what
    /// is typed is the file's own value.
    fn put_limit_back(&mut self, field: FieldId, ours: String) {
        if self.preferences.typed_limit(&field).is_none() {
            self.preferences.type_limit(&field, ours);
        }
        let file = self.preferences.limits(&self.applied);
        let file = match field {
            FieldId::HistoryLimit => file.0,
            _ => file.1,
        };
        match self.preferences.typed_limit(&field).map(str::trim) {
            Some(t) if t != file.to_string() => {
                self.conflicts.insert(field);
            }
            _ => {
                self.preferences.drop_limit_text(&field);
                self.conflicts.remove(&field);
            }
        }
    }

    /// The text left in the limit fields (an invalid one stays after the focus
    /// leaves) goes, with its error and conflict, when Settings closes.
    fn drop_typed_limits(&mut self) {
        for field in [FieldId::HistoryLimit, FieldId::NetworkLimit] {
            self.preferences.drop_limit_text(&field);
            self.conflicts.remove(&field);
        }
    }

    /// A limit field was typed in: typing what the file has settles a conflict.
    fn limit_retyped(&mut self, field: FieldId) {
        if !self.conflicts.contains(&field) {
            return;
        }
        let file = self.preferences.limits(&self.applied);
        let file = if field == FieldId::HistoryLimit {
            file.0
        } else {
            file.1
        };
        if self
            .preferences
            .typed_limit(&field)
            .is_some_and(|t| t.trim() == file.to_string())
        {
            self.preferences.drop_limit_text(&field);
            self.conflicts.remove(&field);
        }
    }

    /// The row `old` after the file changed its entry to `ext`.
    fn merged_row(&mut self, old: DatabaseDraft, ext: &DbState) -> DatabaseDraft {
        let id = old.id;
        let base = old.applied.clone().unwrap_or_else(|| ext.clone());
        // a removal the user confirmed and no write has carried yet stands,
        // unless the file changed the Database meanwhile: a change made by
        // hand is not lost to a removal of what the user saw
        if old.removal.is_some() && base != *ext {
            // what the user edited of a Database they removed is moot: it is
            // back as the file has it
            return DatabaseDraft {
                id,
                state: ext.settings.clone(),
                roots: self.root_drafts(&ext.roots),
                applied: Some(ext.clone()),
                removal: None,
            };
        }
        let removal = old.removal;
        let mut state = old.state.clone();
        self.merge_text(
            FieldId::DatabaseName(id),
            &base.settings.name,
            &ext.settings.name,
            &mut state.name,
        );
        merge_flag(
            base.settings.one_filesystem,
            ext.settings.one_filesystem,
            &mut state.one_filesystem,
        );
        if state.transform == base.settings.transform
            || ext.settings.transform != base.settings.transform
        {
            state.transform = ext.settings.transform;
        }
        self.merge_text(
            FieldId::TransformId(id),
            &base.settings.transform_id,
            &ext.settings.transform_id,
            &mut state.transform_id,
        );
        // the ID field is only there for the Custom choice
        if state.transform != TransformPreset::Custom {
            self.typing.remove(&FieldId::TransformId(id));
            self.conflicts.remove(&FieldId::TransformId(id));
        }
        // Roots: the file's order; a Root is the same by its Scan path, or by
        // its place when both lists lost the same number of paths
        let base_paths: Vec<&str> = base.roots.iter().map(|r| r.scan_path.as_str()).collect();
        let ext_paths: Vec<&str> = ext.roots.iter().map(|r| r.scan_path.as_str()).collect();
        let pairs = match_by(&base_paths, &ext_paths, true);
        let mut old_roots = old.roots;
        let mut roots = Vec::new();
        for (j, er) in ext.roots.iter().enumerate() {
            let base_index = pairs.iter().position(|p| *p == Some(j));
            let draft = base_index.and_then(|i| {
                let at = old_roots.iter().position(|r| r.applied_index == Some(i))?;
                Some((i, old_roots.remove(at)))
            });
            roots.push(match (base_index, draft) {
                (Some(i), Some((_, rd))) => self.merged_root(rd, &base.roots[i], er, j),
                // removed by the user, not written yet: stays removed unless
                // the file changed it
                (Some(i), None) if *er == base.roots[i] => continue,
                _ => RootDraft::written(self.new_root_id(), j, er.clone()),
            });
        }
        // the user's new Roots stay; so does one the file dropped (or changed
        // beyond recognition) while it was being edited, as a Root of ours
        // that is not written yet; the file dropped the others
        for mut r in old_roots {
            let typed = self.typing.keys().any(|f| match f {
                FieldId::ScanPath(x) | FieldId::PublishedPath(x) | FieldId::Exclude(x, _) => {
                    *x == r.id
                }
                _ => false,
            });
            let edited = match r.applied_index {
                None => true,
                Some(i) => base.roots.get(i) != Some(&r.state),
            };
            if edited {
                r.applied_index = None;
                roots.push(r);
            } else if typed {
                // only typed in, and the file has no such Root now: it stays
                // on screen, held back until the user chooses (never written
                // by a reload)
                r.applied_index = None;
                self.conflicts.insert(FieldId::ScanPath(r.id));
                roots.push(r);
            }
        }
        DatabaseDraft {
            id,
            applied: Some(ext.clone()),
            state,
            roots,
            removal,
        }
    }

    fn merged_root(
        &mut self,
        old: RootDraft,
        base: &RootState,
        ext: &RootState,
        index: usize,
    ) -> RootDraft {
        let id = old.id;
        let mut s = old.state.clone();
        self.merge_text(
            FieldId::ScanPath(id),
            &base.scan_path,
            &ext.scan_path,
            &mut s.scan_path,
        );
        // the Published path: its text, and whether it follows the Scan path
        let mut published = s.published_in_config().unwrap_or_default().to_string();
        self.merge_text(
            FieldId::PublishedPath(id),
            base.published_in_config().unwrap_or_default(),
            ext.published_in_config().unwrap_or_default(),
            &mut published,
        );
        s.set_published_text(published);
        merge_flag(
            base.global_exclude,
            ext.global_exclude,
            &mut s.global_exclude,
        );
        let (exclude, exclude_at) = self.merge_excludes(
            id,
            &base.exclude,
            &ext.exclude,
            &old.state.exclude,
            &old.exclude_at,
        );
        s.exclude = exclude;
        RootDraft {
            id,
            applied_index: Some(index),
            state: s,
            exclude_at,
        }
    }

    /// One text field: `base` is what the config had, `ext` what it has now,
    /// `state` what the user has committed.
    fn merge_text(&mut self, field: FieldId, base: &str, ext: &str, state: &mut String) {
        let typed = self.typing.get(&field).cloned();
        let edited = typed.is_some() || state != base;
        if !edited {
            *state = ext.to_string();
            return;
        }
        if ext == base {
            return;
        }
        // edited here and changed there
        let mine = typed.unwrap_or_else(|| state.clone());
        *state = ext.to_string();
        if mine == ext {
            self.typing.remove(&field);
            self.conflicts.remove(&field);
        } else {
            self.typing.insert(field.clone(), mine);
            self.conflicts.insert(field);
        }
    }

    /// The exclusion globs of a Root, merged with the file's new list.
    /// `state` is our list and `at` where each of its globs was written (an
    /// index of `base`, the list as written before; `None`: not written yet).
    /// Returns the merged list with, for each glob, its index in `ext` (the
    /// file's list now) or `None` when it is ours alone.
    ///
    /// The file's list wins, and its globs are paired with `base`'s by value
    /// (the leftovers by place). A glob of ours that is being typed in, or
    /// was committed but not written (also one that was refused), stays on
    /// the file's glob it replaced, in conflict when the file changed that
    /// glob too. A glob we removed and did not write stays removed. A new glob
    /// of ours is appended once, unless the file has it already; one the file
    /// dropped stays as a glob of ours, to be written again with the next
    /// save.
    fn merge_excludes(
        &mut self,
        root: RootRowId,
        base: &[String],
        ext: &[String],
        state: &[String],
        at: &[Option<usize>],
    ) -> (Vec<String>, Vec<Option<usize>>) {
        if ext == base {
            return (state.to_vec(), at.to_vec());
        }
        // the file already holds our list: nothing to merge
        if ext == state
            && !self
                .typing
                .keys()
                .any(|f| matches!(f, FieldId::Exclude(r, _) if *r == root))
        {
            return (state.to_vec(), (0..ext.len()).map(Some).collect());
        }
        let is_ours = |f: &FieldId| matches!(f, FieldId::Exclude(r, _) if *r == root);
        let typed: BTreeMap<usize, String> = self
            .typing
            .iter()
            .filter_map(|(f, t)| match f {
                FieldId::Exclude(r, k) if *r == root => Some((*k, t.clone())),
                _ => None,
            })
            .collect();
        let was_conflict: BTreeSet<usize> = self
            .conflicts
            .iter()
            .filter_map(|f| match f {
                FieldId::Exclude(r, k) if *r == root => Some(*k),
                _ => None,
            })
            .collect();
        self.typing.retain(|f, _| !is_ours(f));
        self.conflicts.retain(|f| !is_ours(f));
        let base_refs: Vec<&str> = base.iter().map(String::as_str).collect();
        let ext_refs: Vec<&str> = ext.iter().map(String::as_str).collect();
        let mut pairs = match_by(&base_refs, &ext_refs, true);
        // a glob we hold already, as another entry, is not the file's new value
        // of this one (one of our writes put it there)
        for (i, pair) in pairs.iter_mut().enumerate() {
            let held_elsewhere = |g: &String| {
                state
                    .iter()
                    .enumerate()
                    .any(|(k, ours)| ours == g && at.get(k).copied().flatten() != Some(i))
            };
            if pair.is_some_and(|j| ext[j] != base[i] && held_elsewhere(&ext[j])) {
                *pair = None;
            }
        }
        // what we removed and the file still has as it was stays removed
        let dropped: BTreeSet<usize> = (0..base.len())
            .filter(|i| !at.contains(&Some(*i)))
            .filter_map(|i| pairs[i].filter(|j| ext[*j] == base[i]))
            .collect();
        let mut out: Vec<(String, Option<usize>)> = (0..ext.len())
            .filter(|j| !dropped.contains(j))
            .map(|j| (ext[j].clone(), Some(j)))
            .collect();
        let mut typing: Vec<(usize, String)> = Vec::new();
        let mut conflicts: Vec<usize> = Vec::new();
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        for (k, committed) in state.iter().enumerate() {
            let origin = at.get(k).copied().flatten();
            let typed = typed.get(&k);
            let written = origin.and_then(|i| base.get(i));
            let mine = typed.is_some() || written != Some(committed);
            if !mine {
                continue;
            }
            let text = typed.unwrap_or(committed);
            let Some(i) = origin.filter(|i| *i < base.len()) else {
                // new, never written: once, unless the file has it
                if typed.is_none() && out.iter().any(|(g, _)| g == committed) {
                    continue;
                }
                out.push((committed.clone(), None));
                if let Some(t) = typed {
                    typing.push((out.len() - 1, t.clone()));
                    // a glob held back since the file dropped it stays held
                    if was_conflict.contains(&k) {
                        conflicts.push(out.len() - 1);
                    }
                }
                continue;
            };
            let Some(j) = pairs[i] else {
                // the file dropped it: a committed glob stays, to be written
                // again; one only typed stays on screen, held back (the file
                // has no value now) until the user chooses; one the file has
                // again, as another entry, is not added a second time
                if typed.is_none() && out.iter().any(|(g, _)| g == committed) {
                    continue;
                }
                out.push((committed.clone(), None));
                if let Some(t) = typed {
                    typing.push((out.len() - 1, t.clone()));
                    if written == Some(committed) {
                        conflicts.push(out.len() - 1);
                    }
                }
                continue;
            };
            if ext[j] == *text {
                continue;
            }
            let pos = out
                .iter()
                .position(|(_, o)| *o == Some(j))
                .expect("the file's glob is in the list");
            let file_changed = ext[j] != base[i];
            match (typed, file_changed) {
                // the file has our text as another entry: that one stands, this
                // one (the file's old glob we only seem to have edited) goes
                (None, false) if out.iter().any(|(g, _)| g == committed) => {
                    gone.insert(pos);
                }
                (None, false) => out[pos].0 = committed.clone(),
                (None, true) => {
                    typing.push((pos, committed.clone()));
                    conflicts.push(pos);
                }
                (Some(t), changed) => {
                    typing.push((pos, t.clone()));
                    if changed {
                        conflicts.push(pos);
                    }
                }
            }
        }
        let moved = |pos: usize| (!gone.contains(&pos)).then(|| pos - gone.range(..pos).count());
        for (pos, t) in typing {
            if let Some(pos) = moved(pos) {
                self.typing.insert(FieldId::Exclude(root, pos), t);
            }
        }
        for pos in conflicts {
            if let Some(pos) = moved(pos) {
                self.conflicts.insert(FieldId::Exclude(root, pos));
            }
        }
        let out: Vec<_> = out
            .into_iter()
            .enumerate()
            .filter(|(p, _)| !gone.contains(p))
            .map(|(_, e)| e)
            .collect();
        out.into_iter().unzip()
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

    /// Connect: ask the Server what it offers.
    fn look_up_server_info(&mut self, url: &str) {
        // a second Connect while one is running (or while the user is asked
        // about the certificate it met) does nothing
        if self.lookup_running() {
            return;
        }
        let Some(url) = normalise_server_url(url) else {
            self.info_lookup = None;
            self.info_trust = None;
            self.url_error = Some(Message::plain("settings-servers-error-invalid-url"));
            return;
        };
        self.url_error = None;
        self.add_url = Some(url.clone());
        self.add_offers = None;
        self.add_unreachable = None;
        if self.sign_in.is_none() {
            self.sign_in_error = None;
        }
        if self.info_trust.as_ref().is_some_and(|t| t.url != url) {
            self.info_trust = None;
        }
        if self.changed_certificate(&url).is_some() {
            // the previous URL's answer must not stay
            self.info_lookup = None;
            self.add_unreachable = Some(certificate_changed_message());
            return;
        }
        let pin = self.pin_for(&url);
        self.info_lookup = Some(url.clone());
        self.commands
            .push(SettingsWindowCommand::LookUpServerInfo { url, pin });
    }

    /// A lookup is under way, or waits for the user to trust the certificate
    /// it met.
    fn lookup_running(&self) -> bool {
        self.info_lookup.is_some() || self.info_trust.as_ref().is_some_and(|t| !t.confirmed)
    }

    /// Forgets the Server the dialog has asked about (and its answer), and
    /// ends a sign-in to it: its answers are not wanted any more, and its
    /// certificate question goes with it.
    fn reset_add_server(&mut self) {
        self.abandon_sign_in();
        self.info_lookup = None;
        self.info_trust = None;
        self.add_url = None;
        self.add_offers = None;
        self.add_unreachable = None;
        self.sign_in_error = None;
    }

    /// Ends the sign-in under way without a word to the user. A browser
    /// sign-in is cancelled, a password or guest one is told to the host to
    /// drop (and discard the token it minted); the password goes with it.
    fn abandon_sign_in(&mut self) {
        let Some(sign_in) = self.sign_in.take() else {
            return;
        };
        if !sign_in.is_in_flight() {
            return;
        }
        let url = sign_in.url;
        if let Some(pin) = sign_in.pin {
            self.given_up_pins.insert(url.clone(), pin);
        }
        self.commands.push(match sign_in.kind {
            SignInKind::Sso => SettingsWindowCommand::CancelSsoSignIn { url },
            SignInKind::Password { .. } | SignInKind::Guest => {
                SettingsWindowCommand::CancelSignIn { url }
            }
        });
    }

    /// The Server the dialog offers "Continue as guest" for: what its
    /// `server-info` said, unless it is stored with a token or as the Guest
    /// by now.
    fn guest_offered_for(&self) -> Option<String> {
        let url = self.add_url.as_ref()?;
        (self.add_offers.is_some_and(|o| o.guest) && !self.has_account_or_guest(url))
            .then(|| url.clone())
    }

    fn open_add_server(&mut self, url: Option<String>) {
        self.reset_add_server();
        self.url_error = None;
        self.servers_error = None;
        self.servers_error_url = None;
        self.add_open = true;
        self.add_text = url.clone().unwrap_or_default();
        if let Some(url) = url {
            self.look_up_server_info(&url);
        }
    }

    fn close_add_server(&mut self) {
        self.reset_add_server();
        self.url_error = None;
        self.add_open = false;
        self.add_text.clear();
    }

    fn add_server_view(&self) -> AddServerView {
        let step = if self.lookup_running() {
            AddServerStep::Connecting
        } else if self.add_offers.is_some() {
            AddServerStep::Offers
        } else if self.add_unreachable.is_some() {
            AddServerStep::Unreachable
        } else {
            AddServerStep::Url
        };
        let offers = self.add_offers;
        AddServerView {
            open: self.add_open,
            step,
            url_text: self.add_text.clone(),
            url: self.add_url.clone().unwrap_or_default(),
            password: offers.is_some_and(|o| o.password),
            sso: offers.is_some_and(|o| o.sso),
            guest: self.guest_offered_for().is_some(),
            reason: self.add_unreachable.clone(),
        }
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
        self.info_trust = None;
        self.add_open = false;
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
            if let Some(offers) = &mut self.add_offers {
                offers.guest = false;
            }
            self.add_unreachable = Some(certificate_changed_message());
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
        }
        // only a report about the pin that is stored counts
        if self.server(&url).and_then(|s| s.tls_fingerprint).as_ref() != Some(&pinned) {
            return;
        }
        self.changed_certificates.retain(|(u, _)| *u != url);
        self.changed_certificates
            .push((url.clone(), CertificateChange { pinned, presented }));
        // the lookup that went out with that pin got this instead of its answer
        if self.info_lookup.as_deref() == Some(url.as_str()) {
            self.info_lookup = None;
            self.add_unreachable = Some(certificate_changed_message());
        }
        // whatever was in flight to that Server is over
        if self.sign_in.as_ref().is_some_and(|s| s.in_flight(&url)) {
            self.sign_in = None;
            self.sign_in_error = Some(certificate_changed_message());
        }
        self.connections
            .retain(|(u, c)| *u != url || *c != ConnectionStatus::Testing);
        // an Admin call that was out got this instead of its answer
        self.admin.calls_lost(&url);
        self.marks.calls_lost(&url);
        self.close_calls_lost(&url);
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
            // a sign-in that was given up, or one for another Server: nobody wants the token
            // this one minted
            let pin = self
                .given_up_pins
                .get(&url)
                .cloned()
                .or_else(|| self.pin_for(&url));
            self.commands.push(SettingsWindowCommand::DiscardToken {
                url,
                token_id,
                token,
                pin,
            });
            return;
        }
        if self.pin_replaced_meanwhile(&url) {
            // The answer is about another certificate than the one the Server is pinned with
            // now: nobody wants the token. It is revoked authenticating with itself, with the
            // pin the sign-in was sent with.
            let pin = self.sign_in.as_ref().and_then(|s| s.pin.clone());
            self.commands.push(SettingsWindowCommand::DiscardToken {
                url,
                token_id,
                token,
                pin,
            });
            return self.drop_stale_sign_in();
        }
        let confirmed_pin = self.sign_in.take().and_then(|s| s.confirmed);
        self.info_trust = None;
        self.add_open = false;
        if self.servers_error_url.as_deref() == Some(url.as_str()) {
            self.servers_error = None;
            self.servers_error_url = None;
        }
        self.storing = Some(Storing {
            url: url.clone(),
            token_id,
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
            token_id,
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

    fn secret_store_failed(&mut self, url: &str, token_id: i64) {
        // only the failure of the token being stored counts
        if !self
            .storing
            .as_ref()
            .is_some_and(|s| s.url == url && s.token_id == token_id)
        {
            return;
        }
        let Some(storing) = self.storing.take() else {
            return;
        };
        if self.server(url).is_none() {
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
        let reason = Message::plain("settings-servers-error-store-secret");
        // the dialog that closed on the sign-in comes back with the reason,
        // unless the user has moved it on to another Server: then the Servers
        // section says it
        if !self.add_open || self.add_url.as_deref() == Some(url) {
            if self.add_url.as_deref() != Some(url) || self.add_offers.is_none() {
                self.add_url = Some(url.to_string());
                self.add_offers = Some(AddServerOffers {
                    password: true,
                    sso: false,
                    guest: false,
                });
            }
            self.add_unreachable = None;
            self.sign_in_error = Some(reason);
            self.add_open = true;
        } else {
            // away from the dialog the message names its Server
            self.servers_error = Some(Message {
                id: "settings-servers-error-store-secret",
                args: vec![("url", MessageArg::Text(url.to_string()))],
            });
            self.servers_error_url = Some(url.to_string());
        }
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

    /// Takes a failed save back: the rows' written state and Root indices
    /// return to what they were, and removed rows come back. What the user
    /// edited stays, as edits that the next commit tries again.
    fn restore(&mut self, before: Snapshot, keep_removals: bool) {
        // only the Databases go back: what was changed elsewhere meanwhile
        // (a Server, a preference) stays in the document
        let mut doc = self.applied.clone();
        match before.applied.get("databases") {
            Some(item) => {
                doc.as_table_mut().insert("databases", item.clone());
            }
            None => {
                doc.as_table_mut().remove("databases");
            }
        }
        self.set_applied(doc);
        // rows made since are not in the restored document at all
        for d in &mut self.databases {
            if !before.databases.iter().any(|o| o.id == d.id) {
                d.applied = None;
                for r in &mut d.roots {
                    r.applied_index = None;
                    r.exclude_at = vec![None; r.state.exclude.len()];
                }
            }
        }
        for (pos, mut old) in before.databases.into_iter().enumerate() {
            if !keep_removals {
                old.removal = None;
            }
            match self.databases.iter_mut().find(|d| d.id == old.id) {
                Some(d) => {
                    d.applied = old.applied;
                    let applied = d.applied.clone();
                    for r in &mut d.roots {
                        let index = old
                            .roots
                            .iter()
                            .find(|o| o.id == r.id)
                            .and_then(|o| o.applied_index);
                        r.line_up(index, applied.as_ref());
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
        let before_apply: Vec<Snapshot> = before_apply.into_iter().collect();
        let id = self.next_write_id;
        self.next_write_id += 1;
        if let Some(before) = before_apply.first() {
            self.remember_text(id, databases_of(&before.databases));
        }
        // the watcher reports a write after the next one is made, too
        self.echoes.push(text.clone());
        if self.echoes.len() > ECHOES_KEPT {
            self.echoes.remove(0);
        }
        // what is still owed and the file is not known to have is part of this
        // write's changes: the text it is planned on may be older than the
        // file and lack what was taken out, so that the difference alone
        // would not take it out of the file
        let owed = std::mem::take(&mut self.unsaved);
        let patch = match (
            self.disk.parse::<DocumentMut>(),
            text.parse::<DocumentMut>(),
        ) {
            (Ok(base), Ok(new)) => {
                let mut patch = match self.told.parse() {
                    Ok(told) => owed.still_owed(&new, &told),
                    Err(_) => ConfigPatch::default(),
                };
                patch.append(ConfigPatch::between(&base, &new));
                patch
            }
            _ => owed,
        };
        let base = std::mem::replace(&mut self.disk, text.clone());
        self.pending_writes.push(PendingWrite {
            id,
            disk_before: base.clone(),
            text: text.clone(),
            patch,
            superseded: false,
            before_apply,
            delete_indexes,
            history_limit: history_limit_from_text(&text),
        });
        self.commands
            .push(SettingsWindowCommand::WriteConfig { id, text, base });
    }

    /// Deletes the Index files owed to removals that landed, once nothing is
    /// in flight: a name both the window and the file have again is kept. One
    /// that only one of them has (a failed write put an older state back over
    /// what has landed since) stays owed until they agree.
    fn flush_landed_deletions(&mut self) {
        if !self.pending_writes.is_empty() {
            return;
        }
        let names = |doc: &DocumentMut| -> Vec<String> {
            read_databases(doc)
                .into_iter()
                .map(|d| d.settings.name)
                .collect()
        };
        let present = names(&self.applied);
        let told = self.told.parse().map(|d| names(&d)).unwrap_or_default();
        for name in std::mem::take(&mut self.landed_deletions) {
            match (present.contains(&name), told.contains(&name)) {
                // gone from both: the Index goes
                (false, false) => self
                    .commands
                    .push(SettingsWindowCommand::DeleteIndex { database: name }),
                // in both: a Database has the name again, the Index is kept
                (true, true) => {}
                // they differ: owed until they agree
                _ => {
                    self.landed_deletions.insert(name);
                }
            }
        }
    }

    fn config_write_failed(&mut self, id: u64) {
        let Some(i) = self.pending_writes.iter().position(|w| w.id == id) else {
            return;
        };
        let failed = self.pending_writes.remove(i);
        if failed.superseded {
            // the write that replaced it decides
            self.superseded_answered(i, failed, None);
            return;
        }
        // a later write carries this one's state too: it decides, and if it
        // fails too, everything goes back to before this one
        if i < self.pending_writes.len() {
            let next = &mut self.pending_writes[i];
            let mut deletes = failed.delete_indexes;
            deletes.append(&mut next.delete_indexes);
            next.delete_indexes = deletes;
            let mut before = failed.before_apply;
            before.append(&mut next.before_apply);
            next.before_apply = before;
            next.disk_before = failed.disk_before;
            self.hand_on_patch(i, failed.patch);
            return;
        }
        // the next write is planned on what this one was planned on
        self.disk = failed.disk_before;
        // the file may have moved on since: a Database it no longer has is
        // gone, and the deletion it was confirmed with is owed
        if let Ok(doc) = self.told.parse() {
            let mut gone = failed.delete_indexes;
            let has = read_databases(&doc);
            gone.retain(|name| has.iter().all(|d| d.settings.name != *name));
            self.landed_deletions.extend(gone);
        }
        // the oldest state: the later writes were planned on top of it
        if let Some(before) = failed.before_apply.into_iter().next() {
            self.restore(before, false);
        }
        self.unsaved.append(failed.patch);
        self.write_error = Some(Message::plain("settings-error-config-write-failed"));
        // removals that landed before may be owed their Indexes now
        self.finish_close();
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

    /// Writes a sync toggle to the config at once, like the Remap rules. Only a Server with an
    /// API token has them, and only a Database the Server listed or the config
    /// marks.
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
                self.sync.withdraw_removal(url, database);
            }
            (SyncOption::Keep, Some(_)) => {
                if on {
                    self.sync.withdraw_removal(url, database);
                } else {
                    self.sync.ask_removal(&server, database);
                }
                return;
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
                    let command = self.web_links.refresh(server);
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

    fn web_links_change(&mut self, server: &str, scope: WebLinkScope, change: WebLinkChange) {
        let editable = self.web_links_editable(server, scope);
        let command = self.web_links.change(server, scope, editable, change);
        self.commands.extend(command);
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

    /// Saves the edits: what is valid and committed is written (one
    /// `WriteConfig`, none if that changes nothing), the rest stays as edits.
    /// After a failed write that nothing else retries, writes again.
    fn save(&mut self) -> bool {
        // the web has no config file: nothing would answer a write
        if self.web {
            return true;
        }
        let plan = self.plan();
        let doc = self.edited_document(&plan.written);
        let removing = self.databases.iter().any(|d| !d.live());
        let retry = self.write_error.is_some() && self.pending_writes.is_empty();
        // the text as the window would write it: a file in another line
        // ending, or with a byte order mark, is not changed by this
        let disk_text = self
            .disk
            .parse::<DocumentMut>()
            .map(|d| d.to_string())
            .unwrap_or_else(|_| self.disk.clone());
        if doc.to_string() == disk_text && !retry {
            if removing {
                self.finalize(&plan.written);
            }
            return true;
        }
        // never turn a config that loads into one that does not: the edits
        // stay unsaved and the problem is shown
        if let Some(problem) = refused_write(&self.disk, &doc.to_string()) {
            self.write_error = Some(config_problem(problem));
            if self.closing.is_some() {
                // like a failed write: what was marked for removal comes back
                // and the window stays open to show it
                self.restore(self.snapshot(), false);
                if let Some(closing) = &mut self.closing {
                    closing.failed = true;
                }
            }
            return false;
        }
        let before = self.snapshot();
        let deletes: Vec<String> = self
            .databases
            .iter()
            .filter(|d| d.removal == Some(Removal::DeleteIndex))
            .filter_map(|d| d.applied.as_ref().map(|a| a.settings.name.clone()))
            .collect();
        // a fresh decision on a removal replaces an older one that landed
        for d in self.databases.iter().filter(|d| d.removal.is_some()) {
            if let Some(a) = &d.applied {
                self.landed_deletions.remove(&a.settings.name);
                // and one in a write that is not answered yet
                for w in &mut self.pending_writes {
                    w.delete_indexes.retain(|n| *n != a.settings.name);
                }
            }
        }
        self.push_write(doc.to_string(), Some(before), deletes);
        self.set_applied(doc);
        self.finalize(&plan.written);
        true
    }

    /// Writes the document as it is: what was written before plus the change
    /// just made to it (not the unsaved edits of the Databases).
    fn write_applied(&mut self) {
        self.set_applied(self.applied.clone());
        let text = self.applied.to_string();
        // never turn a config that loads into one that does not
        if let Some(problem) = refused_write(&self.disk, &text) {
            self.write_error = Some(config_problem(problem));
            return;
        }
        self.push_write(text, None, Vec::new());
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
        let problems = self.plan().problems;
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
            marks: self.marks_view(),
            footer: self.footer_view(),
            close_question: self.close_question.clone(),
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
            guest_offer: self.guest_offered_for(),
            servers_error: self.servers_error.clone(),
            add_server: self.add_server_view(),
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
            external_config_error: self.external_error.clone(),
            open_config_enabled: self.config_path.is_some(),
            local_data_dir: self.local_data_dir.clone(),
            schedule: self.schedule.view(),
            remap: self.remap_view(),
            web_links: self.web_links_view(),
            sync: self.sync_view(),
            pending_sync_index_removals: self.sync.pending_removals(),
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
            window_state: if self.dialog_open {
                WindowState {
                    category: Some(open.0),
                    ..Default::default()
                }
                .to_fragment()
            } else {
                String::new()
            },
            category: open.0,
            category_server: open.1,
            categories,
            appearance: self.preferences.appearance_view(&self.applied),
            history: {
                let mut h = self.preferences.history_view(&self.applied);
                h.limit_conflict = self
                    .conflicts
                    .contains(&FieldId::HistoryLimit)
                    .then(|| h.limit.to_string());
                h
            },
            thumbnails: self
                .preferences
                .thumbnails_view(&self.applied)
                .map(|mut t| {
                    t.network_limit_conflict = self
                        .conflicts
                        .contains(&FieldId::NetworkLimit)
                        .then(|| t.network_limit_mb.to_string());
                    t
                }),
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

    /// The config document with `written` (from [`Self::plan`]) as its
    /// Databases; the rest is as it was written last.
    fn edited_document(&self, written: &[DatabaseDraft]) -> DocumentMut {
        let mut doc = self.applied.clone();
        if doc.get("databases").is_none() {
            if written.is_empty() {
                return doc;
            }
            let mut t = Table::new();
            t.set_implicit(true);
            doc.as_table_mut().insert("databases", Item::Table(t));
        }
        let Some(table) = doc.get_mut("databases").and_then(Item::as_table_like_mut) else {
            return doc;
        };
        // every written entry comes out, the kept ones go back in row order
        // (a rename or removal is just a different set of keys)
        let mut items: Vec<(DatabaseRowId, Item)> = Vec::new();
        for d in &self.databases {
            if let Some(a) = &d.applied
                && let Some(item) = table.remove(&a.settings.name)
            {
                items.push((d.id, item));
            }
        }
        for d in written {
            // a name the config already has once is never written twice
            if table.contains_key(&d.state.name) {
                continue;
            }
            let (mut item, d) = match items.iter().position(|(id, _)| *id == d.id) {
                Some(i) => (items.swap_remove(i).1, std::borrow::Cow::Borrowed(d)),
                // an entry the document lacks is written in full, whatever
                // the row believes was written
                None => (
                    Item::Table(Table::new()),
                    std::borrow::Cow::Owned(DatabaseDraft {
                        applied: None,
                        roots: d
                            .roots
                            .iter()
                            .map(|r| RootDraft {
                                applied_index: None,
                                exclude_at: vec![None; r.state.exclude.len()],
                                ..r.clone()
                            })
                            .collect(),
                        ..d.clone()
                    }),
                ),
            };
            update_database(&mut item, &d);
            table.insert(&d.state.name, item);
        }
        doc
    }

    fn is_duplicate(&self, d: &DatabaseDraft) -> bool {
        let renamed = d
            .applied
            .as_ref()
            .is_some_and(|a| a.settings.name != d.state.name);
        d.live()
            && self.databases.iter().any(|o| {
                o.id != d.id
                    && if o.live() {
                        o.state.name == d.state.name
                    } else {
                        // a Database being removed keeps its name until that is written
                        renamed
                            && o.applied
                                .as_ref()
                                .is_some_and(|a| a.settings.name == d.state.name)
                    }
            })
    }

    fn empty_problems(&self) -> Problems {
        Problems {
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
        }
    }

    /// What a save writes and what is wrong with the rest. Every field is
    /// judged on its own: a change the config would refuse is taken back in
    /// the document to write (and stays as an edit with its error), without
    /// holding up the valid changes beside it. A Database that was never
    /// written is written only once it is valid as a whole.
    fn plan(&self) -> Plan {
        let mut problems = self.empty_problems();
        // (row index, row as written)
        let mut written: Vec<(usize, DatabaseDraft)> = Vec::new();
        for (i, d) in self.databases.iter().enumerate().filter(|(_, d)| d.live()) {
            if self.is_duplicate(d) {
                problems.databases[i].database = Some(Message {
                    id: "settings-error-duplicate-database-name",
                    args: vec![("name", MessageArg::Text(d.state.name.clone()))],
                });
            }
            let mut w = d.clone();
            self.leave_out_held(&mut w);
            written.push((i, w));
        }
        // Names cannot be shared, and a name still in the file because its
        // Database is being removed is taken until that removal is written.
        // A renamed row goes back to its name, a row never written is left
        // out; taking a refused row back can bring another clash, so judging
        // and resolving go round until nothing changes.
        let held: Vec<&str> = self
            .databases
            .iter()
            .filter(|d| !d.live())
            .filter_map(|d| d.applied.as_ref().map(|a| a.settings.name.as_str()))
            .collect();
        for _ in 0..(4 + 4 * written.len()) {
            while let Some(k) = name_to_give_up(&written, &held) {
                let (row, w) = &mut written[k];
                problems.databases[*row].database = Some(Message {
                    id: "settings-error-duplicate-database-name",
                    args: vec![("name", MessageArg::Text(w.state.name.clone()))],
                });
                match w.applied.clone() {
                    Some(a) => w.state.name = a.settings.name,
                    None => {
                        written.remove(k);
                    }
                }
            }
            let mut kept = Vec::new();
            for (i, mut w) in written {
                let orig = &self.databases[i];
                if self.check_row(&mut w, orig, &mut problems.databases[i]) {
                    kept.push((i, w));
                }
            }
            written = kept;
            if name_to_give_up(&written, &held).is_none() {
                break;
            }
        }
        // a new glob that a refusal left standing as another one is not
        // written twice
        for (_, w) in &mut written {
            for r in &mut w.roots {
                let mut x = 0;
                while x < r.state.exclude.len() {
                    let repeated = r.exclude_at.get(x).is_some_and(Option::is_none)
                        && r.state.exclude[..x].contains(&r.state.exclude[x]);
                    if repeated {
                        r.remove_exclude(x);
                    } else {
                        x += 1;
                    }
                }
            }
        }
        let kept: Vec<DatabaseDraft> = written.into_iter().map(|(_, w)| w).collect();
        // what is wrong with the file outside the Databases is not ours to
        // fix and does not hold anything back
        match Config::parse(&self.applied.to_string()) {
            Err(ConfigError::InvalidRemap { code, .. }) => {
                problems.form.push(problem_message(code))
            }
            Err(ConfigError::InvalidGlobalExclusion { pattern, message }) => {
                problems.global = Some(exclusions::invalid(pattern, message));
            }
            Err(ConfigError::Syntax(msg)) => problems.form.push(config_problem(msg)),
            Ok(_) | Err(ConfigError::Invalid { .. }) => {}
        }
        Plan {
            written: kept,
            problems,
        }
    }

    /// Takes out of `w` what a reload held back: a glob or Root that was only
    /// typed in when the file dropped it waits for "Keep mine" or "Use the
    /// file's value" and is never written before.
    fn leave_out_held(&self, w: &mut DatabaseDraft) {
        w.roots.retain(|r| !self.root_held(r));
        for r in &mut w.roots {
            let held: Vec<usize> = (0..r.state.exclude.len())
                .filter(|k| self.glob_held(r, *k))
                .collect();
            for k in held.into_iter().rev() {
                r.remove_exclude(k);
            }
        }
    }

    fn root_held(&self, r: &RootDraft) -> bool {
        r.applied_index.is_none() && self.conflicts.contains(&FieldId::ScanPath(r.id))
    }

    fn glob_held(&self, r: &RootDraft, k: usize) -> bool {
        r.exclude_at.get(k).is_some_and(Option::is_none)
            && self.conflicts.contains(&FieldId::Exclude(r.id, k))
    }

    /// The Database `w` as a document of its own, to be judged alone.
    fn row_doc(&self, w: &DatabaseDraft) -> DocumentMut {
        let mut item = w
            .applied
            .as_ref()
            .and_then(|a| {
                self.applied
                    .get("databases")
                    .and_then(Item::as_table_like)?
                    .get(&a.settings.name)
            })
            .cloned()
            .unwrap_or_else(|| Item::Table(Table::new()));
        update_database(&mut item, w);
        let mut table = Table::new();
        table.insert(&w.state.name, item);
        let mut doc = DocumentMut::new();
        doc.as_table_mut().insert("databases", Item::Table(table));
        doc
    }

    /// Judges the Database `w`: what the config refuses is recorded in `slot`
    /// (a row of `orig`) and taken back in `w`, until it passes. Whether `w`
    /// can be written at all (never when it was not written yet and is not
    /// valid).
    fn check_row(
        &self,
        w: &mut DatabaseDraft,
        orig: &DatabaseDraft,
        slot: &mut DbProblems,
    ) -> bool {
        // what the file's own version of this Database is refused for already:
        // an edit that adds nothing to it is not held back by it
        let already = w.applied.as_ref().and_then(|b| {
            let mut was = w.clone();
            was.state = b.settings.clone();
            was.roots = roots_as_written(b);
            match Config::parse(&self.row_doc(&was).to_string()) {
                Err(ConfigError::Invalid {
                    root_index, code, ..
                }) => Some((root_index, code)),
                _ => None,
            }
        });
        // only when the file has a problem of its own can one be left standing
        let file_owns = already.is_some();
        // every round takes one thing back; there are only so many things
        for _ in 0..(8
            + 4 * w.roots.len()
            + w.roots.iter().map(|r| r.state.exclude.len()).sum::<usize>())
        {
            let doc = self.row_doc(w);
            let Err(ConfigError::Invalid {
                root,
                root_index,
                code,
                problem,
                ..
            }) = Config::parse(&doc.to_string())
            else {
                return true;
            };
            // the same problem as the file's own, in the same Root of the file
            let is_old = already.as_ref().is_some_and(|(at, c)| {
                *c == code
                    && *at
                        == root_index
                            .and_then(|j| w.roots.get(j))
                            .and_then(|r| r.applied_index)
            });
            let alone = single_field_problem(&code);
            let (fault, message) = blame(w, w.applied.as_ref(), root, root_index, code, problem);
            let Some(base) = w.applied.clone() else {
                record_fault(orig, w, &fault, message, slot);
                return false;
            };
            if is_old {
                record_fault(orig, w, &fault, message, slot);
                return true;
            }
            let before = shape(w);
            let mut back = w.clone();
            take_back(&mut back, &base, &fault);
            if file_owns && alone && shape(&back) == before {
                // taking the field back changes nothing: the problem is the
                // file's own, shown where it is, and the edits are not held
                // back by it
                record_fault(orig, w, &fault, message, slot);
                return true;
            }
            record_fault(orig, w, &fault, message, slot);
            take_back(w, &base, &fault);
            if shape(w) == before && !take_back_first_edit(w, &base) {
                // nothing is left to take back: the file's own Database is
                // not valid (not ours to fix), or the row cannot be written
                return file_owns;
            }
        }
        file_owns || Config::parse(&self.row_doc(w).to_string()).is_ok()
    }
}

/// Whether a problem is about one field alone (so that it is the file's own
/// when that field is as written), not a clash between Roots.
fn single_field_problem(code: &ConfigProblem) -> bool {
    !matches!(
        code,
        ConfigProblem::OverlappingRoots { .. } | ConfigProblem::DuplicatePublishedPath { .. }
    )
}

/// The row of `written` that must give up its name: a renamed one whose name
/// is shared or held by a Database being removed, else a new one whose name is
/// shared.
fn name_to_give_up(written: &[(usize, DatabaseDraft)], held: &[&str]) -> Option<usize> {
    let renamed = |w: &DatabaseDraft| {
        w.applied
            .as_ref()
            .is_some_and(|a| a.settings.name != w.state.name)
    };
    let shared = |k: usize| {
        written
            .iter()
            .enumerate()
            .any(|(o, (_, w))| o != k && w.state.name == written[k].1.state.name)
    };
    (0..written.len())
        .find(|&k| {
            renamed(&written[k].1)
                && (shared(k) || held.contains(&written[k].1.state.name.as_str()))
        })
        .or_else(|| (0..written.len()).find(|&k| written[k].1.applied.is_none() && shared(k)))
}

/// The part of a Database a change may reach, to see whether anything changed.
type Shape = (
    String,
    bool,
    TransformPreset,
    String,
    Vec<(RootRowId, Option<usize>, RootState)>,
);

fn shape(w: &DatabaseDraft) -> Shape {
    (
        w.state.name.clone(),
        w.state.one_filesystem,
        w.state.transform,
        w.state.transform_id.clone(),
        w.roots
            .iter()
            .map(|r| (r.id, r.applied_index, r.state.clone()))
            .collect(),
    )
}

/// What a save writes.
struct Plan {
    /// The live Databases as they are written.
    written: Vec<DatabaseDraft>,
    problems: Problems,
}

/// The field of a Database that the config refused.
#[derive(Debug)]
enum Fault {
    Name,
    Transform,
    NoRoots,
    /// The Scan path of the Root at this index.
    Scan(usize),
    /// The Published path of the Root at this index.
    Published(usize),
    /// A glob (by its place) of the Root at this index.
    Exclude(usize, Option<usize>),
    /// Something else: the Database as a whole.
    Other,
}

/// Puts a Config problem on the field it belongs to.
fn blame(
    w: &DatabaseDraft,
    base: Option<&DbState>,
    root: Option<String>,
    at: Option<usize>,
    code: ConfigProblem,
    problem: String,
) -> (Fault, Message) {
    // the config says which Root (two may share a Scan path)
    let root_index = at.filter(|j| *j < w.roots.len()).or(match (&root, &code) {
        (_, ConfigProblem::EmptyScanPath) => {
            w.roots.iter().position(|r| r.state.scan_path.is_empty())
        }
        (Some(path), _) => w.roots.iter().position(|r| r.state.scan_path == *path),
        (None, _) => None,
    });
    let message = |id: &'static str| Message {
        id,
        args: vec![("problem", MessageArg::Text(problem.clone()))],
    };
    // a clash between two Roots is shown on the one that was changed
    let unchanged = |j: usize| {
        base.is_some_and(|b| {
            w.roots[j].applied_index.and_then(|i| b.roots.get(i)) == Some(&w.roots[j].state)
        })
    };
    match (code, root_index) {
        (ConfigProblem::DatabaseName, _) => {
            (Fault::Name, message("settings-error-database-name-invalid"))
        }
        (ConfigProblem::Transform, _) => (
            Fault::Transform,
            message("settings-error-transform-invalid"),
        ),
        (ConfigProblem::NoRoots, _) => (Fault::NoRoots, message("settings-error-no-roots")),
        (ConfigProblem::EmptyScanPath, Some(j)) => {
            (Fault::Scan(j), message("settings-error-scan-path-empty"))
        }
        (ConfigProblem::RelativeScanPath, Some(j)) => {
            (Fault::Scan(j), message("settings-error-scan-path-relative"))
        }
        (ConfigProblem::EmptyPublishedPath, Some(j)) => (
            Fault::Published(j),
            message("settings-error-published-path-empty"),
        ),
        (ConfigProblem::RelativePublishedPath, Some(j)) => (
            Fault::Published(j),
            message("settings-error-published-path-relative"),
        ),
        (ConfigProblem::DuplicatePublishedPath { root: j }, _) if j < w.roots.len() => {
            let same = |o: &usize| {
                *o != j
                    && same_published(
                        &w.roots[*o].state.published_path,
                        &w.roots[j].state.published_path,
                    )
            };
            let at = if unchanged(j) {
                (0..w.roots.len()).find(|o| same(o) && !unchanged(*o))
            } else {
                None
            };
            (
                Fault::Published(at.unwrap_or(j)),
                message("settings-error-published-path-duplicate"),
            )
        }
        (ConfigProblem::OverlappingRoots { root: j, other }, _)
            if j < w.roots.len() && other < w.roots.len() =>
        {
            // the Root shown is the changed one; the other is the one it clashes with
            let (j, other) = if unchanged(j) && !unchanged(other) {
                (other, j)
            } else {
                (j, other)
            };
            let other = w.roots[other].state.scan_path.clone();
            (
                Fault::Scan(j),
                Message {
                    id: "settings-error-roots-overlap",
                    args: vec![
                        ("other", MessageArg::Text(other)),
                        ("problem", MessageArg::Text(problem)),
                    ],
                },
            )
        }
        (ConfigProblem::InvalidExclusion { pattern: glob }, Some(j)) => {
            let k = w.roots[j].state.exclude.iter().position(|g| *g == glob);
            (
                Fault::Exclude(j, k),
                Message {
                    id: "settings-error-glob-invalid",
                    args: vec![
                        ("glob", MessageArg::Text(glob)),
                        ("problem", MessageArg::Text(problem.clone())),
                    ],
                },
            )
        }
        // a Root that cannot be found: show it on the Database
        _ => (Fault::Other, config_problem(problem)),
    }
}

/// Whether the config takes two Published paths to be the same path.
fn same_published(a: &str, b: &str) -> bool {
    use crate::index::{normalise, same_published_path};
    same_published_path(
        normalise(&canonical_published_path(a)),
        normalise(&canonical_published_path(b)),
    )
}

/// Shows `message` where `fault` of `w` is, on the row `orig` that `slot` is
/// of (`w` has the same rows, minus the ones taken back).
fn record_fault(
    orig: &DatabaseDraft,
    w: &DatabaseDraft,
    fault: &Fault,
    message: Message,
    slot: &mut DbProblems,
) {
    let root_slot = |j: usize| {
        let id = w.roots.get(j)?.id;
        orig.roots.iter().position(|r| r.id == id)
    };
    match *fault {
        Fault::Name | Fault::NoRoots | Fault::Other => slot.database = Some(message),
        Fault::Transform => slot.transform = Some(message),
        Fault::Scan(j) => match root_slot(j) {
            Some(j) => slot.roots[j].scan = Some(message),
            None => slot.database = Some(message),
        },
        Fault::Published(j) => match root_slot(j) {
            Some(j) => slot.roots[j].published = Some(message),
            None => slot.database = Some(message),
        },
        Fault::Exclude(j, k) => {
            let glob = k.and_then(|k| w.roots[j].state.exclude.get(k));
            let at = root_slot(j).and_then(|rj| {
                let k = orig.roots[rj]
                    .state
                    .exclude
                    .iter()
                    .position(|g| Some(g) == glob)?;
                Some((rj, k))
            });
            match at {
                Some((rj, k)) => slot.roots[rj].excludes[k] = Some(message),
                None => slot.database = Some(message),
            }
        }
    }
}

/// The Databases of the text the rows were written as.
fn databases_of(rows: &[DatabaseDraft]) -> Vec<OurState> {
    rows.iter()
        .filter_map(|d| {
            let state = d.applied.clone()?;
            let roots = (0..state.roots.len())
                .map(|i| {
                    let root = d.roots.iter().find(|r| r.applied_index == Some(i));
                    root.map(|r| r.id)
                })
                .collect();
            Some(OurState {
                row: d.id,
                state,
                roots,
            })
        })
        .collect()
}

/// Where the globs of `draft` are in the Root as written (`written`, the
/// draft's copy that went into the config): by their origin, and new ones by
/// their text.
fn globs_as_written(draft: &RootDraft, written: Option<&RootDraft>) -> Vec<Option<usize>> {
    let Some(w) = written else {
        return vec![None; draft.state.exclude.len()];
    };
    let mut used = vec![false; w.state.exclude.len()];
    draft
        .state
        .exclude
        .iter()
        .zip(&draft.exclude_at)
        .map(|(glob, origin)| {
            let at = (0..used.len()).find(|&x| {
                !used[x]
                    && match origin {
                        Some(_) => w.exclude_at[x] == *origin,
                        None => w.exclude_at[x].is_none() && w.state.exclude[x] == *glob,
                    }
            })?;
            used[at] = true;
            Some(at)
        })
        .collect()
}

/// For each glob of `list`, the glob of `base` it stands for: the equal one,
/// else the one at its place between two equal ones when as many are left on
/// both sides.
fn align_globs(base: &[String], list: &[String]) -> Vec<Option<usize>> {
    let b: Vec<&str> = base.iter().map(String::as_str).collect();
    let l: Vec<&str> = list.iter().map(String::as_str).collect();
    // anchors: the equal ones, in order (base index per list index)
    let mut at: Vec<Option<usize>> = vec![None; l.len()];
    let mut from = 0;
    for (q, g) in l.iter().enumerate() {
        if let Some(i) = (from..b.len()).find(|&i| b[i] == *g) {
            at[q] = Some(i);
            from = i + 1;
        }
    }
    // the gaps between anchors
    let mut q = 0;
    let mut prev = 0;
    while q <= l.len() {
        let end = (q..l.len()).find(|&e| at[e].is_some()).unwrap_or(l.len());
        let next = at.get(end).copied().flatten().unwrap_or(b.len());
        if end - q == next - prev {
            for k in 0..end - q {
                at[q + k] = Some(prev + k);
            }
        }
        match at.get(end).copied().flatten() {
            Some(i) => prev = i + 1,
            None => break,
        }
        q = end + 1;
    }
    at
}

/// The roots of `base` as drafts that are written already.
fn roots_as_written(base: &DbState) -> Vec<RootDraft> {
    base.roots
        .iter()
        .enumerate()
        .map(|(i, state)| RootDraft::written(RootRowId::unshown(i), i, state.clone()))
        .collect()
}

/// Takes the refused thing back to what `base` (the Database as written) has.
fn take_back(w: &mut DatabaseDraft, base: &DbState, fault: &Fault) {
    match *fault {
        Fault::Name => w.state.name = base.settings.name.clone(),
        Fault::Transform => {
            w.state.transform = base.settings.transform;
            w.state.transform_id = base.settings.transform_id.clone();
        }
        Fault::NoRoots => w.roots = roots_as_written(base),
        Fault::Other => {
            w.state = base.settings.clone();
            w.roots = roots_as_written(base);
        }
        Fault::Scan(j) | Fault::Published(j) | Fault::Exclude(j, _) => {
            let Some(r) = w.roots.get_mut(j) else {
                return;
            };
            let Some(b) = r.applied_index.and_then(|i| base.roots.get(i)) else {
                // a Root that was never written is not written until it is valid
                w.roots.remove(j);
                return;
            };
            match *fault {
                Fault::Scan(_) => r.set_scan_path(b.scan_path.clone()),
                Fault::Published(_) => {
                    // a default one follows the Scan path as it is now
                    let text = b.published_in_config().unwrap_or_default().to_string();
                    r.state.set_published_text(text);
                }
                Fault::Exclude(_, k) => match k {
                    // back to the glob it replaced; one that replaced none is dropped
                    Some(k) => match r.exclude_at.get(k).copied().flatten() {
                        Some(at) if at < b.exclude.len() => {
                            r.state.exclude[k] = b.exclude[at].clone();
                        }
                        _ if k < r.state.exclude.len() => r.remove_exclude(k),
                        _ => {}
                    },
                    None => {
                        r.state.exclude = b.exclude.clone();
                        r.exclude_at = (0..b.exclude.len()).map(Some).collect();
                    }
                },
                _ => {}
            }
        }
    }
}

/// The refusal could not be pinned to what was changed (a Root that was left
/// alone clashes with one that was changed): takes back the first Root that
/// differs from `base`, else everything. Whether there was anything to take back.
fn take_back_first_edit(w: &mut DatabaseDraft, base: &DbState) -> bool {
    for j in 0..w.roots.len() {
        let r = &mut w.roots[j];
        match r.applied_index.and_then(|i| base.roots.get(i)) {
            None => {
                w.roots.remove(j);
                return true;
            }
            Some(b) if r.state != *b => {
                r.state = b.clone();
                r.exclude_at = (0..b.exclude.len()).map(Some).collect();
                return true;
            }
            Some(_) => {}
        }
    }
    let before = shape(w);
    w.state = base.settings.clone();
    w.roots = roots_as_written(base);
    shape(w) != before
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

/// A switch the file changed: the file's value, unless the user's differs
/// from the old file's and the file left it alone.
fn merge_flag(base: bool, ext: bool, state: &mut bool) {
    if *state == base || ext != base {
        *state = ext;
    }
}

/// For each of `base`, the index in `ext` of the same item: the equal one,
/// else (with `by_place`) the leftovers in order, when as many are left on
/// both sides.
fn match_by(base: &[&str], ext: &[&str], by_place: bool) -> Vec<Option<usize>> {
    let mut used = vec![false; ext.len()];
    let mut pairs: Vec<Option<usize>> = base
        .iter()
        .map(|b| {
            let j = (0..ext.len()).find(|j| !used[*j] && ext[*j] == *b)?;
            used[j] = true;
            Some(j)
        })
        .collect();
    let left_base: Vec<usize> = (0..base.len()).filter(|i| pairs[*i].is_none()).collect();
    let left_ext: Vec<usize> = (0..ext.len()).filter(|j| !used[*j]).collect();
    if by_place && left_base.len() == left_ext.len() {
        for (i, j) in left_base.into_iter().zip(left_ext) {
            pairs[i] = Some(j);
        }
    }
    pairs
}

/// Why `planned` must not replace `applied`: it does not load while `applied`
/// does (the Settings window never writes a config it cannot read back).
pub fn refused_write(applied: &str, planned: &str) -> Option<String> {
    Config::parse(applied).ok()?;
    Config::parse(planned).err().map(|e| e.to_string())
}

/// For each old row, the index of the file's entry for it: by name; a row
/// the file does not have by name is the one renamed, when an entry has
/// exactly its Roots.
fn match_databases(old: &[DatabaseDraft], ext: &[DbState]) -> Vec<Option<usize>> {
    let mut used = vec![false; ext.len()];
    let mut pairs: Vec<Option<usize>> = vec![None; old.len()];
    // an entry is one row's: first of a row that has it exactly, then of one
    // that had its name
    for exactly in [true, false] {
        for (i, d) in old.iter().enumerate() {
            let Some(a) = d.applied.as_ref().filter(|_| pairs[i].is_none()) else {
                continue;
            };
            let found = (0..ext.len()).find(|j| {
                !used[*j] && ext[*j].settings.name == a.settings.name && (!exactly || ext[*j] == *a)
            });
            if let Some(j) = found {
                used[j] = true;
                pairs[i] = Some(j);
            }
        }
    }
    for (i, d) in old.iter().enumerate() {
        let Some(a) = d.applied.as_ref().filter(|_| pairs[i].is_none()) else {
            continue;
        };
        if let Some(j) = (0..ext.len()).find(|j| !used[*j] && ext[*j].roots == a.roots) {
            used[j] = true;
            pairs[i] = Some(j);
        }
    }
    pairs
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
