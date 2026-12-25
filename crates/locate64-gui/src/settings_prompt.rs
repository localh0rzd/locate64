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
use crate::settings_sync_rows::RemovalPrompt;
use crate::settings_users_rows::{UserAct, UserKind, UserLine, UserRef, UserRow};
use locate64_core::settings_window::{
    CloseAnswer, SettingsWindowEvent as Ev, ViewState, WebLinkRemovalView, WebLinkScope,
};

/// What a prompt is about; the window maps it, with the [`Answer`], to the
/// event or row action to run. Line numbers are indexes into the lists given
/// to [`pick`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKey {
    /// Closing the window with something pending.
    CloseQuestion,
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
    /// Not keeping a Synced index any more.
    SyncRemoval,
    /// Removing a Web link (its Server and list).
    WebLinkRemoval(String, WebLinkScope),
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
    /// Under the question, one line each (what is pending).
    pub items: String,
    /// The action destroys something: its button is red, not accent.
    pub destructive: bool,
    pub fields: Vec<Field>,
}

/// Everything the window shows rows from.
pub struct Sources<'a> {
    pub view: &'a ViewState,
    /// A long local Update whose Stop is asked about: the Database's name.
    pub stop: Option<&'a str>,
    /// A local Root whose removal is asked about: its Scan path.
    pub root: Option<&'a str>,
    pub sync: Option<&'a RemovalPrompt>,
    pub admin: &'a [(AdminRef, AdminLine)],
    pub access: &'a [(AccessRef, AccessLine)],
    pub users: &'a [(UserRef, UserLine)],
    pub creds: &'a [(CredRef, CredLine)],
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
        items: String::new(),
        destructive: false,
        fields: Vec::new(),
    }
}

/// A question whose action destroys something.
fn destroy(key: PromptKey, title: &str, text: String, action: &str) -> Prompt {
    Prompt {
        destructive: true,
        ..ask(key, title, text, action)
    }
}

/// The removal asked about in a Server's list.
pub fn web_link_removal<'a>(
    view: &'a ViewState,
    server: &str,
    scope: WebLinkScope,
) -> Option<&'a WebLinkRemovalView> {
    let lists = view.web_links.as_ref()?;
    let server = lists.servers.iter().find(|s| s.url == server)?;
    match scope {
        WebLinkScope::Admin => &server.admin,
        WebLinkScope::Own => &server.own,
    }
    .removal
    .as_ref()
}

/// The prompt to show now, if any. Several may be pending; the first of
/// this order shows, the next once it is answered.
// TODO(fluent)
pub fn pick(src: &Sources) -> Option<Prompt> {
    let view = src.view;
    // the answer to a close comes first: it is what the user just asked for
    if let Some(q) = &view.close_question {
        return Some(Prompt {
            alt: Some("Discard".into()),
            cancel: "Keep editing".into(),
            items: q
                .pending
                .iter()
                .map(|line| format!("\u{2022} {}", message_text(line)))
                .collect::<Vec<_>>()
                .join("\n"),
            ..ask(
                PromptKey::CloseQuestion,
                "Unsaved changes",
                message_text(&q.question),
                "Save",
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
            ..destroy(
                PromptKey::ServerRemoval,
                "Remove Server",
                remove_prompt(url),
                "Remove Server",
            )
        });
    }
    if let Some(error) = &view.server_revoke_error {
        return Some(destroy(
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
            ..destroy(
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
        return Some(destroy(
            PromptKey::RootRemoval,
            "Remove Root",
            text,
            "Remove Root",
        ));
    }
    if let Some(p) = src.sync {
        return Some(Prompt {
            alt: Some("Stop Keeping and Delete It".into()),
            ..destroy(
                PromptKey::SyncRemoval,
                "Stop Keeping a Synced Index",
                p.text.clone(),
                "Stop Keeping",
            )
        });
    }
    for server in view.web_links.iter().flat_map(|w| &w.servers) {
        for scope in [WebLinkScope::Admin, WebLinkScope::Own] {
            if let Some(removal) = web_link_removal(view, &server.url, scope) {
                let confirm = message_text(&removal.confirm);
                return Some(destroy(
                    PromptKey::WebLinkRemoval(server.url.clone(), scope),
                    &confirm,
                    message_text(&removal.question),
                    &confirm,
                ));
            }
        }
    }
    if view.history.clear_pending {
        return Some(destroy(
            PromptKey::ClearHistory,
            "Clear History",
            CLEAR_HISTORY_PROMPT.into(),
            "Clear History",
        ));
    }
    for (i, (_, l)) in src.admin.iter().enumerate() {
        match l.kind {
            AdminKind::DeleteConfirm => {
                return Some(destroy(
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
            return Some(destroy(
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
                return Some(destroy(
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
            return Some(destroy(PromptKey::Credential(i), title, text, action));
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
    /// Stop keeping the Synced index asked about, delete it too, or keep it.
    SyncRemoval(Answer),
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
/// there was.
pub fn outcome(key: &PromptKey, answer: Answer) -> Outcome {
    let act = answer == Answer::Action;
    match key {
        PromptKey::CloseQuestion => Outcome::Event(Ev::CloseQuestionAnswered {
            answer: match answer {
                Answer::Action => CloseAnswer::Save,
                Answer::Alt => CloseAnswer::Discard,
                Answer::Cancel => CloseAnswer::KeepEditing,
            },
        }),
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
        PromptKey::SyncRemoval => Outcome::SyncRemoval(answer),
        PromptKey::WebLinkRemoval(server, scope) => {
            let (server, scope) = (server.clone(), *scope);
            Outcome::Event(if act {
                Ev::WebLinkRemoveConfirmed { server, scope }
            } else {
                Ev::WebLinkRemoveCancelled { server, scope }
            })
        }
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
/// named. `None` for a question no row asked (the close question, a changed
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
