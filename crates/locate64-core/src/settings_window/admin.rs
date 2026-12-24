//! Server administration, Users part (Admin only): list, create, disable,
//! enable and delete Users, and reset a password, through the Server's
//! Admin endpoints.
//!
//! The section exists only for Servers whose signed-in User is the Admin: a
//! connection test (`ConnectionInfo::is_admin`) adds a Server and drops it
//! again when the User is not the Admin, the token is rejected, or the User
//! signs out of or removes the Server; on the web `Platform::admin_servers`
//! names the page's own Server. For any other Server every event here is
//! ignored. The model emits [`SettingsWindowCommand::AdminRequest`]
//! and renders the host's `AdminResponded`; after a change the Users are
//! listed again.
//!
//! Endpoints (host side): `GET /api/v1/users`, `POST /api/v1/users`
//! `{name, password}`, `PATCH /api/v1/users/{name}` `{disabled}` or
//! `{password}`, `DELETE /api/v1/users/{name}`. Disabling a User also ends
//! their sessions and API tokens on the Server.
//!
//! Which control sends what: opening the section or "Refresh"
//! `AdminUsersRequested`; the add form `AdminUserCreateRequested`; a row's
//! disable / enable switch `AdminUserDisabledSet`; its "Reset password" form
//! `AdminPasswordResetRequested`; its delete button `AdminUserDeleteRequested`,
//! then the confirmation `AdminUserDeleteConfirmed` / `AdminUserDeleteCancelled`.

use super::Secret;
use super::access::{AccessAction, AccessState, AccessView, DatabasePreview, ListedRule};
use super::credentials::{
    CredentialAction, CredentialsState, CredentialsView, ListedSession, ListedToken,
};
use super::managed::{ManagedBy, ManagedUser};
use super::server_databases::{
    DatabasesState, ServerDatabase, ServerDatabaseAction, ServerDatabaseSpec, ServerDatabaseStatus,
    ServerDatabasesView, ServerFieldProblem, ServerGlobalExclusions, ServerUpdateRecord,
    ServerUpdateState,
};
use crate::message::Message;
use std::collections::BTreeMap;

/// A User as the Server lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ListedUser {
    /// The User's name.
    pub name: String,
    /// The User is the Admin.
    pub is_admin: bool,
    /// The User cannot sign in.
    pub disabled: bool,
    /// What overwrites each of the User's settings on restart.
    pub managed: ManagedUser,
}

/// A call to the Guest access switch. Besides the call itself the host reads
/// `GET /api/v1/server-info` afterwards (after the PUT, for `Set`) and fills
/// `AdminOutcome::GuestAccess::has_access` from it: whether the Guest can see
/// any Database.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum GuestAccessAction {
    /// `GET /api/v1/admin/settings/guest-access`. Answered with
    /// `AdminOutcome::GuestAccess`.
    Get,
    /// `PUT /api/v1/admin/settings/guest-access` with `{enabled}`. Answered
    /// with `AdminOutcome::GuestAccess`; 409 `locked` is
    /// `AdminFailure::GuestAccessLocked`.
    Set {
        /// Whether guest access is on afterwards.
        enabled: bool,
    },
}

/// A call to the Public URL setting (ADR 0017).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum PublicUrlAction {
    /// `GET /api/v1/admin/settings/public-url`. Answered with
    /// `AdminOutcome::PublicUrl`.
    Get,
    /// `PUT /api/v1/admin/settings/public-url` with `{public_url}` (`null`
    /// for an empty `url`). Answered with `AdminOutcome::PublicUrl`; 409
    /// `locked` is `AdminFailure::PublicUrlLocked`, 400 `invalid_public_url`
    /// is `PublicUrlNotAUrl`, `PublicUrlScheme` or `PublicUrlQueryOrFragment`
    /// by `args.reason`.
    Set {
        /// The address as typed (trimmed); empty clears it.
        url: String,
    },
}

/// Whose Access rules: the Guest's or a User's.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AccessPrincipal {
    /// The Guest (a client with no account); always first.
    Guest,
    /// A User, by name.
    User(String),
}

/// One call to the Server's Admin endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum AdminAction {
    /// `GET /api/v1/users`. Answered with `AdminOutcome::Users`.
    ListUsers,
    /// `POST /api/v1/users` with `{name, password}`.
    CreateUser {
        /// The new User's name.
        name: String,
        /// Their password.
        password: Secret,
    },
    /// `PATCH /api/v1/users/{name}` with `{disabled}`.
    SetDisabled {
        /// The User.
        name: String,
        /// Whether they are disabled afterwards.
        disabled: bool,
    },
    /// `PATCH /api/v1/users/{name}` with `{password}`.
    ResetPassword {
        /// The User.
        name: String,
        /// Their new password.
        password: Secret,
    },
    /// `DELETE /api/v1/users/{name}`.
    DeleteUser {
        /// The User.
        name: String,
    },
    /// An Access rules call (no password in it).
    Access(AccessAction),
    /// A Databases call.
    Databases(ServerDatabaseAction),
    /// A tokens, sessions or sign-in link call.
    Credentials(CredentialAction),
    /// A Guest access switch call.
    GuestAccess(GuestAccessAction),
    /// A Public URL call.
    PublicUrl(PublicUrlAction),
}

