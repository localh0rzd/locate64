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
//! The web's two forms are also reported while they are typed in
//! (`AdminUserFormEdited`, `AdminPasswordFormEdited`): what they hold is
//! pending work.

use super::Secret;
use super::access::{AccessAction, AccessState, AccessView, DatabasePreview, ListedRule};
use super::credentials::{
    CredentialAction, CredentialsState, CredentialsView, ListedSession, ListedToken,
};
use super::field_commit::{Answered, FieldCommit};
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

/// What the Admin typed into the "Add User" form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct NewUserForm {
    /// The name typed.
    pub name: String,
    /// The password typed.
    pub password: Secret,
}

/// What the Admin typed into the "Reset password" form of a User.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct PasswordResetForm {
    /// The User whose form is open.
    pub user: String,
    /// The password typed.
    pub password: Secret,
}

/// A User form the window holds for its host.
trait UserForm: Clone + PartialEq {
    /// Something was typed in.
    fn has_content(&self) -> bool;
    /// The call that sends the form; it says which User it is for.
    fn call(&self) -> AdminCall;
    fn password(&self) -> &Secret;
}

impl UserForm for NewUserForm {
    fn has_content(&self) -> bool {
        !self.name.trim().is_empty() || !self.password.expose().is_empty()
    }

    fn call(&self) -> AdminCall {
        AdminCall::CreateUser {
            name: self.name.trim().to_string(),
        }
    }

    fn password(&self) -> &Secret {
        &self.password
    }
}

impl UserForm for PasswordResetForm {
    fn has_content(&self) -> bool {
        !self.password.expose().is_empty()
    }

    fn call(&self) -> AdminCall {
        AdminCall::ResetPassword {
            name: self.user.clone(),
        }
    }

    fn password(&self) -> &Secret {
        &self.password
    }
}

/// A call a form was sent with, not answered yet: at most one per User.
struct OpenCall {
    call: AdminCall,
    /// The password it carries; forgotten when the form is closed.
    sent: Option<Secret>,
    /// The form's newer text was submitted meanwhile: it goes after the answer.
    asked: bool,
}

/// A User form, why it was last refused, and its calls on the way.
struct HeldForm<F> {
    form: Option<F>,
    error: Option<Message>,
    open: Vec<OpenCall>,
}

impl<F> Default for HeldForm<F> {
    fn default() -> Self {
        HeldForm {
            form: None,
            error: None,
            open: Vec::new(),
        }
    }
}

/// What an answer means for a form.
#[derive(PartialEq, Eq)]
enum FormAnswer {
    /// The section's: not the form's call, or not about what it holds now.
    Section,
    /// The form's refusal, said at the form.
    Refused,
    /// The newer text, submitted meanwhile, is to be sent.
    SendNewer,
}

impl<F: UserForm> HeldForm<F> {
    /// The form changed; `None` when it was closed.
    fn edited(&mut self, form: Option<F>) {
        // the same form reported again: what was asked for still stands
        if self.form == form {
            return;
        }
        let Some(form) = form else {
            return self.close();
        };
        // the reason goes with the text
        if !form.has_content() {
            self.error = None;
        }
        // what was submitted is no longer what the form holds
        for o in &mut self.open {
            o.asked = false;
        }
        self.form = Some(form);
    }

    fn has_content(&self) -> bool {
        self.form.as_ref().is_some_and(F::has_content)
    }

    fn close(&mut self) {
        self.form = None;
        self.error = None;
        for o in &mut self.open {
            o.sent = None;
            o.asked = false;
        }
    }

    fn drop_empty(&mut self) {
        if !self.has_content() {
            self.close();
        }
    }

    /// The form's call that is on its way, if one is.
    fn open_call(&self) -> Option<AdminCall> {
        let call = self.form.as_ref()?.call();
        self.open.iter().any(|o| o.call == call).then_some(call)
    }

