//! The Admin → Users part of the Settings window as flat lines (one list for
//! every administered Server), and what each control on them does: a model
//! event, or an edit of a form that the window keeps (the add form, a
//! password reset). The window decides nothing: what may be disabled, deleted
//! or reset, and every error, comes from the model's view.

use crate::format::{message_text, user_delete_prompt};
use crate::settings_admin_rows::server_of;
use locate64_core::settings_window::{
    AdminCall, AdminUserView, Secret, SettingsWindowEvent as Ev, ViewState,
};
use std::collections::{BTreeMap, HashSet};

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserKind {
    /// A Server's title, Refresh and the section's error.
    Server = 0,
    /// A User: name, badges and the "⋯" menu.
    User = 1,
    /// "Delete this User?" with its answers.
    DeleteConfirm = 2,
    /// A User's new-password field.
    Reset = 3,
    /// The add form's name field.
    AddName = 4,
    /// The add form's password field and its button.
    AddPassword = 5,
}

/// What a line stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserRow {
    Server,
    User(String),
    DeleteConfirm(String),
    Reset(String),
    AddName,
    AddPassword,
}

/// A line and the Server it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRef {
    pub server: String,
    pub row: UserRow,
}

/// The text of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserLine {
    pub kind: UserKind,
    /// The User's name (User line), the Server's URL (Server line), or the
    /// field's content (Reset, AddName, AddPassword); empty on DeleteConfirm.
    pub text: String,
    /// On a User line: the User is the Admin (the "Admin" badge).
    pub is_admin: bool,
    /// Why a control is read-only (the seed file or an environment variable).
    pub reason: String,
    /// The Server line's last failure or refusal; on a Reset or AddName line, the one the
    /// form's own submit got (an error from before it was opened is not shown there).
    pub error: String,
    /// On a Server line: its Users are being listed.
    pub busy: bool,
    /// On a User line: the User is disabled (the switch is on).
    pub disabled: bool,
    /// The question of a confirmation.
    pub prompt: String,
    /// On a User line: the Disabled switch is shown (not for the Admin);
    /// it is read-only unless `can_disable`.
    pub show_disable: bool,
    /// On a User line: the Delete button is shown (not for the Admin);
    /// it is greyed unless `can_delete`.
    pub show_delete: bool,
    pub can_disable: bool,
    pub can_delete: bool,
    pub can_reset: bool,
    /// On an AddName line: the add form is open (its dialog is shown).
    pub open: bool,
}

fn line(kind: UserKind) -> UserLine {
    UserLine {
        kind,
        text: String::new(),
        is_admin: false,
        reason: String::new(),
        error: String::new(),
        busy: false,
        disabled: false,
        prompt: String::new(),
        show_disable: false,
        show_delete: false,
        can_disable: false,
        can_delete: false,
        can_reset: false,
        open: false,
    }
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserAct {
    /// The text of the field was edited.
    Edited(String),
    /// Refresh the Server's Users.
    Refresh,
    /// The add form's button, or the reset form's.
    Submit,
    /// The disable / enable switch was set (`true` = disabled).
    SetDisabled(bool),
    /// A User's Delete.
    Delete,
    /// The question of a confirmation was answered yes.
    Confirm,
    /// The question of a confirmation was answered no.
    Keep,
    /// A User's "Reset password".
    OpenReset,
    /// Close the reset form, or the add form.
    Cancel,
    /// The Server line's "Add User".
    OpenAdd,
    /// A User's "Sessions and tokens…": their dialog.
    OpenCredentials,
}

/// A Server's add form.
#[derive(Debug, Default)]
struct AddForm {
    name: String,
    password: String,
    /// The form's dialog is up.
    open: bool,
    /// The name sent, until it shows in the list or the call is refused.
    submitted: Option<String>,
}

/// The open password reset.
#[derive(Debug)]
struct ResetForm {
    server: String,
    name: String,
    /// The new password typed so far.
    typed: String,
}

/// What the Users part keeps between renders: each Server's add form, the
/// open password reset, and the Servers already asked for their Users.
#[derive(Debug, Default)]
pub struct UsersUi {
    add: BTreeMap<String, AddForm>,
    reset: Option<ResetForm>,
    requested: HashSet<String>,
    /// Per Server, the error it already had when a form was opened: not that form's own.
    old_error: BTreeMap<String, String>,
}

fn user_of<'a>(view: &'a ViewState, server: &str, name: &str) -> Option<&'a AdminUserView> {
    server_of(view, server)?
        .users
        .iter()
        .find(|u| u.name == name)
}