impl AdminAction {
    /// The call without its password, for the host's answer.
    pub fn call(&self) -> AdminCall {
        match self {
            AdminAction::ListUsers => AdminCall::ListUsers,
            AdminAction::CreateUser { name, .. } => AdminCall::CreateUser { name: name.clone() },
            AdminAction::SetDisabled { name, disabled } => AdminCall::SetDisabled {
                name: name.clone(),
                disabled: *disabled,
            },
            AdminAction::ResetPassword { name, .. } => {
                AdminCall::ResetPassword { name: name.clone() }
            }
            AdminAction::DeleteUser { name } => AdminCall::DeleteUser { name: name.clone() },
            AdminAction::Access(a) => AdminCall::Access(a.clone()),
            AdminAction::Databases(a) => AdminCall::Databases(a.clone()),
            AdminAction::Credentials(a) => AdminCall::Credentials(a.clone()),
            AdminAction::GuestAccess(a) => AdminCall::GuestAccess(a.clone()),
            AdminAction::PublicUrl(a) => AdminCall::PublicUrl(a.clone()),
        }
    }
}

/// An [`AdminAction`] as echoed in `AdminResponded`: the same call, without
/// the password.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AdminCall {
    /// `AdminAction::ListUsers`.
    ListUsers,
    /// `AdminAction::CreateUser`.
    CreateUser {
        /// The new User's name.
        name: String,
    },
    /// `AdminAction::SetDisabled`.
    SetDisabled {
        /// The User.
        name: String,
        /// Whether they are disabled afterwards.
        disabled: bool,
    },
    /// `AdminAction::ResetPassword`.
    ResetPassword {
        /// The User.
        name: String,
    },
    /// `AdminAction::DeleteUser`.
    DeleteUser {
        /// The User.
        name: String,
    },
    /// `AdminAction::Access`.
    Access(AccessAction),
    /// `AdminAction::Databases`.
    Databases(ServerDatabaseAction),
    /// `AdminAction::Credentials`.
    Credentials(CredentialAction),
    /// `AdminAction::GuestAccess`.
    GuestAccess(GuestAccessAction),
    /// `AdminAction::PublicUrl`.
    PublicUrl(PublicUrlAction),
}

/// What a successful Admin call returned.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AdminOutcome {
    /// The Users, for `ListUsers`.
    Users(Vec<ListedUser>),
    /// The change was made.
    Done,
    /// A User's API tokens, for `CredentialAction::ListTokens`.
    Tokens(Vec<ListedToken>),
    /// A User's sessions, for `CredentialAction::ListSessions`.
    Sessions(Vec<ListedSession>),
    /// The Server made a sign-in link, for `CredentialAction::CreateSignInLink`:
    /// `path` as the Server returned it (it starts with the Server's base
    /// path), `url` the complete link when the Server has a Public URL (it
    /// is shown as it is), `expires` in seconds since the Unix epoch.
    SignInLink {
        /// Where the link is, on the Server's origin.
        path: String,
        /// The complete link, when the Server could make one.
        #[cfg_attr(feature = "json", serde(default))]
        url: Option<String>,
        /// When it stops working.
        expires: u64,
    },
    /// The Databases' names, for `AccessAction::ListDatabases`.
    Databases(Vec<String>),
    /// A User's Access rules, for `AccessAction::ListRules`.
    Rules(Vec<ListedRule>),
    /// The effective Rule set per Database, for `AccessAction::Preview`.
    Preview(Vec<DatabasePreview>),
    /// The paths of the directories a picker search found, for
    /// `AccessAction::BrowseDirectories`; `truncated` when the Server had
    /// more Hits than it returned.
    Directories {
        /// The `path` of every directory Hit.
        paths: Vec<String>,
        /// The result was cut off.
        truncated: bool,
    },
    /// The Databases' definitions, for `ServerDatabaseAction::List`.
    ServerDatabases(Vec<ServerDatabase>),
    /// The Server's Global exclusions, for `ServerDatabaseAction::GetExclude`
    /// and `SetExclude`.
    ServerExclusions(ServerGlobalExclusions),
    /// The Databases' Update status, for `ServerDatabaseAction::Status`.
    ServerDatabaseStatuses(Vec<ServerDatabaseStatus>),
    /// An Update was accepted (202), for `ServerDatabaseAction::TriggerUpdate`.
    UpdateStarted(ServerUpdateState),
    /// A Database's finished Updates, newest first, for
    /// `ServerDatabaseAction::History`.
    ServerUpdateHistory {
        /// The Database.
        name: String,
        /// Its Updates.
        records: Vec<ServerUpdateRecord>,
    },
    /// The Guest access switch, for `GuestAccessAction::Get` and `Set`.
    GuestAccess {
        /// Guest access is on.
        enabled: bool,
        /// The switch is fixed by an environment variable or the seed file.
        locked: bool,
        /// Whether the Guest can see anything yet (`server-info`'s
        /// `guest_has_access`); `None` when the host does not know.
        has_access: Option<bool>,
    },
    /// The Public URL, for `PublicUrlAction::Get` and `Set`.
    PublicUrl {
        /// The address, `None` when unset.
        url: Option<String>,
        /// The seed file or an environment variable fixes it.
        locked: bool,
        /// The Server warns: the address is `http`.
        warning_http: bool,
    },
    /// The Server refused a Database definition with these field problems
    /// (400 `invalid_database` or `invalid_remap_suggestions`).
    Rejected(Vec<ServerFieldProblem>),
}