    /// `call` is to be sent with `password`: whether it goes out now. While
    /// the form's call for that User is open, a newer password waits for the
    /// answer and the same one is not sent twice.
    fn submitted(&mut self, call: AdminCall, password: &Secret) -> bool {
        let of_form = self
            .form
            .as_ref()
            .is_some_and(|f| f.call() == call && f.password() == password);
        if !of_form {
            return true;
        }
        self.error = None;
        if let Some(o) = self.open.iter_mut().find(|o| o.call == call) {
            o.asked = o.sent.as_ref() != Some(password);
            return false;
        }
        self.open.push(OpenCall {
            call,
            sent: Some(password.clone()),
            asked: false,
        });
        true
    }

    /// Takes the reason, when there is a form to say it at.
    fn refused(&mut self, reason: &Message) -> bool {
        if self.form.is_some() {
            self.error = Some(reason.clone());
        }
        self.form.is_some()
    }

    fn answered(
        &mut self,
        call: &AdminCall,
        result: &Result<AdminOutcome, AdminFailure>,
    ) -> FormAnswer {
        let Some(i) = self.open.iter().position(|o| o.call == *call) else {
            return FormAnswer::Section;
        };
        let answered = self.open.remove(i);
        let Some(form) = self.form.as_ref().filter(|f| f.call() == *call) else {
            return FormAnswer::Section;
        };
        if answered.sent.as_ref() == Some(form.password()) {
            if matches!(result, Ok(AdminOutcome::Done)) {
                self.close();
                return FormAnswer::Section;
            }
            self.error = Some(problem(result.clone()));
            FormAnswer::Refused
        } else if answered.asked {
            FormAnswer::SendNewer
        } else {
            FormAnswer::Section
        }
    }

    /// The calls that were open get no answer.
    fn calls_lost(&mut self) {
        self.open.clear();
    }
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
    /// The "Add User" form, as the host last reported it.
    pub new_user: Option<NewUserForm>,
    /// Why it was refused (`settings-admin-error-*`).
    pub new_user_error: Option<Message>,
    /// The open "Reset password" form, as the host last reported it.
    pub password_reset: Option<PasswordResetForm>,
    /// Why it was refused (`settings-admin-error-*`).
    pub password_reset_error: Option<Message>,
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
    /// What the field shows: the text typed or on its way, else `url`.
    pub text: String,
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
    new_user: HeldForm<NewUserForm>,
    password_reset: HeldForm<PasswordResetForm>,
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
    /// The field: at most one Set is open.
    field: FieldCommit<String>,
    /// The last Set failed and no later commit replaces it.
    set_failed: bool,
    /// A Set failed and the Server has not been read since: it may have taken
    /// the address, so `url` may not be what it holds.
    url_unknown: bool,
    reread: bool,
    /// The error of a failed Set stays through the Get that follows it.
    keep_error: bool,
    /// A Set started while the open Get was: its answer may be the old one.
    get_stale: bool,
}

impl PublicUrlState {
    fn forget_open_calls(&mut self) {
        self.get_open = false;
        self.url_unknown |= self.field.sent().is_some();
        self.field.lost();
        self.reread = false;
        self.get_stale = false;
    }

    fn loading(&self) -> bool {
        self.get_open || self.field.sent().is_some()
    }

    /// What the Server holds, or is about to.
    fn held(&self) -> &str {
        self.field.on_the_way().unwrap_or(&self.url)
    }

    fn differs(&self, text: &str) -> bool {
        let unknown = self.url_unknown && self.field.on_the_way().is_none();
        unknown || text.trim() != self.held()
    }

    fn is_pending(&self) -> bool {
        self.field.typed().is_some_and(|t| self.differs(t))
    }

    fn discard(&mut self) {
        self.field.drop_typed();
        self.error = None;
    }

    /// The field was committed: the Set to send now, if any.
    fn commit(&mut self, url: &str) -> Option<AdminAction> {
        if !self.field.needs_commit(&url.to_string()) {
            return None;
        }
        self.submit(url)
    }

    /// The footer's Save: commits the typed text, again if it failed.
    fn save(&mut self) -> Option<AdminAction> {
        let text = self.field.typed()?.clone();
        self.submit(&text)
    }

