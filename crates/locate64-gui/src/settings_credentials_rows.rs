//! The "Sessions and tokens" dialog of one User (opened from the User's "⋯" menu) as flat lines,
//! the sign-in link's dialog, and what
//! each control on them does: a model event, or a copy of the sign-in link to
//! the clipboard. The window decides nothing: which tokens and sessions
//! exist, whether a link may be made, and every error come from the model's
//! view. The link is shown only while the model has it and is never kept here
//! beyond the "copied" note.

use crate::format::{
    CREDENTIALS_COPIED, CREDENTIALS_NO_SESSIONS, CREDENTIALS_NO_TOKENS,
    CREDENTIALS_SESSIONS_HEADING, CREDENTIALS_TOKENS_HEADING, credentials_dialog_title,
    message_text, session_expires_text, session_title, sign_in_link_expiry_text,
    sign_in_link_title, token_created_text,
};
use crate::settings_admin_rows::server_of;
use crate::settings_page::server_section_shown;
use locate64_core::search_window::Message;
use locate64_core::settings_window::{
    AdminServerView, SettingsSection, SettingsWindowEvent as Ev, ViewState,
};
use std::collections::BTreeMap;

/// What a line shows. The numbers are the `kind` the Slint list switches on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredKind {
    /// "API tokens" or "Sessions".
    Heading = 0,
    /// "No API tokens." or "No sessions.".
    Note = 1,
    /// A token with its Revoke button.
    Token = 2,
    /// A session with its End button.
    Session = 3,
}

/// What a line, or the dialogs (`Dialog`, `Link`), stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredRow {
    /// The dialog of one User's tokens and sessions.
    Dialog,
    Tokens,
    Sessions,
    NoTokens,
    NoSessions,
    Token(i64),
    Session(i64),
    Link,
}

/// A line (or a dialog) and the Server it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredRef {
    pub server: String,
    pub row: CredRow,
}

/// The text of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredLine {
    pub kind: CredKind,
    /// The token's name, "Session 3", a heading or note.
    pub text: String,
    /// A date.
    pub note: String,
    /// On a Token or Session line: its Revoke or End was pressed and the
    /// question is up.
    pub asking: bool,
}

/// What the "Sessions and tokens" dialog shows around its lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredDialogData {
    /// "Sessions and tokens: ann".
    pub title: String,
    /// The Server the User is on.
    pub server: String,
    /// The lists are being fetched.
    pub busy: bool,
    /// The "Sign-in link" button is offered (not for the Admin).
    pub can_link: bool,
    /// The last failure or refusal; empty when there is none.
    pub error: String,
}

/// The first Server with a User chosen whose Users are on the open page, and that User.
fn shown(view: &ViewState) -> Option<(&AdminServerView, &String)> {
    view.admin
        .iter()
        .flat_map(|a| &a.servers)
        .filter(|s| server_section_shown(view, SettingsSection::Admin, &s.server))
        .find_map(|s| s.credentials.user.as_ref().map(|u| (s, u)))
}

fn is_asking(asking: &Option<CredRef>, server: &str, row: &CredRow) -> bool {
    asking
        .as_ref()
        .is_some_and(|a| a.server == server && a.row == *row)
}

fn line(kind: CredKind) -> CredLine {
    CredLine {
        kind,
        text: String::new(),
        note: String::new(),
        asking: false,
    }
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredAct {
    /// The dialog's Refresh.
    Open,
    /// The dialog was closed.
    Close,
    /// A token's Revoke, or a session's End: asks first.
    Remove,
    /// The question of a Revoke or End was answered yes.
    Confirm,
    /// The question of a Revoke or End was answered no.
    Keep,
    /// A User's "Sign-in link".
    SignInLink,
    /// The link's dialog was closed.
    Dismiss,
}

/// The clipboard note of the last copy of one link.
#[derive(Debug)]
struct Copied {
    /// The link that was copied: its URL is its identity.
    url: String,
    ok: bool,
}

/// What the sign-in link's dialog shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInLinkDialogData {
    /// The dialog's title, naming the User.
    pub prompt: String,
    pub url: String,
    /// When the link expires, and that it is shown once.
    pub note: String,
    /// The outcome of the last copy of this link; empty before any.
    pub copy_note: String,
}