/// Why an Admin call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum AdminFailure {
    /// The Server could not be reached.
    Unreachable,
    /// There is no API token for the Server, or it was rejected (401).
    NotSignedIn,
    /// The Server refused: the User is not the Admin (403).
    NotAllowed,
    /// A User with that name exists (409 `user_exists`).
    UserExists,
    /// A Database with that name exists (409 `database_exists`).
    DatabaseExists,
    /// The Database has an Update queued or running (409
    /// `update_already_running`).
    UpdateRunning,
    /// The Global exclusions are managed by the seed file or an environment
    /// variable (409 `exclude_managed`).
    ExcludeManaged,
    /// Another create or delete of the Database is running (409
    /// `database_busy`).
    DatabaseBusy,
    /// The Admin cannot be renamed, disabled or deleted (409 `admin_protected`).
    AdminProtected,
    /// The Guest access switch is fixed by the Server's environment or seed
    /// file (409 `locked`).
    GuestAccessLocked,
    /// The Public URL is fixed by the Server's environment or seed file (409
    /// `locked`).
    PublicUrlLocked,
    /// The Server refused the Public URL: not an address (400
    /// `invalid_public_url`, reason `not_a_url`).
    PublicUrlNotAUrl,
    /// The Public URL is not `http` or `https` (reason `scheme`).
    PublicUrlScheme,
    /// The Public URL has a query or fragment (reason `query_or_fragment`).
    PublicUrlQueryOrFragment,
    /// There is no such User (404 on a change).
    NotFound,
    /// The Server did not accept the name or password (400).
    Invalid,
    /// Any other error from the Server.
    ServerError,
}

impl AdminFailure {
    pub(super) fn message(self) -> Message {
        Message::plain(match self {
            AdminFailure::Unreachable => "settings-admin-error-unreachable",
            AdminFailure::NotSignedIn => "settings-admin-error-not-signed-in",
            AdminFailure::NotAllowed => "settings-admin-error-not-allowed",
            AdminFailure::UserExists => "settings-admin-error-user-exists",
            AdminFailure::DatabaseExists => "settings-admin-error-database-exists",
            AdminFailure::UpdateRunning => "settings-admin-error-update-running",
            AdminFailure::ExcludeManaged => "settings-admin-error-exclude-managed",
            AdminFailure::DatabaseBusy => "settings-admin-error-database-busy",
            AdminFailure::AdminProtected => "settings-admin-error-admin-protected",
            AdminFailure::GuestAccessLocked => "settings-admin-error-guest-access-locked",
            AdminFailure::PublicUrlLocked => "settings-admin-error-public-url-locked",
            AdminFailure::PublicUrlNotAUrl => "settings-admin-error-public-url-not-a-url",
            AdminFailure::PublicUrlScheme => "settings-admin-error-public-url-scheme",
            AdminFailure::PublicUrlQueryOrFragment => {
                "settings-admin-error-public-url-query-or-fragment"
            }
            AdminFailure::NotFound => "settings-admin-error-not-found",
            AdminFailure::Invalid => "settings-admin-error-invalid",
            AdminFailure::ServerError => "settings-admin-error-server",
        })
    }
}

/// A User row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AdminUserView {
    /// The User's name.
    pub name: String,
    /// The User is the Admin.
    pub is_admin: bool,
    /// The User cannot sign in.
    pub disabled: bool,
    /// What overwrites each of the User's settings on restart.
    pub managed: ManagedUser,
    /// Why the disabled flag is read-only (`settings-users-managed-seed|env`).
    pub disabled_managed_reason: Option<Message>,
    /// Why the password is read-only (`settings-users-managed-seed|env`).
    pub password_managed_reason: Option<Message>,
    /// Why the User cannot be deleted: the seed creates them again on
    /// restart (`settings-users-exists-managed-seed|env`).
    pub delete_managed_reason: Option<Message>,
    /// The password reset form is available (the password is not managed).
    pub can_reset_password: bool,
    /// The disable / enable switch is available (not for the Admin).
    pub can_disable: bool,
    /// The delete button is available (not for the Admin).
    pub can_delete: bool,
}

