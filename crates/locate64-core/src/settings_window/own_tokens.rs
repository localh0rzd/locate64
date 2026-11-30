//! Web: the signed-in User's own API tokens, listed and revocable. The page
//! is served by the Server, so the host calls `/api/v1/tokens` with the
//! session; no Server URL or token storage is involved.

use super::ListedToken;
use crate::message::Message;

/// The User's own API tokens, as the page shows them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct OwnTokensView {
    /// The tokens, as the Server listed them.
    pub tokens: Vec<ListedToken>,
    /// The list is being fetched.
    pub loading: bool,
    /// Why the last list or revoke failed (`settings-tokens-error-list`,
    /// `settings-tokens-error-revoke`).
    pub error: Option<Message>,
    /// Tokens whose revoke is in flight.
    pub revoking: Vec<i64>,
}

#[derive(Default)]
pub(super) struct OwnTokens {
    tokens: Vec<ListedToken>,
    loading: bool,
    error: Option<Message>,
    revoking: Vec<i64>,
}

impl OwnTokens {
    pub fn view(&self) -> OwnTokensView {
        OwnTokensView {
            tokens: self.tokens.clone(),
            loading: self.loading,
            error: self.error.clone(),
            revoking: self.revoking.clone(),
        }
    }

    /// Starts a listing: loading, and no old error.
    pub fn start_loading(&mut self) {
        self.loading = true;
        self.error = None;
    }

    pub fn listed(&mut self, tokens: Vec<ListedToken>) {
        self.tokens = tokens;
        self.loading = false;
        self.error = None;
    }

    pub fn list_failed(&mut self) {
        self.loading = false;
        self.error = Some(Message::plain("settings-tokens-error-list"));
    }

    /// Whether a revoke should be sent: the token is listed and not already
    /// being revoked.
    pub fn revoke_requested(&mut self, id: i64) -> bool {
        if !self.tokens.iter().any(|t| t.id == id) || self.revoking.contains(&id) {
            return false;
        }
        self.error = None;
        self.revoking.push(id);
        true
    }

    pub fn revoked(&mut self, id: i64) {
        if let Some(i) = self.revoking.iter().position(|r| *r == id) {
            self.revoking.remove(i);
            self.tokens.retain(|t| t.id != id);
        }
    }

    pub fn revoke_failed(&mut self, id: i64) {
        if let Some(i) = self.revoking.iter().position(|r| *r == id) {
            self.revoking.remove(i);
            self.error = Some(Message::plain("settings-tokens-error-revoke"));
        }
    }
}