/// What the credentials part keeps between renders: the outcome of a copy.
#[derive(Debug, Default)]
pub struct CredentialsUi {
    copied: BTreeMap<String, Copied>,
    /// The token or session whose Revoke or End awaits the answer.
    asking: Option<CredRef>,
}

impl CredentialsUi {
    /// The dialog of the first administered Server that has a User chosen and whose Users
    /// are on the open page, and what it acts on. A User chosen on a Server whose page is
    /// not open is not shown (see [`Self::unseen`]).
    pub fn dialog(&self, view: &ViewState) -> Option<(CredRef, CredDialogData)> {
        let (s, user) = shown(view)?;
        let c = &s.credentials;
        let is_admin = s.users.iter().any(|u| u.name == *user && u.is_admin);
        Some((
            CredRef {
                server: s.server.clone(),
                row: CredRow::Dialog,
            },
            CredDialogData {
                title: credentials_dialog_title(user),
                server: s.server.clone(),
                busy: c.loading,
                can_link: !is_admin,
                error: c.error.as_ref().map(message_text).unwrap_or_default(),
            },
        ))
    }

    /// The lines of the dialog (see [`Self::dialog`]): both lists of the chosen User. The
    /// sign-in link is not one of them: see [`Self::link_dialog`].
    pub fn lines(&mut self, view: &ViewState) -> Vec<(CredRef, CredLine)> {
        let asking = self.asking.clone();
        let mut out = Vec::new();
        if let Some((s, _)) = shown(view) {
            let mut push = |row: CredRow, l: CredLine| {
                out.push((
                    CredRef {
                        server: s.server.clone(),
                        row,
                    },
                    l,
                ))
            };
            let c = &s.credentials;
            let settled = !c.loading && c.error.is_none();
            push(
                CredRow::Tokens,
                CredLine {
                    text: CREDENTIALS_TOKENS_HEADING.into(),
                    ..line(CredKind::Heading)
                },
            );
            if c.tokens.is_empty() && settled {
                push(
                    CredRow::NoTokens,
                    CredLine {
                        text: CREDENTIALS_NO_TOKENS.into(),
                        ..line(CredKind::Note)
                    },
                );
            }
            for t in &c.tokens {
                push(
                    CredRow::Token(t.id),
                    CredLine {
                        text: t.name.clone(),
                        note: token_created_text(t.created),
                        asking: is_asking(&asking, &s.server, &CredRow::Token(t.id)),
                        ..line(CredKind::Token)
                    },
                );
            }
            push(
                CredRow::Sessions,
                CredLine {
                    text: CREDENTIALS_SESSIONS_HEADING.into(),
                    ..line(CredKind::Heading)
                },
            );
            if c.sessions.is_empty() && settled {
                push(
                    CredRow::NoSessions,
                    CredLine {
                        text: CREDENTIALS_NO_SESSIONS.into(),
                        ..line(CredKind::Note)
                    },
                );
            }
            for x in &c.sessions {
                push(
                    CredRow::Session(x.id),
                    CredLine {
                        text: session_title(x.id),
                        note: session_expires_text(x.expires),
                        asking: is_asking(&asking, &s.server, &CredRow::Session(x.id)),
                        ..line(CredKind::Session)
                    },
                );
            }
        }
        // a question about a line that is gone is over
        if let Some(a) = &self.asking
            && !out.iter().any(|(r, _)| r == a)
        {
            self.asking = None;
        }
        out
    }

    /// The Servers with a User chosen whose Users are not on the open page: their dialogs
    /// cannot be shown, so they are to be closed (the dialog of a Server that is not in view
    /// must neither come back by itself nor block another's).
    pub fn unseen(&self, view: &ViewState) -> Vec<String> {
        view.admin
            .iter()
            .flat_map(|a| &a.servers)
            .filter(|s| s.credentials.user.is_some())
            .filter(|s| !server_section_shown(view, SettingsSection::Admin, &s.server))
            .map(|s| s.server.clone())
            .collect()
    }

    /// The question of a Revoke or End is over (its dialog is being closed for another reason).
    pub fn forget_question(&mut self) {
        self.asking = None;
    }