/// The Users part of the section, for one Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AdminServerView {
    /// The Server's base URL.
    pub server: String,
    /// The Users, as last listed.
    pub users: Vec<AdminUserView>,
    /// The Users are being listed.
    pub loading: bool,
    /// Why the last call failed or was refused (`settings-admin-error-*`:
    /// `unreachable`, `not-signed-in`, `not-allowed`, `user-exists`, `admin-protected`,
    /// `not-found`, `invalid`, `server`, `name-empty`, `password-empty`).
    pub error: Option<Message>,
    /// The User whose deletion awaits the Admin's confirmation.
    pub pending_delete: Option<String>,
    /// Who the Access rules can be edited for: the Guest first, then the
    /// listed Users.
    pub access_principals: Vec<AccessPrincipal>,
    /// The Guest access switch.
    pub guest_access: GuestAccessView,
    /// The Public URL field.
    pub public_url: PublicUrlView,
    /// The Access rules part.
    pub access: AccessView,
    /// The Databases part.
    pub databases: ServerDatabasesView,
    /// The tokens, sessions and sign-in links part.
    pub credentials: CredentialsView,
}

/// The Admin's "Guest access" switch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct GuestAccessView {
    /// Guest access is on.
    pub enabled: bool,
    /// The switch cannot be changed here.
    pub locked: bool,
    /// Why (`settings-guest-access-locked`).
    pub locked_reason: Option<Message>,
    /// "The Guest can see nothing yet" (`settings-guest-access-no-rules`):
    /// shown while access is on and the Guest has no access.
    pub hint: Option<Message>,
    /// The state has been read from the Server.
    pub loaded: bool,
    /// A call is under way.
    pub loading: bool,
    /// Why the last call failed (`settings-admin-error-*`).
    pub error: Option<Message>,
}

/// The Admin's "Public URL" field (ADR 0017).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct PublicUrlView {
    /// The address as the Server holds it; empty when unset.
    pub url: String,
    /// The field cannot be changed here.
    pub locked: bool,
    /// Why (`settings-public-url-locked`).
    pub locked_reason: Option<Message>,
    /// "Used in links you copy. Leave empty to use the address in your
    /// browser." (`settings-public-url-hint`), always shown under the field.
    pub hint: Message,
    /// "Links over http can't be copied with one click on other machines"
    /// (`settings-public-url-warning-http`), while the address is `http`.
    pub warning: Option<Message>,
    /// The state has been read from the Server.
    pub loaded: bool,
    /// A call is under way.
    pub loading: bool,
    /// A Set is under way: the field and its button wait for the answer, which says "Saving…"
    /// where the status lines are.
    pub saving: bool,
    /// Why the last call failed (`settings-admin-error-*`).
    pub error: Option<Message>,
}

/// The Server administration section; present only for an Admin.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct AdminView {
    /// One entry per administered Server.
    pub servers: Vec<AdminServerView>,
}

#[derive(Default)]
struct ServerState {
    users: Vec<ListedUser>,
    loading: bool,
    error: Option<Message>,
    pending_delete: Option<String>,
    access: AccessState,
    databases: DatabasesState,
    credentials: CredentialsState,
    guest_access: GuestAccessState,
    public_url: PublicUrlState,
}

/// The Public URL field: one Get and one Set at most are open, and a Get that
/// is wanted while a call is open goes out after it.
#[derive(Default)]
struct PublicUrlState {
    url: String,
    locked: bool,
    warning_http: bool,
    loaded: bool,
    error: Option<Message>,
    get_open: bool,
    set_open: bool,
    reread: bool,
    /// The error of a failed Set stays through the Get that follows it.
    keep_error: bool,
}

impl PublicUrlState {
    fn forget_open_calls(&mut self) {
        self.get_open = false;
        self.set_open = false;
        self.reread = false;
    }

    fn loading(&self) -> bool {
        self.get_open || self.set_open
    }

    fn ask_get(&mut self) -> Option<AdminAction> {
        if self.loading() {
            self.reread = true;
            return None;
        }
        self.get_open = true;
        Some(AdminAction::PublicUrl(PublicUrlAction::Get))
    }

    fn ask_set(&mut self, url: &str) -> Option<AdminAction> {
        if self.locked {
            self.error = Some(AdminFailure::PublicUrlLocked.message());
            return None;
        }
        if self.set_open {
            return None;
        }
        self.set_open = true;
        self.error = None;
        self.keep_error = false;
        Some(AdminAction::PublicUrl(PublicUrlAction::Set {
            url: url.trim().to_string(),
        }))
    }

