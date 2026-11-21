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
use crate::message::Message;
use std::collections::BTreeMap;

/// A User as the Server lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedUser {
    /// The User's name.
    pub name: String,
    /// The User is the Admin.
    pub is_admin: bool,
    /// The User cannot sign in.
    pub disabled: bool,
}

/// One call to the Server's Admin endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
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
        }
    }
}

/// An [`AdminAction`] as echoed in `AdminResponded`: the same call, without
/// the password.
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

/// What a successful Admin call returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminOutcome {
    /// The Users, for `ListUsers`.
    Users(Vec<ListedUser>),
    /// The change was made.
    Done,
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
}

/// Why an Admin call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminFailure {
    /// The Server could not be reached.
    Unreachable,
    /// There is no API token for the Server, or it was rejected (401).
    NotSignedIn,
    /// The Server refused: the User is not the Admin (403).
    NotAllowed,
    /// A User with that name exists (409 `user_exists`).
    UserExists,
    /// The Admin cannot be renamed, disabled or deleted (409 `admin_protected`).
    AdminProtected,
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
            AdminFailure::AdminProtected => "settings-admin-error-admin-protected",
            AdminFailure::NotFound => "settings-admin-error-not-found",
            AdminFailure::Invalid => "settings-admin-error-invalid",
            AdminFailure::ServerError => "settings-admin-error-server",
        })
    }
}

/// A User row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminUserView {
    /// The User's name.
    pub name: String,
    /// The User is the Admin.
    pub is_admin: bool,
    /// The User cannot sign in.
    pub disabled: bool,
    /// The disable / enable switch is available (not for the Admin).
    pub can_disable: bool,
    /// The delete button is available (not for the Admin).
    pub can_delete: bool,
}

/// The Users part of the section, for one Server.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// The Access rules part.
    pub access: AccessView,
}

/// The Server administration section; present only for an Admin.
#[derive(Clone, Debug, PartialEq, Eq)]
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
                            can_disable: !u.is_admin,
                            can_delete: !u.is_admin,
                        })
                        .collect(),
                    loading: s.loading,
                    error: s.error.clone(),
                    pending_delete: s.pending_delete.clone(),
                    access: s.access.view(),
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
        state.error = None;
        Some(AdminAction::ResetPassword {
            name: name.to_string(),
            password,
        })
    }

    pub(super) fn delete_requested(&mut self, server: &str, name: &str) {
        if let Some(state) = self.servers.get_mut(server)
            && !state.is_admin(name)
        {
            state.pending_delete = Some(name.to_string());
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
    ) -> Vec<AdminAction> {
        if result == Err(AdminFailure::NotSignedIn) {
            // the token is gone or rejected: no longer an Admin of the Server
            self.servers.remove(server);
            return Vec::new();
        }
        let Some(state) = self.servers.get_mut(server) else {
            return Vec::new();
        };
        if let AdminCall::Access(action) = call {
            return state
                .access
                .responded(action, result)
                .into_iter()
                .map(AdminAction::Access)
                .collect();
        }
        if matches!(call, AdminCall::ListUsers) {
            state.loading = false;
        }
        match result {
            Ok(AdminOutcome::Users(users)) => {
                state.users = users;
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

    /// The Access rules state of an administered Server.
    pub(super) fn access(&mut self, server: &str) -> Option<&mut AccessState> {
        self.servers.get_mut(server).map(|s| &mut s.access)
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
    fn is_admin(&self, name: &str) -> bool {
        self.users.iter().any(|u| u.name == name && u.is_admin)
    }
}
