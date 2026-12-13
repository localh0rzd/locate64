//! The questions and small forms of the Settings window. Each is a modal
//! dialog (Slint's `Dialog`, so the buttons follow the platform's order), not
//! a row: the rows' and the model's own state ("delete this User?", "remove
//! this Database?", an open password reset ...) says what to ask, and this
//! picks the one to show now. It decides nothing else: what each button does
//! is the same event or row action it always was, mapped from [`PromptKey`]
//! and [`Answer`] by [`outcome`]; the window only carries the outcome out.
//!
//! The destructive button names its action ("Delete User"), never "OK";
//! Cancel (and Esc) keeps what was there.

use crate::format::{
    STOP_CONFIRM_TEXT, STOP_KEEP_TEXT, database_removal_prompt, message_text, remove_prompt,
    stop_prompt,
};
use crate::settings_access_rows::{AccessAct, AccessKind, AccessLine, AccessRef};
use crate::settings_admin_rows::{Act, AdminKind, AdminLine, AdminRef, AdminRow};
use crate::settings_certificates::certificate_prompt;
use crate::settings_credentials_rows::{CredAct, CredKind, CredLine, CredRef, CredRow};
use crate::settings_prefs_rows::{CLEAR_HISTORY_PROMPT, clear_confirmed_event};
use crate::settings_sync_rows::DeletionPrompt;
use crate::settings_users_rows::{UserAct, UserKind, UserLine, UserRef, UserRow};
use locate64_core::settings_window::{SettingsWindowEvent as Ev, ViewState};

/// What a prompt is about; the window maps it, with the [`Answer`], to the
/// event or row action to run. Line numbers are indexes into the lists given
/// to [`pick`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKey {
    /// Closing with changes that are not applied.
    Close,
    /// The config file changed on disk while there are edits.
    ExternalChange,
    /// A Server's certificate awaits trust.
    Certificate,
    /// Removing a Server.
    ServerRemoval,
    /// Removing a Server whose token could not be revoked.
    RevokeFailed,
    /// Removing a local Database.
    DatabaseRemoval,
    /// Stopping a long local Update.
    StopUpdate,
    /// Removing a local Root (its path).
    RootRemoval,
    /// Deleting a Synced index.
    SyncDeletion,
    /// Clearing the History.
    ClearHistory,
    /// Deleting a Server's Database (an admin line).
    AdminDelete(usize),
    /// Stopping a Server's Update (an admin line).
    AdminStop(usize),
    /// Deleting an Access rule (an access line).
    AccessDelete(usize),
    /// Deleting a User (a users line).
    UserDelete(usize),
    /// The password reset form (its users line).
    UserReset(usize),
    /// The add-User form (the name line; the password line follows it).
    UserAdd(usize),
    /// Revoking a token or ending a session (a credentials line).
    Credential(usize),
}

/// A button's meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The destructive or confirming button.
    Action,
    /// The second way to act, when there is one.
    Alt,
    /// Cancel, Esc and the title bar's close: keeps what was there.
    Cancel,
}

/// A text field of a form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub label: String,
    pub value: String,
    /// Shown as dots.
    pub secret: bool,
    /// The line of the list the edits go to.
    pub line: usize,
}

/// What the dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub key: PromptKey,
    pub title: String,
    /// The question.
    pub text: String,
    /// Under the question, in strong type (a certificate's fingerprint).
    pub detail: String,
    /// The last failure of a form's action.
    pub error: String,
    pub action: String,
    pub alt: Option<String>,
    pub cancel: String,
    pub fields: Vec<Field>,
}

/// Everything the window shows rows from.
pub struct Sources<'a> {
    pub view: &'a ViewState,
    /// A long local Update whose Stop is asked about: the Database's name.
    pub stop: Option<&'a str>,
    /// A local Root whose removal is asked about: its Scan path.
    pub root: Option<&'a str>,
    pub sync: Option<&'a DeletionPrompt>,
    pub admin: &'a [(AdminRef, AdminLine)],
    pub access: &'a [(AccessRef, AccessLine)],
    pub users: &'a [(UserRef, UserLine)],
    pub creds: &'a [(CredRef, CredLine)],
    /// The user answered the external change question with Cancel: it stays pending in the model
    /// and is not asked again until `external_gate` says so.
    pub postponed: bool,
}

// TODO(fluent)
const CANCEL: &str = "Cancel";

fn ask(key: PromptKey, title: &str, text: String, action: &str) -> Prompt {
    Prompt {
        key,
        title: title.into(),
        text,
        detail: String::new(),
        error: String::new(),
        action: action.into(),
        alt: None,
        cancel: CANCEL.into(),
        fields: Vec::new(),
    }
}