    fn responded(
        &mut self,
        action: &PublicUrlAction,
        result: Result<AdminOutcome, AdminFailure>,
    ) -> Option<AdminAction> {
        let is_set = matches!(action, PublicUrlAction::Set { .. });
        if is_set {
            if !self.set_open {
                return None;
            }
            self.set_open = false;
        } else {
            if !self.get_open {
                return None;
            }
            self.get_open = false;
        }
        match result {
            Ok(AdminOutcome::PublicUrl {
                url,
                locked,
                warning_http,
            }) => {
                self.url = url.unwrap_or_default();
                self.locked = locked;
                self.warning_http = warning_http;
                self.loaded = true;
                if !self.keep_error {
                    self.error = None;
                }
            }
            Err(failure) => {
                self.error = Some(failure.message());
                if is_set {
                    if failure == AdminFailure::PublicUrlLocked {
                        self.locked = true;
                    }
                    // what the Server holds, since the Set did not change it
                    self.reread = true;
                    self.keep_error = true;
                }
            }
            Ok(_) => self.error = Some(AdminFailure::ServerError.message()),
        }
        if !is_set {
            self.keep_error = false;
        }
        if self.reread && !self.loading() {
            self.reread = false;
            return self.ask_get();
        }
        None
    }

    fn view(&self) -> PublicUrlView {
        PublicUrlView {
            url: self.url.clone(),
            locked: self.locked,
            locked_reason: self
                .locked
                .then(|| Message::plain("settings-public-url-locked")),
            hint: Message::plain("settings-public-url-hint"),
            warning: self
                .warning_http
                .then(|| Message::plain("settings-public-url-warning-http")),
            loaded: self.loaded,
            loading: self.loading(),
            saving: self.set_open,
            error: self.error.clone(),
        }
    }
}

#[derive(Default)]
struct GuestAccessState {
    enabled: bool,
    locked: bool,
    has_access: Option<bool>,
    loaded: bool,
    error: Option<Message>,
    /// A Get is open. There is never more than one: the host echoes the call,
    /// so two Gets could not be told apart.
    get_open: bool,
    /// The open Get was overtaken by a Set: its answer is stale.
    get_stale: bool,
    /// The Set that is open (at most one), by what it turns the switch to.
    set_open: Option<bool>,
    /// The state must be read again once no call is open: a Get was wanted
    /// while one was, or a Set failed.
    reread: bool,
    /// The error of a failed Set (or of a click on the locked switch) stays
    /// visible through the one Get that answers next.
    keep_error: bool,
}

impl GuestAccessState {
    fn forget_open_calls(&mut self) {
        self.get_open = false;
        self.get_stale = false;
        self.set_open = None;
        self.reread = false;
    }

    fn loading(&self) -> bool {
        self.get_open || self.set_open.is_some()
    }

    /// Wants a Get: it goes out now, or after the open call's answer.
    fn ask_get(&mut self) -> Option<AdminAction> {
        if self.loading() {
            self.reread = true;
            return None;
        }
        self.get_open = true;
        Some(AdminAction::GuestAccess(GuestAccessAction::Get))
    }

    /// Sends a Set unless one is open; an open Get is overtaken by it.
    fn ask_set(&mut self, enabled: bool) -> Option<AdminAction> {
        if self.set_open.is_some() {
            return None;
        }
        self.get_stale = self.get_open;
        self.set_open = Some(enabled);
        self.error = None;
        self.keep_error = false;
        Some(AdminAction::GuestAccess(GuestAccessAction::Set { enabled }))
    }

    /// Takes the answer to `action`; the Get that is due afterwards, if any.
    fn responded(
        &mut self,
        action: &GuestAccessAction,
        result: Result<AdminOutcome, AdminFailure>,
    ) -> Option<AdminAction> {
        let stale = match action {
            GuestAccessAction::Get => {
                if !self.get_open {
                    return None;
                }
                self.get_open = false;
                std::mem::take(&mut self.get_stale)
            }
            GuestAccessAction::Set { enabled } => {
                if self.set_open != Some(*enabled) {
                    return None;
                }
                self.set_open = None;
                false
            }
        };
        let is_set = matches!(action, GuestAccessAction::Set { .. });
        if !stale {
            match result {
                Ok(AdminOutcome::GuestAccess {
                    enabled,
                    locked,
                    has_access,
                }) => {
                    self.enabled = enabled;
                    self.locked = locked;
                    self.has_access = has_access;
                    self.loaded = true;
                    if !self.keep_error {
                        self.error = None;
                    }
                }
                Err(failure) => {
                    self.error = Some(failure.message());
                    if is_set {
                        if failure == AdminFailure::GuestAccessLocked {
                            self.locked = true;
                        }
                        // what the Server has, since the Set did not change it
                        self.reread = true;
                        self.keep_error = true;
                    }
                }
                Ok(_) => self.error = Some(AdminFailure::ServerError.message()),
            }
            if !is_set {
                // the Get that followed the failed Set (or a click on the
                // locked switch) has been answered: its error was kept
                self.keep_error = false;
            }
        }
        if self.reread && !self.loading() {
            self.reread = false;
            return self.ask_get();
        }
        None
    }