    /// The sign-in link to show in its own dialog window (the first Server's
    /// that has one) and what its buttons act on. It only reads: the copy
    /// note shows only if it was made for this very link.
    pub fn link_dialog(&self, view: &ViewState) -> Option<(CredRef, SignInLinkDialogData)> {
        let (server, link) = view
            .admin
            .iter()
            .flat_map(|a| &a.servers)
            .find_map(|s| s.credentials.sign_in_link.as_ref().map(|l| (&s.server, l)))?;
        let copy_note = self
            .copied
            .get(server)
            .filter(|c| c.url == link.url)
            .map(|c| {
                if c.ok {
                    CREDENTIALS_COPIED.to_string()
                } else {
                    message_text(&Message::plain("action-error-copy-failed"))
                }
            })
            .unwrap_or_default();
        Some((
            CredRef {
                server: server.clone(),
                row: CredRow::Link,
            },
            SignInLinkDialogData {
                prompt: sign_in_link_title(&link.user),
                url: link.url.clone(),
                note: sign_in_link_expiry_text(link.expires),
                copy_note,
            },
        ))
    }

    /// What the control `act` on the line `target` does: the model event it
    /// stands for.
    pub fn act(&mut self, target: &CredRef, act: CredAct, view: &ViewState) -> Option<Ev> {
        let server = target.server.clone();
        let chosen = || server_of(view, &target.server).and_then(|s| s.credentials.user.clone());
        match (&target.row, act) {
            (CredRow::Dialog, CredAct::Open) => Some(Ev::AdminCredentialsRequested {
                server,
                user: chosen()?,
            }),
            (CredRow::Dialog, CredAct::SignInLink) => Some(Ev::AdminSignInLinkRequested {
                server,
                user: chosen()?,
            }),
            (CredRow::Dialog, CredAct::Close) => {
                self.asking = None;
                Some(Ev::AdminCredentialsClosed { server })
            }
            (CredRow::Token(_) | CredRow::Session(_), CredAct::Remove) => {
                self.asking = Some(target.clone());
                None
            }
            (CredRow::Token(_) | CredRow::Session(_), CredAct::Keep) => {
                self.asking = None;
                None
            }
            (CredRow::Token(id), CredAct::Confirm) => {
                self.asking = None;
                Some(Ev::AdminTokenRevoked {
                    server,
                    user: chosen()?,
                    id: *id,
                })
            }
            (CredRow::Session(id), CredAct::Confirm) => {
                self.asking = None;
                Some(Ev::AdminSessionEnded {
                    server,
                    user: chosen()?,
                    id: *id,
                })
            }
            (CredRow::Link, CredAct::Dismiss) => Some(Ev::AdminSignInLinkDismissed { server }),
            _ => None,
        }
    }

    /// The link's Copy button: hands the URL to `put` (the clipboard; it
    /// answers whether that worked) and remembers the outcome for the line.
    pub fn copy(&mut self, target: &CredRef, view: &ViewState, put: impl FnOnce(&str) -> bool) {
        if target.row != CredRow::Link {
            return;
        }
        let Some(link) =
            server_of(view, &target.server).and_then(|s| s.credentials.sign_in_link.as_ref())
        else {
            return;
        };
        let ok = put(&link.url);
        // notes of links that are gone go with them
        self.copied.retain(|server, c| {
            server_of(view, server)
                .and_then(|s| s.credentials.sign_in_link.as_ref())
                .is_some_and(|l| l.url == c.url)
        });
        self.copied.insert(
            target.server.clone(),
            Copied {
                url: link.url.clone(),
                ok,
            },
        );
    }
}

/// The line with a Revoke or End button nearest to `at` (the one before wins a tie), or `None`
/// when no line has one: the keyboard then belongs to Close. A heading or a note never takes it.
pub fn nearest_action(lines: &[(CredRef, CredLine)], at: usize) -> Option<usize> {
    let has = |i: usize| {
        lines
            .get(i)
            .is_some_and(|(_, l)| matches!(l.kind, CredKind::Token | CredKind::Session))
    };
    let at = at.min(lines.len().saturating_sub(1));
    (0..lines.len())
        .flat_map(|d| [at.checked_sub(d), Some(at + d)])
        .flatten()
        .find(|&i| has(i))
}
