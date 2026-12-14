//! Server administration, credentials part (Admin only): list and revoke any
//! User's API tokens and sessions, and make a one-time sign-in link for a
//! User, through the Server's Admin endpoints.
//!
//! Endpoints (host side): `GET /api/v1/users/{name}/tokens`,
//! `DELETE /api/v1/users/{name}/tokens/{id}`,
//! `GET /api/v1/users/{name}/sessions`,
//! `DELETE /api/v1/users/{name}/sessions/{id}`,
//! `POST /api/v1/users/{name}/sign-in-link` (answers `{path, expires}`; 409
//! `admin_protected` for the Admin). Like every Admin call they exist only
//! for an Admin's Server: for any other Server every event here is ignored.
//!
//! Which control sends what: choosing a User's "Tokens and sessions" (or
//! Refresh) `AdminCredentialsRequested`; a token row's revoke button
//! `AdminTokenRevoked`; a session row's end button `AdminSessionEnded`; the
//! "Sign-in link" button `AdminSignInLinkRequested`; closing the dialog of a User's tokens and
//! sessions `AdminCredentialsClosed`; closing the link's
//! dialog window `AdminSignInLinkDismissed`. After a revoke or end the list is
//! fetched again.
//!
//! The link is shown once: the Server returns its value only in the answer
//! to the request, so it is in the view only after that answer, until it is
//! dismissed, replaced by another request, or another User is chosen. An
//! answer that comes late (after a dismissal, a newer request or another
//! User was chosen) is still shown: the Server has already made that link,
//! and it names its User.

use super::admin::{AdminFailure, AdminOutcome, problem};
use crate::message::Message;

/// One call to the credentials endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum CredentialAction {
    /// `GET /api/v1/users/{user}/tokens`. Answered with `AdminOutcome::Tokens`.
    ListTokens {
        /// The User.
        user: String,
    },
    /// `DELETE /api/v1/users/{user}/tokens/{id}`.
    RevokeToken {
        /// The User.
        user: String,
        /// The token's id.
        id: i64,
    },
    /// `GET /api/v1/users/{user}/sessions`. Answered with `AdminOutcome::Sessions`.
    ListSessions {
        /// The User.
        user: String,
    },
    /// `DELETE /api/v1/users/{user}/sessions/{id}`.
    EndSession {
        /// The User.
        user: String,
        /// The session's id.
        id: i64,
    },
    /// `POST /api/v1/users/{user}/sign-in-link`. Answered with
    /// `AdminOutcome::SignInLink`.
    CreateSignInLink {
        /// The User.
        user: String,
    },
}

/// An API token as the Server lists it (never its value).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ListedToken {
    /// The token's id.
    pub id: i64,
    /// The name it was given.
    pub name: String,
    /// When it was made (seconds since the Unix epoch).
    pub created: u64,
}

/// A session as the Server lists it (never its secret).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct ListedSession {
    /// The session's id.
    pub id: i64,
    /// When it expires (seconds since the Unix epoch).
    pub expires: u64,
}

/// A one-time sign-in link, ready to show.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct SignInLinkView {
    /// The User it signs in.
    pub user: String,
    /// The full URL: the Server's origin (scheme and authority) joined with
    /// the `path` the Server returned (which already has any base path).
    pub url: String,
    /// When it stops working (seconds since the Unix epoch).
    pub expires: u64,
}

/// The credentials part, for one Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct CredentialsView {
    /// The User whose tokens and sessions are shown.
    pub user: Option<String>,
    /// Their API tokens.
    pub tokens: Vec<ListedToken>,
    /// Their sessions.
    pub sessions: Vec<ListedSession>,
    /// The tokens or sessions are being listed.
    pub loading: bool,
    /// Why the last call failed or was refused (`settings-admin-error-*`).
    pub error: Option<Message>,
    /// The link the Server just made; shown once.
    pub sign_in_link: Option<SignInLinkView>,
}

#[derive(Default)]
pub(super) struct CredentialsState {
    user: Option<String>,
    tokens: Vec<ListedToken>,
    sessions: Vec<ListedSession>,
    tokens_loading: bool,
    sessions_loading: bool,
    error: Option<Message>,
    link: Option<SignInLinkView>,
}

impl CredentialsState {
    pub(super) fn view(&self) -> CredentialsView {
        CredentialsView {
            user: self.user.clone(),
            tokens: self.tokens.clone(),
            sessions: self.sessions.clone(),
            loading: self.tokens_loading || self.sessions_loading,
            error: self.error.clone(),
            sign_in_link: self.link.clone(),
        }
    }

    /// The User whose dialog is open.
    pub(super) fn chosen(&self) -> Option<&str> {
        self.user.as_deref()
    }