    fn view(&self) -> GuestAccessView {
        GuestAccessView {
            enabled: self.enabled,
            locked: self.locked,
            locked_reason: self
                .locked
                .then(|| Message::plain("settings-guest-access-locked")),
            hint: (self.enabled && self.has_access == Some(false))
                .then(|| Message::plain("settings-guest-access-no-rules")),
            loaded: self.loaded,
            loading: self.loading(),
            error: self.error.clone(),
        }
    }
}

pub(super) struct AdminSection {
    servers: BTreeMap<String, ServerState>,
}

impl AdminSection {
    pub(super) fn new(admin_servers: &[String]) -> AdminSection {
        AdminSection {
            servers: admin_servers
                .iter()
                .map(|s| (s.clone(), ServerState::default()))
                .collect(),
        }
    }

    /// The signed-in User is (or is no longer) the Admin of the Server.
    pub(super) fn set_admin(&mut self, server: &str, is_admin: bool) {
        if is_admin {
            self.servers.entry(server.to_string()).or_default();
        } else {
            self.servers.remove(server);
        }
    }

    /// The Servers whose Global exclusions add field holds text.
    pub(super) fn pending_exclusions(&self) -> impl Iterator<Item = String> {
        self.servers
            .iter()
            .filter(|(_, s)| s.databases.exclusion_typed())
            .map(|(url, _)| url.clone())
    }

    pub(super) fn pending_database_forms(&self) -> impl Iterator<Item = String> {
        self.servers
            .iter()
            .filter(|(_, s)| s.databases.form_has_content())
            .map(|(url, _)| url.clone())
    }

    pub(super) fn pending_access_forms(&self) -> impl Iterator<Item = String> {
        self.servers
            .iter()
            .filter(|(_, s)| s.access.form_has_content())
            .map(|(url, _)| url.clone())
    }

    /// Closes the inline forms with nothing in them.
    pub(super) fn drop_empty_forms(&mut self) {
        for s in self.servers.values_mut() {
            if !s.databases.form_has_content() {
                s.databases.drop_form();
            }
            if !s.access.form_has_content() {
                s.access.drop_form();
            }
        }
    }

    pub(super) fn drop_forms(&mut self) {
        for s in self.servers.values_mut() {
            s.databases.drop_form();
            s.access.drop_form();
        }
    }

    pub(super) fn view(&self) -> Option<AdminView> {
        if self.servers.is_empty() {
            return None;
        }
        Some(AdminView {
            servers: self
                .servers
                .iter()
                .map(|(server, s)| AdminServerView {
                    server: server.clone(),
                    users: s
                        .users
                        .iter()
                        .map(|u| AdminUserView {
                            name: u.name.clone(),
                            is_admin: u.is_admin,
                            disabled: u.disabled,
                            managed: u.managed,
                            disabled_managed_reason: u.managed.disabled.map(ManagedBy::user_reason),
                            password_managed_reason: u.managed.password.map(ManagedBy::user_reason),
                            delete_managed_reason: u
                                .managed
                                .exists
                                .map(ManagedBy::user_exists_reason),
                            can_reset_password: u.managed.password.is_none(),
                            can_disable: !u.is_admin && u.managed.disabled.is_none(),
                            can_delete: !u.is_admin && u.managed.exists.is_none(),
                        })
                        .collect(),
                    loading: s.loading,
                    error: s.error.clone(),
                    pending_delete: s.pending_delete.clone(),
                    access_principals: std::iter::once(AccessPrincipal::Guest)
                        .chain(
                            s.users
                                .iter()
                                .map(|u| AccessPrincipal::User(u.name.clone())),
                        )
                        .collect(),
                    guest_access: s.guest_access.view(),
                    public_url: s.public_url.view(),
                    access: s.access.view(),
                    databases: s.databases.view(),
                    credentials: s.credentials.view(),
                })
                .collect(),
        })
    }

    /// Lists the Users again.
    pub(super) fn list(&mut self, server: &str) -> Option<AdminAction> {
        let state = self.servers.get_mut(server)?;
        state.loading = true;
        Some(AdminAction::ListUsers)
    }

    /// The calls to the Server at `server` that were open got no answer (a
    /// changed certificate comes instead of it): they are forgotten, and
    /// should an answer come anyway, it is ignored.
    pub(super) fn calls_lost(&mut self, server: &str) {
        if let Some(state) = self.servers.get_mut(server) {
            state.guest_access.forget_open_calls();
            state.public_url.forget_open_calls();
        }
    }