/// The prompt to show now, if any. Several may be pending; the first of
/// this order shows, the next once it is answered.
// TODO(fluent)
pub fn pick(src: &Sources) -> Option<Prompt> {
    let view = src.view;
    if view.pending_close_confirmation {
        return Some(Prompt {
            cancel: "Keep Editing".into(),
            ..ask(
                PromptKey::Close,
                "Unapplied changes",
                "You have changes that are not applied. Close anyway?".into(),
                "Discard Changes",
            )
        });
    }
    if view.pending_external_change && !src.postponed {
        return Some(Prompt {
            alt: Some("Keep My Edits".into()),
            ..ask(
                PromptKey::ExternalChange,
                "Config file changed",
                "The config file was changed outside this window. \"Use the File's Version\" replaces your edits with it. \"Keep My Edits\" keeps them, and the next Apply writes them over the file.".into(),
                "Use the File's Version",
            )
        });
    }
    if let Some(c) = certificate_prompt(view) {
        return Some(Prompt {
            detail: c.fingerprint,
            ..ask(
                PromptKey::Certificate,
                "Trust this certificate?",
                c.text,
                "Trust Certificate",
            )
        });
    }
    if let Some(url) = &view.pending_server_removal {
        return Some(Prompt {
            alt: Some("Remove Server and Delete Synced Indexes".into()),
            ..ask(
                PromptKey::ServerRemoval,
                "Remove Server",
                remove_prompt(url),
                "Remove Server",
            )
        });
    }
    if let Some(error) = &view.server_revoke_error {
        return Some(ask(
            PromptKey::RevokeFailed,
            "Remove Server",
            message_text(error),
            "Remove Server Anyway",
        ));
    }
    if let Some(d) = view
        .pending_database_removal
        .and_then(|id| view.databases.iter().find(|d| d.id == id))
    {
        return Some(Prompt {
            alt: Some("Remove Database and Delete its Index".into()),
            ..ask(
                PromptKey::DatabaseRemoval,
                "Remove Database",
                database_removal_prompt(&d.name),
                "Remove Database",
            )
        });
    }
    if let Some(name) = src.stop {
        return Some(stop(PromptKey::StopUpdate, stop_prompt(name)));
    }
    if let Some(path) = src.root {
        let text = if path.is_empty() {
            "Remove this Root from its Database?".to_string()
        } else {
            format!("Remove the Root {path} from its Database?")
        };
        return Some(ask(
            PromptKey::RootRemoval,
            "Remove Root",
            text,
            "Remove Root",
        ));
    }
    if let Some(p) = src.sync {
        return Some(ask(
            PromptKey::SyncDeletion,
            "Delete Synced index",
            p.text.clone(),
            "Delete Synced Index",
        ));
    }
    if view.history.clear_pending {
        return Some(ask(
            PromptKey::ClearHistory,
            "Clear History",
            CLEAR_HISTORY_PROMPT.into(),
            "Clear History",
        ));
    }
    for (i, (_, l)) in src.admin.iter().enumerate() {
        match l.kind {
            AdminKind::DeleteConfirm => {
                return Some(ask(
                    PromptKey::AdminDelete(i),
                    "Delete Database",
                    l.prompt.clone(),
                    "Delete Database",
                ));
            }
            AdminKind::Update if l.asking => {
                return Some(stop(PromptKey::AdminStop(i), l.prompt.clone()));
            }
            _ => {}
        }
    }
    for (i, (_, l)) in src.access.iter().enumerate() {
        if l.kind == AccessKind::Rule && l.asking {
            return Some(ask(
                PromptKey::AccessDelete(i),
                "Delete Access Rule",
                format!("Delete the Access rule {}?", l.text),
                "Delete Access Rule",
            ));
        }
    }
    for (i, (r, l)) in src.users.iter().enumerate() {
        match (&r.row, l.kind) {
            (UserRow::DeleteConfirm(_), UserKind::DeleteConfirm) => {
                return Some(ask(
                    PromptKey::UserDelete(i),
                    "Delete User",
                    l.prompt.clone(),
                    "Delete User",
                ));
            }
            (UserRow::Reset(name), UserKind::Reset) => {
                return Some(Prompt {
                    error: l.error.clone(),
                    fields: vec![Field {
                        label: "New password".into(),
                        value: l.text.clone(),
                        secret: true,
                        line: i,
                    }],
                    ..ask(
                        PromptKey::UserReset(i),
                        "Reset password",
                        format!("Set a new password for {name}."),
                        "Set Password",
                    )
                });
            }
            (UserRow::AddName, UserKind::AddName) if l.open => {
                let password = src.users.get(i + 1).map(|(_, p)| p.text.clone());
                return Some(Prompt {
                    error: l.error.clone(),
                    fields: vec![
                        Field {
                            label: "Name".into(),
                            value: l.text.clone(),
                            secret: false,
                            line: i,
                        },
                        Field {
                            label: "Password".into(),
                            value: password.unwrap_or_default(),
                            secret: true,
                            line: i + 1,
                        },
                    ],
                    ..ask(
                        PromptKey::UserAdd(i),
                        "Add User",
                        format!("Add a User to {}.", r.server),
                        "Add User",
                    )
                });
            }
            _ => {}
        }
    }
    for (i, (r, l)) in src.creds.iter().enumerate() {
        if l.asking {
            let (title, text, action) = match r.row {
                CredRow::Session(_) => ("End Session", format!("End {}?", l.text), "End Session"),
                _ => (
                    "Revoke Token",
                    format!(
                        "Revoke the API token {}? Whatever uses it is signed out.",
                        l.text
                    ),
                    "Revoke Token",
                ),
            };
            debug_assert!(matches!(l.kind, CredKind::Token | CredKind::Session));
            return Some(ask(PromptKey::Credential(i), title, text, action));
        }
    }
    None
}