impl UsersUi {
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
            .map(|server| Ev::AdminUsersRequested {
                server: server.to_string(),
            })
            .collect()
    }

    /// Lets go of what the view no longer has, and finishes what the model
    /// answered: a listed new User empties the add form; a refused add or
    /// reset keeps what was typed; a reset that went through closes (see `observe`).
    fn settle(&mut self, view: &ViewState) {
        self.add.retain(|server, form| {
            let Some(s) = server_of(view, server) else {
                return false;
            };
            if let Some(name) = &form.submitted {
                if s.error.is_some() {
                    form.submitted = None;
                } else if s.users.iter().any(|u| u.name == *name) {
                    *form = AddForm::default();
                }
            }
            true
        });
        if let Some(reset) = &self.reset {
            let can =
                user_of(view, &reset.server, &reset.name).is_some_and(|u| u.can_reset_password);
            if !can {
                self.reset = None;
            }
        }
    }

    /// An event is on its way to the model: a password reset the Server
    /// accepted closes its form (a refused or failed one keeps it open).
    pub fn observe(&mut self, event: &Ev) {
        if let Ev::AdminResponded {
            server,
            call: AdminCall::ResetPassword { name },
            result: Ok(_),
        } = event
            && self
                .reset
                .as_ref()
                .is_some_and(|r| r.server == *server && r.name == *name)
        {
            self.reset = None;
        }
    }

    /// The lines of every administered Server, in display order.
    pub fn lines(&mut self, view: &ViewState) -> Vec<(UserRef, UserLine)> {
        self.settle(view);
        let mut out = Vec::new();
        for s in view.admin.iter().flat_map(|a| &a.servers) {
            let error = s.error.as_ref().map(message_text).unwrap_or_default();
            let credentials_error = match (&s.credentials.user, &s.credentials.error) {
                (None, Some(e)) => message_text(e),
                _ => String::new(),
            };
            // an error that changed or went away since the form opened is the form's own
            if self
                .old_error
                .get(&s.server)
                .is_some_and(|old| *old != error)
            {
                self.old_error.remove(&s.server);
            }
            let form_error = if self.old_error.contains_key(&s.server) {
                String::new()
            } else {
                error.clone()
            };
            let mut push = |row: UserRow, l: UserLine| {
                out.push((
                    UserRef {
                        server: s.server.clone(),
                        row,
                    },
                    l,
                ))
            };
            push(
                UserRow::Server,
                UserLine {
                    text: s.server.clone(),
                    error: if error.is_empty() {
                        // a Revoke, End or Sign-in link that failed after its dialog was closed
                        credentials_error
                    } else {
                        error
                    },
                    busy: s.loading,
                    ..line(UserKind::Server)
                },
            );
            for u in &s.users {
                let mut reasons: Vec<String> = Vec::new();
                for reason in [
                    &u.disabled_managed_reason,
                    &u.password_managed_reason,
                    &u.delete_managed_reason,
                ]
                .into_iter()
                .flatten()
                {
                    let text = message_text(reason);
                    if !reasons.contains(&text) {
                        reasons.push(text);
                    }
                }
                push(
                    UserRow::User(u.name.clone()),
                    UserLine {
                        text: u.name.clone(),
                        is_admin: u.is_admin,
                        reason: reasons.join(" "),
                        disabled: u.disabled,
                        show_disable: !u.is_admin,
                        show_delete: !u.is_admin,
                        can_disable: u.can_disable,
                        can_delete: u.can_delete,
                        can_reset: u.can_reset_password,
                        ..line(UserKind::User)
                    },
                );
                if s.pending_delete.as_deref() == Some(u.name.as_str()) {
                    push(
                        UserRow::DeleteConfirm(u.name.clone()),
                        UserLine {
                            prompt: user_delete_prompt(&u.name),
                            ..line(UserKind::DeleteConfirm)
                        },
                    );
                }
                if let Some(reset) = self
                    .reset
                    .as_ref()
                    .filter(|r| r.server == s.server && r.name == u.name)
                {
                    push(
                        UserRow::Reset(u.name.clone()),
                        UserLine {
                            text: reset.typed.clone(),
                            error: form_error.clone(),
                            ..line(UserKind::Reset)
                        },
                    );
                }
            }
            let (name, password, open) = self
                .add
                .get(&s.server)
                .map(|f| (f.name.clone(), f.password.clone(), f.open))
                .unwrap_or_default();
            push(
                UserRow::AddName,
                UserLine {
                    text: name,
                    open,
                    error: form_error,
                    ..line(UserKind::AddName)
                },
            );
            push(
                UserRow::AddPassword,
                UserLine {
                    text: password,
                    ..line(UserKind::AddPassword)
                },
            );
        }
        out
    }

    /// A form opens: the error the Server shows now is not the form's.
    fn note_old_error(&mut self, view: &ViewState, server: &str) {
        let error = server_of(view, server).and_then(|s| s.error.as_ref().map(message_text));
        match error {
            Some(error) if !error.is_empty() => {
                self.old_error.insert(server.to_string(), error);
            }
            _ => {
                self.old_error.remove(server);
            }
        }
    }

    /// What the control `act` on the line `target` does; the model event it
    /// stands for, if it sends one.
    pub fn act(&mut self, target: &UserRef, act: UserAct, view: &ViewState) -> Option<Ev> {
        let server = target.server.clone();
        if act == UserAct::Submit {
            // whatever the Server says from now on is the form's own
            self.old_error.remove(&server);
        }
        match (&target.row, act) {
            (UserRow::Server, UserAct::Refresh) => Some(Ev::AdminUsersRequested { server }),
            (UserRow::Server, UserAct::OpenAdd) => {
                self.note_old_error(view, &server);
                self.add.entry(server).or_default().open = true;
                None
            }
            (UserRow::AddName | UserRow::AddPassword, UserAct::Cancel) => {
                self.add.remove(&server);
                None
            }
            (UserRow::AddName, UserAct::Edited(t)) => {
                self.add.entry(server).or_default().name = t;
                None
            }
            (UserRow::AddPassword, UserAct::Edited(t)) => {
                self.add.entry(server).or_default().password = t;
                None
            }
            (UserRow::AddPassword, UserAct::Submit) => {
                let form = self.add.entry(server.clone()).or_default();
                let trimmed = form.name.trim().to_string();
                let listed = user_of(view, &server, &trimmed).is_some();
                // an existing name stays in the field: the Server refuses it
                form.submitted = (!listed).then_some(trimmed);
                Some(Ev::AdminUserCreateRequested {
                    server,
                    name: form.name.clone(),
                    password: Secret::new(form.password.clone()),
                })
            }
            (UserRow::User(name), UserAct::SetDisabled(disabled)) => {
                Some(Ev::AdminUserDisabledSet {
                    server,
                    name: name.clone(),
                    disabled,
                })
            }
            (UserRow::User(name), UserAct::Delete) => Some(Ev::AdminUserDeleteRequested {
                server,
                name: name.clone(),
            }),
            (UserRow::User(name), UserAct::OpenReset) => {
                if user_of(view, &server, name).is_some_and(|u| u.can_reset_password) {
                    self.note_old_error(view, &server);
                    self.reset = Some(ResetForm {
                        server,
                        name: name.clone(),
                        typed: String::new(),
                    });
                }
                None
            }
            (UserRow::User(name), UserAct::OpenCredentials) => {
                Some(Ev::AdminCredentialsRequested {
                    server,
                    user: name.clone(),
                })
            }
            (UserRow::DeleteConfirm(_), UserAct::Confirm) => {
                Some(Ev::AdminUserDeleteConfirmed { server })
            }
            (UserRow::DeleteConfirm(_), UserAct::Keep) => {
                Some(Ev::AdminUserDeleteCancelled { server })
            }
            (UserRow::Reset(name), act) => {
                let reset = self.reset.as_mut()?;
                if reset.server != server || reset.name != *name {
                    return None;
                }
                match act {
                    UserAct::Edited(t) => {
                        reset.typed = t;
                        None
                    }
                    UserAct::Submit => Some(Ev::AdminPasswordResetRequested {
                        server,
                        name: name.clone(),
                        password: Secret::new(reset.typed.clone()),
                    }),
                    UserAct::Cancel => {
                        self.reset = None;
                        None
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