    /// Reads the Public URL.
    pub(super) fn public_url_get(&mut self, server: &str) -> Option<AdminAction> {
        let p = &mut self.servers.get_mut(server)?.public_url;
        p.keep_error = false;
        p.ask_get()
    }

    /// Reads it again, when it was read before (the Server's settings changed).
    pub(super) fn public_url_refresh(&mut self, server: &str) -> Option<AdminAction> {
        let p = &mut self.servers.get_mut(server)?.public_url;
        if p.loaded { p.ask_get() } else { None }
    }

    /// Sets the Public URL; refused while it is locked.
    pub(super) fn public_url_set(&mut self, server: &str, url: &str) -> Option<AdminAction> {
        self.servers.get_mut(server)?.public_url.ask_set(url)
    }

    /// Reads the Guest access switch.
    pub(super) fn guest_access_get(&mut self, server: &str) -> Option<AdminAction> {
        let g = &mut self.servers.get_mut(server)?.guest_access;
        g.keep_error = false;
        g.ask_get()
    }

    /// Flips the switch; refused while it is locked.
    pub(super) fn guest_access_set(&mut self, server: &str, enabled: bool) -> Option<AdminAction> {
        let g = &mut self.servers.get_mut(server)?.guest_access;
        if g.locked {
            g.error = Some(AdminFailure::GuestAccessLocked.message());
            g.keep_error = true;
            return None;
        }
        g.ask_set(enabled)
    }

    pub(super) fn create(
        &mut self,
        server: &str,
        name: &str,
        password: Secret,
    ) -> Option<AdminAction> {
        let state = self.servers.get_mut(server)?;
        let name = name.trim();
        if name.is_empty() {
            state.error = Some(Message::plain("settings-admin-error-name-empty"));
            return None;
        }
        if password.expose().is_empty() {
            state.error = Some(Message::plain("settings-admin-error-password-empty"));
            return None;
        }
        state.error = None;
        Some(AdminAction::CreateUser {
            name: name.to_string(),
            password,
        })
    }

    pub(super) fn set_disabled(
        &mut self,
        server: &str,
        name: &str,
        disabled: bool,
    ) -> Option<AdminAction> {
        let state = self.servers.get_mut(server)?;
        if disabled && state.is_admin(name) {
            state.error = Some(AdminFailure::AdminProtected.message());
            return None;
        }
        if let Some(by) = state.managed(name).disabled {
            state.error = Some(by.user_reason());
            return None;
        }
        state.error = None;
        Some(AdminAction::SetDisabled {
            name: name.to_string(),
            disabled,
        })
    }

    pub(super) fn reset_password(
        &mut self,
        server: &str,
        name: &str,
        password: Secret,
    ) -> Option<AdminAction> {
        let state = self.servers.get_mut(server)?;
        if password.expose().is_empty() {
            state.error = Some(Message::plain("settings-admin-error-password-empty"));
            return None;
        }
        if let Some(by) = state.managed(name).password {
            state.error = Some(by.user_reason());
            return None;
        }
        state.error = None;
        Some(AdminAction::ResetPassword {
            name: name.to_string(),
            password,
        })
    }

    pub(super) fn delete_requested(&mut self, server: &str, name: &str) {
        let Some(state) = self.servers.get_mut(server) else {
            return;
        };
        if state.is_admin(name) {
            return;
        }
        match state.managed(name).exists {
            Some(by) => state.error = Some(by.user_exists_reason()),
            None => state.pending_delete = Some(name.to_string()),
        }
    }

    /// The confirmed delete, if one was pending.
    pub(super) fn delete_answered(&mut self, server: &str, confirmed: bool) -> Option<AdminAction> {
        let name = self.servers.get_mut(server)?.pending_delete.take()?;
        confirmed.then_some(AdminAction::DeleteUser { name })
    }