/// The Stop question of a long Update, worded as in the search window.
fn stop(key: PromptKey, text: String) -> Prompt {
    Prompt {
        cancel: STOP_KEEP_TEXT.into(),
        ..ask(key, "Stop the Update", text, STOP_CONFIRM_TEXT)
    }
}

/// What an answer does: carried out by the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A model event that needs nothing else.
    Event(Ev),
    /// Trust the certificate the model holds (or decline it).
    Certificate { trust: bool },
    /// Stop the local Update asked about (or keep it running).
    StopUpdate { stop: bool },
    /// Remove the local Root asked about (or keep it).
    RootRemoval { remove: bool },
    /// Decide nothing about the changed config file: no event, the question is put off.
    PostponeExternalChange,
    /// Delete the Synced index offered (or keep it).
    SyncDeletion { delete: bool },
    /// A control of an admin line.
    Admin(usize, Act),
    /// A control of an access line.
    Access(usize, AccessAct),
    /// A control of a users line.
    User(usize, UserAct),
    /// A control of a credentials line.
    Cred(usize, CredAct),
}

/// What pressing `answer` on the prompt `key` does. The destructive or
/// confirming button acts; Cancel, Esc and the title bar's close keep what
/// there was (for the external config change, Cancel decides nothing yet).
pub fn outcome(key: &PromptKey, answer: Answer) -> Outcome {
    let act = answer == Answer::Action;
    match key {
        PromptKey::Close => Outcome::Event(if act {
            Ev::CloseConfirmed
        } else {
            Ev::CloseCancelled
        }),
        PromptKey::ExternalChange => match answer {
            Answer::Action => Outcome::Event(Ev::ExternalChangeReload),
            Answer::Alt => Outcome::Event(Ev::ExternalChangeOverwrite),
            Answer::Cancel => Outcome::PostponeExternalChange,
        },
        PromptKey::Certificate => Outcome::Certificate { trust: act },
        PromptKey::ServerRemoval if answer == Answer::Cancel => {
            Outcome::Event(Ev::RemoveServerCancelled)
        }
        PromptKey::ServerRemoval => Outcome::Event(Ev::RemoveServerConfirmed {
            delete_synced_indexes: answer == Answer::Alt,
        }),
        PromptKey::RevokeFailed => Outcome::Event(if act {
            Ev::ProceedWithoutRevoking
        } else {
            Ev::RemoveServerCancelled
        }),
        PromptKey::DatabaseRemoval if answer == Answer::Cancel => {
            Outcome::Event(Ev::RemoveDatabaseCancelled)
        }
        PromptKey::DatabaseRemoval => Outcome::Event(Ev::RemoveDatabaseConfirmed {
            delete_index: answer == Answer::Alt,
        }),
        PromptKey::StopUpdate => Outcome::StopUpdate { stop: act },
        PromptKey::RootRemoval => Outcome::RootRemoval { remove: act },
        PromptKey::SyncDeletion => Outcome::SyncDeletion { delete: act },
        PromptKey::ClearHistory => Outcome::Event(clear_confirmed_event(act)),
        PromptKey::AdminDelete(i) | PromptKey::AdminStop(i) => {
            Outcome::Admin(*i, if act { Act::Confirm } else { Act::Keep })
        }
        PromptKey::AccessDelete(i) => Outcome::Access(
            *i,
            if act {
                AccessAct::Confirm
            } else {
                AccessAct::Keep
            },
        ),
        PromptKey::UserDelete(i) => {
            Outcome::User(*i, if act { UserAct::Confirm } else { UserAct::Keep })
        }
        // Return in the form's last field comes here as the action too
        PromptKey::UserReset(i) => Outcome::User(
            *i,
            if act {
                UserAct::Submit
            } else {
                UserAct::Cancel
            },
        ),
        // the add form submits on its password line, the one after the name line
        PromptKey::UserAdd(i) if act => Outcome::User(i + 1, UserAct::Submit),
        PromptKey::UserAdd(i) => Outcome::User(*i, UserAct::Cancel),
        PromptKey::Credential(i) => {
            Outcome::Cred(*i, if act { CredAct::Confirm } else { CredAct::Keep })
        }
    }
}