    /// Chooses the User (or refreshes): both lists are wanted.
    pub(super) fn select(&mut self, user: &str) -> Vec<CredentialAction> {
        if self.user.as_deref() != Some(user) {
            self.user = Some(user.to_string());
            self.tokens.clear();
            self.sessions.clear();
            self.link = None;
        }
        self.error = None;
        self.tokens_loading = true;
        self.sessions_loading = true;
        vec![
            CredentialAction::ListTokens {
                user: user.to_string(),
            },
            CredentialAction::ListSessions {
                user: user.to_string(),
            },
        ]
    }

    /// The User's lists are no longer wanted (their dialog was closed); a link that was made
    /// stays, it has a window of its own.
    pub(super) fn close(&mut self) {
        self.user = None;
        self.tokens.clear();
        self.sessions.clear();
        self.tokens_loading = false;
        self.sessions_loading = false;
        self.error = None;
    }

    pub(super) fn revoke_token(&mut self, user: &str, id: i64) -> CredentialAction {
        self.error = None;
        CredentialAction::RevokeToken {
            user: user.to_string(),
            id,
        }
    }

    pub(super) fn end_session(&mut self, user: &str, id: i64) -> CredentialAction {
        self.error = None;
        CredentialAction::EndSession {
            user: user.to_string(),
            id,
        }
    }

    /// The link request; the Admin is refused without asking the Server.
    pub(super) fn request_link(&mut self, user: &str, is_admin: bool) -> Option<CredentialAction> {
        self.link = None;
        if is_admin {
            self.error = Some(AdminFailure::AdminProtected.message());
            return None;
        }
        self.error = None;
        Some(CredentialAction::CreateSignInLink {
            user: user.to_string(),
        })
    }

    pub(super) fn dismiss_link(&mut self) {
        self.link = None;
    }

    /// Takes the Server's answer; the calls that should follow.
    pub(super) fn responded(
        &mut self,
        server: &str,
        action: &CredentialAction,
        result: Result<AdminOutcome, AdminFailure>,
    ) -> Vec<CredentialAction> {
        let selected = |user: &String| self.user.as_ref() == Some(user);
        let mut follow = Vec::new();
        match action {
            CredentialAction::ListTokens { user } => {
                if !selected(user) {
                    return follow;
                }
                self.tokens_loading = false;
                match result {
                    Ok(AdminOutcome::Tokens(tokens)) => {
                        self.tokens = tokens;
                    }
                    other => self.error = Some(problem(other)),
                }
            }
            CredentialAction::ListSessions { user } => {
                if !selected(user) {
                    return follow;
                }
                self.sessions_loading = false;
                match result {
                    Ok(AdminOutcome::Sessions(sessions)) => {
                        self.sessions = sessions;
                    }
                    other => self.error = Some(problem(other)),
                }
            }
            CredentialAction::RevokeToken { user, .. } => match result {
                Ok(AdminOutcome::Done) => {
                    self.error = None;
                    if selected(user) {
                        self.tokens_loading = true;
                        follow.push(CredentialAction::ListTokens { user: user.clone() });
                    }
                }
                other => self.failed(user, other),
            },
            CredentialAction::EndSession { user, .. } => match result {
                Ok(AdminOutcome::Done) => {
                    self.error = None;
                    if selected(user) {
                        self.sessions_loading = true;
                        follow.push(CredentialAction::ListSessions { user: user.clone() });
                    }
                }
                other => self.failed(user, other),
            },
            CredentialAction::CreateSignInLink { user } => match result {
                Ok(AdminOutcome::SignInLink { path, url, expires }) => {
                    self.error = None;
                    self.link = Some(SignInLinkView {
                        user: user.clone(),
                        url: url.unwrap_or_else(|| join_url(server, &path)),
                        expires,
                    });
                }
                other => self.failed(user, other),
            },
        }
        follow
    }

    /// A call about `user` failed: shown while that User is chosen, or while none is (their
    /// dialog was closed meanwhile); a failure for another chosen User is not theirs to see.
    fn failed(&mut self, user: &str, other: Result<AdminOutcome, AdminFailure>) {
        if self.user.is_none() || self.user.as_deref() == Some(user) {
            self.error = Some(problem(other));
        }
    }
}

/// The Server's `path` (which starts with the Server's base path, if any)
/// on the Server's origin: joined with the URL itself a base path would
/// appear twice.
fn join_url(server: &str, path: &str) -> String {
    // Server URLs always carry a scheme (`normalise_server_url` requires
    // one, and the web names the page's origin); without one, cut at the
    // first `/` so a base path still cannot be doubled.
    let authority_start = server.find("://").map_or(0, |i| i + 3);
    let origin = match server[authority_start..].find('/') {
        Some(j) => &server[..authority_start + j],
        None => server,
    };
    if path.starts_with('/') {
        format!("{origin}{path}")
    } else {
        format!("{origin}/{path}")
    }
}