    /// Takes the Server's answer; the calls that should follow (the Users
    /// listed again after a change, the rules after a rule change).
    pub(super) fn responded(
        &mut self,
        server: &str,
        call: &AdminCall,
        result: Result<AdminOutcome, AdminFailure>,
        by_wizard: bool,
    ) -> Vec<AdminAction> {
        if result == Err(AdminFailure::NotSignedIn) {
            // the token is gone or rejected: no longer an Admin of the Server
            self.servers.remove(server);
            return Vec::new();
        }
        let Some(state) = self.servers.get_mut(server) else {
            return Vec::new();
        };
        if let AdminCall::Databases(action) = call {
            // the rule form offers what the Admin's list holds: a Database
            // added since the form listed them (none, on a fresh Server) is
            // there without waiting for the Server's `config_changed` event
            if let Ok(AdminOutcome::ServerDatabases(list)) = &result {
                // (in the Server's order, as `GET /api/v1/databases` lists them)
                let names = list.iter().map(|d| d.spec.name.clone()).collect();
                state.access.set_databases(names);
            }
            return state
                .databases
                .responded(action, result, by_wizard)
                .into_iter()
                .map(AdminAction::Databases)
                .collect();
        }
        if let AdminCall::Credentials(action) = call {
            return state
                .credentials
                .responded(server, action, result)
                .into_iter()
                .map(AdminAction::Credentials)
                .collect();
        }
        if let AdminCall::GuestAccess(action) = call {
            return state
                .guest_access
                .responded(action, result)
                .into_iter()
                .collect();
        }
        if let AdminCall::PublicUrl(action) = call {
            return state
                .public_url
                .responded(action, result)
                .into_iter()
                .collect();
        }
        if let AdminCall::Access(action) = call {
            // a changed Guest rule may change whether the Guest sees anything
            let guest_changed = matches!(
                action,
                AccessAction::AddRule {
                    who: AccessPrincipal::Guest,
                    ..
                } | AccessAction::ReplaceRule {
                    who: AccessPrincipal::Guest,
                    ..
                } | AccessAction::DeleteRule {
                    who: AccessPrincipal::Guest,
                    ..
                }
            ) && matches!(result, Ok(AdminOutcome::Done));
            let mut next: Vec<AdminAction> = state
                .access
                .responded(action, result)
                .into_iter()
                .map(AdminAction::Access)
                .collect();
            if guest_changed {
                next.extend(state.guest_access.ask_get());
            }
            return next;
        }
        if matches!(call, AdminCall::ListUsers) {
            state.loading = false;
        }
        match result {
            Ok(AdminOutcome::Users(users)) => {
                state.users = users;
                // a User who was deleted meanwhile has no sessions and tokens to manage
                let gone = state
                    .credentials
                    .chosen()
                    .is_some_and(|u| !state.users.iter().any(|l| l.name == u));
                if gone {
                    state.credentials.close();
                }
                // the rules of a User selected before the list came
                if let Some(user) = state.access.user().map(str::to_string) {
                    state.access.set_rules_managed(state.managed(&user).rules);
                }
                state.error = None;
                Vec::new()
            }
            Ok(AdminOutcome::Done) => {
                state.error = None;
                vec![AdminAction::ListUsers]
            }
            other => {
                state.error = Some(problem(other));
                Vec::new()
            }
        }
    }

    /// The Databases state of an administered Server.
    pub(super) fn databases(&mut self, server: &str) -> Option<&mut DatabasesState> {
        self.servers.get_mut(server).map(|s| &mut s.databases)
    }

    /// The Databases of an administered Server with their Roots, once listed.
    pub(super) fn listed_roots(&self, server: &str) -> Option<Vec<ServerDatabaseSpec>> {
        self.servers.get(server)?.databases.listed_roots()
    }

    /// The Databases of an administered Server that the seed or the environment defines.
    pub(super) fn managed_names(&self, server: &str) -> Vec<String> {
        self.servers
            .get(server)
            .map(|s| s.databases.managed_names())
            .unwrap_or_default()
    }

    /// The Global exclusions of an administered Server, once read.
    pub(super) fn global_patterns(&self, server: &str) -> Option<Vec<String>> {
        self.servers.get(server)?.databases.global_patterns()
    }

    /// The credentials state of an administered Server.
    pub(super) fn credentials(&mut self, server: &str) -> Option<&mut CredentialsState> {
        self.servers.get_mut(server).map(|s| &mut s.credentials)
    }

    /// The Access rules state of an administered Server.
    pub(super) fn access(&mut self, server: &str) -> Option<&mut AccessState> {
        self.servers.get_mut(server).map(|s| &mut s.access)
    }

    /// What manages the User's settings, as last listed.
    pub(super) fn user_managed(&self, server: &str, name: &str) -> ManagedUser {
        self.servers
            .get(server)
            .map(|s| s.managed(name))
            .unwrap_or_default()
    }

    /// Whether the viewer is the Admin of the Server.
    pub(super) fn is_admin_of(&self, server: &str) -> bool {
        self.servers.contains_key(server)
    }

    /// Whether the Server's User list marks `name` as the Admin.
    pub(super) fn is_admin_user(&self, server: &str, name: &str) -> bool {
        self.servers.get(server).is_some_and(|s| s.is_admin(name))
    }
}

/// The error for an answer that is not the one the call expects: the failure
/// itself, or a Server error for a success of the wrong kind.
pub(super) fn problem(result: Result<AdminOutcome, AdminFailure>) -> Message {
    match result {
        Ok(_) => AdminFailure::ServerError.message(),
        Err(failure) => failure.message(),
    }
}

impl ServerState {
    fn managed(&self, name: &str) -> ManagedUser {
        self.users
            .iter()
            .find(|u| u.name == name)
            .map(|u| u.managed)
            .unwrap_or_default()
    }

    fn is_admin(&self, name: &str) -> bool {
        self.users.iter().any(|u| u.name == name && u.is_admin)
    }
}