/// The control that asked a question: a line of one of the window's lists.
/// When the dialog is gone the keyboard goes back to it ([`RowFocus::key`] is
/// what the Slint button is told by).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowFocus {
    /// "lines", "servers", "admin", "access", "users", "creds" or "history".
    pub list: &'static str,
    pub line: usize,
}

impl RowFocus {
    /// The Slint control's `focus-key`.
    pub fn key(&self) -> String {
        format!("{}:{}", self.list, self.line)
    }

    /// The same place when its list has `len` lines now: the line itself, or
    /// the last one before it when the line is gone; `None` for an empty list.
    pub fn within(&self, len: usize) -> Option<RowFocus> {
        (len > 0).then(|| RowFocus {
            list: self.list,
            line: self.line.min(len - 1),
        })
    }
}

/// The control that asked the question `key`, for the rows `src` shows. A
/// confirmation line sits beside the line whose menu asked, which is the one
/// named. `None` for a question no row asked (the window's close, a changed
/// config file), and for those of the local Databases and Roots, which the
/// window finds in its own lines.
pub fn asked_by(key: &PromptKey, src: &Sources) -> Option<RowFocus> {
    let view = src.view;
    let line_of = |list, line| Some(RowFocus { list, line });
    match key {
        PromptKey::ServerRemoval => {
            let url = view.pending_server_removal.as_ref()?;
            line_of("servers", view.servers.iter().position(|s| s.url == *url)?)
        }
        PromptKey::RevokeFailed => {
            let url = view.server_leaving.as_ref()?;
            line_of("servers", view.servers.iter().position(|s| s.url == *url)?)
        }
        PromptKey::Certificate => {
            let url = &view.pending_certificate.as_ref()?.url;
            line_of("servers", view.servers.iter().position(|s| s.url == *url)?)
        }
        PromptKey::ClearHistory => line_of("history", 0),
        PromptKey::AdminDelete(i) => {
            let (
                AdminRef {
                    server,
                    row: AdminRow::DeleteConfirm(name),
                },
                _,
            ) = src.admin.get(*i)?
            else {
                return None;
            };
            let at = src.admin.iter().position(|(r, _)| {
                r.server == *server && r.row == AdminRow::Database(name.clone())
            })?;
            line_of("admin", at)
        }
        PromptKey::AdminStop(i) => line_of("admin", *i),
        PromptKey::AccessDelete(i) => line_of("access", *i),
        PromptKey::UserDelete(i) | PromptKey::UserReset(i) => {
            let (r, _) = src.users.get(*i)?;
            let (UserRow::DeleteConfirm(name) | UserRow::Reset(name)) = &r.row else {
                return None;
            };
            let at = src
                .users
                .iter()
                .position(|(o, _)| o.server == r.server && o.row == UserRow::User(name.clone()))?;
            line_of("users", at)
        }
        PromptKey::UserAdd(i) => {
            let (r, _) = src.users.get(*i)?;
            let at = src
                .users
                .iter()
                .position(|(o, _)| o.server == r.server && o.row == UserRow::Server)?;
            line_of("users", at)
        }
        PromptKey::Credential(i) => line_of("creds", *i),
        _ => None,
    }
}

/// What an event on its way to the model does to a postponed external change question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    /// The question stays put off.
    pub postponed: bool,
    /// The event goes on to the model.
    pub send: bool,
}

/// An Apply while the question is put off asks again instead of running (the model would write
/// the edits over the changed file); a further outside change asks again; once nothing is
/// pending the question is no longer put off.
pub fn external_gate(postponed: bool, pending: bool, event: &Ev) -> Gate {
    let go = |postponed| Gate {
        postponed,
        send: true,
    };
    if !pending || !postponed {
        return go(postponed && pending);
    }
    match event {
        Ev::Apply => Gate {
            postponed: false,
            send: false,
        },
        Ev::ConfigReloaded { .. } => go(false),
        _ => go(true),
    }
}