    fn submit(&mut self, url: &str) -> Option<AdminAction> {
        if !self.differs(url) {
            self.discard();
            return None;
        }
        if self.locked {
            self.discard();
            self.error = Some(AdminFailure::PublicUrlLocked.message());
            return None;
        }
        self.field.drop_typed();
        let url = url.trim().to_string();
        if self.field.sent().is_some() {
            self.field.queue(url);
            return None;
        }
        Some(self.send(url))
    }

    fn ask_get(&mut self) -> Option<AdminAction> {
        if self.loading() {
            self.reread = true;
            return None;
        }
        self.get_open = true;
        Some(AdminAction::PublicUrl(PublicUrlAction::Get))
    }

    fn send(&mut self, url: String) -> AdminAction {
        self.field.start(url.clone());
        self.error = None;
        self.keep_error = false;
        self.get_stale = self.get_open;
        AdminAction::PublicUrl(PublicUrlAction::Set { url })
    }

    fn responded(
        &mut self,
        action: &PublicUrlAction,
        result: Result<AdminOutcome, AdminFailure>,
    ) -> Option<AdminAction> {
        let is_set = matches!(action, PublicUrlAction::Set { .. });
        let ok = matches!(result, Ok(AdminOutcome::PublicUrl { .. }));
        let mut answered = None;
        if is_set {
            answered = Some(self.field.answered(ok)?);
            self.url_unknown = !ok;
        } else {
            if !self.get_open {
                return None;
            }
            self.get_open = false;
            if std::mem::take(&mut self.get_stale) {
                self.reread = false;
                return self.ask_get();
            }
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
                self.url_unknown = false;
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
            let url = &self.url;
            if self.field.settle(|typed| typed == url) {
                // the Set that was not answered did arrive
                self.error = None;
            }
        }
        if let Some(answered) = answered {
            self.set_failed = matches!(answered, Answered::Failed(_));
            // what was committed meanwhile is sent now; else what failed is
            // in the field again
            match answered {
                // after a failure the Server may hold either address
                Answered::Next(url) if !ok || url != self.url => {
                    if !self.locked {
                        return Some(self.send(url));
                    }
                    if url != self.url {
                        self.field.restore(url);
                        self.set_failed = true;
                    }
                }
                Answered::Failed(url) => self.field.restore(url),
                _ => {}
            }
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
            text: self.field.shown().unwrap_or(&self.url).clone(),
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

    /// The (Server, Database) pairs whose edited suggested Remap rules are
    /// pending.
    pub(super) fn pending_remap_suggestions(&self) -> impl Iterator<Item = (String, String)> {
        self.servers.iter().flat_map(|(url, s)| {
            s.databases
                .pending_remaps()
                .map(move |name| (url.clone(), name.clone()))
        })
    }

    pub(super) fn remap_suggestions_pending(&self, server: &str, database: &str) -> bool {
        self.servers
            .get(server)
            .is_some_and(|s| s.databases.remap_pending(database))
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
            s.databases.drop_empty_remaps();
            s.new_user.drop_empty();
            s.password_reset.drop_empty();
        }
    }

    pub(super) fn drop_forms(&mut self) {
        for s in self.servers.values_mut() {
            s.databases.drop_form();
            s.databases.drop_remaps();
            s.access.drop_form();
            s.new_user.close();
            s.password_reset.close();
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
                    new_user: s.new_user.form.clone(),
                    new_user_error: s.new_user.error.clone(),
                    password_reset: s.password_reset.form.clone(),
                    password_reset_error: s.password_reset.error.clone(),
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
            state.databases.calls_lost();
            state.access.calls_lost();
            state.new_user.calls_lost();
            state.password_reset.calls_lost();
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

    /// The Public URL field was typed in.
    pub(super) fn public_url_edited(&mut self, server: &str, url: String) {
        if let Some(s) = self.servers.get_mut(server) {
            s.public_url.field.edit(url);
        }
    }

    /// The field was committed: the Set to send now, if any (none while the
    /// field is locked).
    pub(super) fn public_url_set(&mut self, server: &str, url: &str) -> Option<AdminAction> {
        self.servers.get_mut(server)?.public_url.commit(url)
    }

    /// The footer's Save of the typed address.
    pub(super) fn public_url_save(&mut self, server: &str) -> Option<AdminAction> {
        self.servers.get_mut(server)?.public_url.save()
    }

    pub(super) fn public_url_discard(&mut self, server: &str) {
        if let Some(s) = self.servers.get_mut(server) {
            s.public_url.discard();
        }
    }

    /// The Servers whose Public URL field holds text that is not sent.
    pub(super) fn pending_public_urls(&self) -> impl Iterator<Item = String> {
        self.servers
            .iter()
            .filter(|(_, s)| s.public_url.is_pending())
            .map(|(url, _)| url.clone())
    }

    /// The Server's Public URL field holds typed text.
    pub(super) fn public_url_typed(&self, server: &str) -> bool {
        self.servers
            .get(server)
            .is_some_and(|s| s.public_url.field.typed().is_some())
    }

    /// A Set of a Public URL is open.
    pub(super) fn public_url_saving(&self) -> bool {
        self.servers
            .values()
            .any(|s| s.public_url.field.sent().is_some())
    }

    /// A Set of the Server's Public URL is open or queued.
    pub(super) fn public_url_on_the_way(&self, server: &str) -> bool {
        self.servers
            .get(server)
            .is_some_and(|s| s.public_url.field.on_the_way().is_some())
    }

    /// Whether the last Set of the Server's Public URL failed and nothing
    /// replaces it. `None` when nothing is held about the Server (any more).
    pub(super) fn public_url_failed(&self, server: &str) -> Option<bool> {
        self.servers.get(server).map(|s| s.public_url.set_failed)
    }

    /// The Servers with a Public URL committed and not yet sent.
    pub(super) fn queued_public_urls(&self) -> impl Iterator<Item = String> {
        self.servers
            .iter()
            .filter(|(_, s)| s.public_url.field.queued().is_some())
            .map(|(url, _)| url.clone())
    }

    pub(super) fn drop_queued_public_urls(&mut self) {
        for s in self.servers.values_mut() {
            s.public_url.field.take_queued();
        }
    }

    /// The window went: what was typed in it is gone.
    pub(super) fn drop_typed_public_urls(&mut self) {
        for s in self.servers.values_mut() {
            s.public_url.discard();
        }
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

    /// The "Add User" form changed; `None` when it was closed.
    pub(super) fn new_user_edited(&mut self, server: &str, form: Option<NewUserForm>) {
        if let Some(s) = self.servers.get_mut(server) {
            s.new_user.edited(form);
        }
    }

    /// The "Reset password" form changed; `None` when it was closed.
    pub(super) fn password_reset_edited(&mut self, server: &str, form: Option<PasswordResetForm>) {
        if let Some(s) = self.servers.get_mut(server) {
            s.password_reset.edited(form);
        }
    }

    /// The Servers whose "Add User" form holds text.
    pub(super) fn pending_new_users(&self) -> impl Iterator<Item = String> {
        self.servers
            .iter()
            .filter(|(_, s)| s.new_user.has_content())
            .map(|(url, _)| url.clone())
    }

    /// The Servers and Users with a password typed for a reset.
    pub(super) fn pending_password_resets(&self) -> impl Iterator<Item = (String, String)> {
        self.servers.iter().filter_map(|(url, s)| {
            let form = s.password_reset.form.as_ref().filter(|f| f.has_content())?;
            Some((url.clone(), form.user.clone()))
        })
    }

    /// Submits the "Add User" form, or closes it when it is empty: the call to
    /// send, and the one whose answer a close waits for (the one open already,
    /// if there is one). A refused form stays.
    pub(super) fn submit_new_user(
        &mut self,
        server: &str,
    ) -> (Option<AdminAction>, Option<AdminCall>) {
        self.submit_user_form(
            server,
            |s| &mut s.new_user,
            |admin, f| admin.create(server, &f.name, f.password),
        )
    }

    /// The same for the "Reset password" form.
    pub(super) fn submit_password_reset(
        &mut self,
        server: &str,
    ) -> (Option<AdminAction>, Option<AdminCall>) {
        self.submit_user_form(
            server,
            |s| &mut s.password_reset,
            |admin, f| admin.reset_password(server, &f.user, f.password),
        )
    }

    fn submit_user_form<F: UserForm>(
        &mut self,
        server: &str,
        held: fn(&mut ServerState) -> &mut HeldForm<F>,
        send: impl FnOnce(&mut Self, F) -> Option<AdminAction>,
    ) -> (Option<AdminAction>, Option<AdminCall>) {
        let Some(state) = self.servers.get_mut(server) else {
            return (None, None);
        };
        held(state).drop_empty();
        let Some(form) = held(state).form.clone() else {
            return (None, None);
        };
        let action = send(self, form);
        let wait = self
            .servers
            .get_mut(server)
            .and_then(|s| held(s).open_call());
        (action, wait)
    }

    /// A User form sent `call` (or its newer text, just now) and has no answer.
    pub(super) fn user_form_call_open(&self, server: &str, call: &AdminCall) -> bool {
        self.servers.get(server).is_some_and(|s| {
            let new_user = s.new_user.open.iter();
            new_user
                .chain(&s.password_reset.open)
                .any(|o| o.call == *call)
        })
    }

    pub(super) fn drop_new_user(&mut self, server: &str) {
        if let Some(s) = self.servers.get_mut(server) {
            s.new_user.close();
        }
    }

    pub(super) fn drop_password_reset(&mut self, server: &str) {
        if let Some(s) = self.servers.get_mut(server) {
            s.password_reset.close();
        }
    }

    pub(super) fn create(
        &mut self,
        server: &str,
        name: &str,
        password: Secret,
    ) -> Option<AdminAction> {
        let state = self.servers.get_mut(server)?;
        let name = name.trim();
        let missing = if name.is_empty() {
            Some("settings-admin-error-name-empty")
        } else if password.expose().is_empty() {
            Some("settings-admin-error-password-empty")
        } else {
            None
        };
        if let Some(id) = missing {
            let reason = Message::plain(id);
            state.error = (!state.new_user.refused(&reason)).then_some(reason);
            return None;
        }
        let action = AdminAction::CreateUser {
            name: name.to_string(),
            password,
        };
        state.error = None;
        let send = match &action {
            AdminAction::CreateUser { password, .. } => {
                state.new_user.submitted(action.call(), password)
            }
            _ => true,
        };
        send.then_some(action)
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
        let refusal = if password.expose().is_empty() {
            Some(Message::plain("settings-admin-error-password-empty"))
        } else {
            state.managed(name).password.map(ManagedBy::user_reason)
        };
        if let Some(reason) = refusal {
            state.error = (!state.password_reset.refused(&reason)).then_some(reason);
            return None;
        }
        let action = AdminAction::ResetPassword {
            name: name.to_string(),
            password,
        };
        state.error = None;
        let send = match &action {
            AdminAction::ResetPassword { password, .. } => {
                state.password_reset.submitted(action.call(), password)
            }
            _ => true,
        };
        send.then_some(action)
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
        // each form is sent with its own kind of call
        let new_user = state.new_user.answered(call, &result);
        let reset = state.password_reset.answered(call, &result);
        let at_form = [&new_user, &reset]
            .iter()
            .any(|a| **a != FormAnswer::Section);
        let mut next = match result {
            Ok(AdminOutcome::Users(users)) => {
                state.users = users;
                let gone = state
                    .password_reset
                    .form
                    .as_ref()
                    .is_some_and(|f| !state.users.iter().any(|u| u.name == f.user));
                if gone {
                    state.password_reset.close();
                }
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
                state.error = (!at_form).then(|| problem(other));
                Vec::new()
            }
        };
        if new_user == FormAnswer::SendNewer {
            next.extend(self.submit_new_user(server).0);
        }
        if reset == FormAnswer::SendNewer {
            next.extend(self.submit_password_reset(server).0);
        }
        next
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
