//! Web: "What you can search" (a User) and "What guests see" (the Guest): the
//! viewer's own effective Rule set, read-only. The host calls
//! `GET /api/v1/user/effective-rules` (same shape as the Admin's per-User
//! preview) and answers with the previews; the model lists one row per allowed
//! subtree. A Database the viewer cannot see has no row.
//!
//! Which control sends what: opening the category asks for the list once
//! (`LoadOwnEffectiveRules`, answered with `OwnRulesLoaded` or
//! `OwnRulesLoadFailed`); "Reload" sends `OwnRulesReloadRequested`; the
//! Guest's "Sign in to see more" sends `SignInRequested`.

use super::access::{AccessPermission, DatabasePreview, PreviewAccess};
use crate::message::Message;

/// One folder the viewer can search.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct OwnRuleRow {
    /// The Database.
    pub database: String,
    /// The Published path of the subtree (`/` for the whole Database).
    pub path: String,
    /// What the viewer may do there.
    pub permission: AccessPermission,
    /// The pill: `settings-own-rules-content` ("search and open") or
    /// `settings-own-rules-metadata` ("names only").
    pub label: Message,
}

/// The "What you can search" / "What guests see" section.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct OwnRulesView {
    /// The heading: the category's label (`settings-category-what-you-can-search`
    /// or, for the Guest, `settings-category-what-guests-see`).
    pub title: Message,
    /// The folders, in the Server's order.
    pub rows: Vec<OwnRuleRow>,
    /// The list is being fetched.
    pub loading: bool,
    /// Why the last fetch failed (`settings-own-rules-error-load`).
    pub error: Option<Message>,
    /// The line saying the Admin sets these (`settings-own-rules-admin-sets`).
    pub admin_note: Message,
    /// Offer "Sign in to see more" (the Guest).
    pub sign_in: bool,
}

#[derive(Default)]
pub(super) struct OwnRules {
    previews: Vec<DatabasePreview>,
    requested: bool,
    loading: bool,
    failed: bool,
}

impl OwnRules {
    /// Whether a load was ever asked for.
    pub fn requested(&self) -> bool {
        self.requested
    }

    /// Whether the first load should be sent now; marks it started.
    pub fn first_request(&mut self) -> bool {
        if self.requested {
            return false;
        }
        self.start_loading();
        true
    }

    pub fn start_loading(&mut self) {
        self.requested = true;
        self.loading = true;
        self.failed = false;
    }

    pub fn loaded(&mut self, previews: Vec<DatabasePreview>) {
        self.previews = previews;
        self.loading = false;
        self.failed = false;
    }

    pub fn load_failed(&mut self) {
        self.loading = false;
        self.failed = true;
    }

    pub fn view(&self, guest: bool) -> OwnRulesView {
        let rows = self
            .previews
            .iter()
            .filter(|p| p.access != PreviewAccess::None)
            .flat_map(|p| {
                p.allow.iter().map(|a| OwnRuleRow {
                    database: p.database.clone(),
                    path: a.path.clone(),
                    permission: a.permission,
                    label: Message::plain(match a.permission {
                        AccessPermission::Content => "settings-own-rules-content",
                        AccessPermission::Metadata => "settings-own-rules-metadata",
                    }),
                })
            })
            .collect();
        OwnRulesView {
            title: Message::plain(if guest {
                "settings-category-what-guests-see"
            } else {
                "settings-category-what-you-can-search"
            }),
            rows,
            loading: self.loading,
            error: self
                .failed
                .then(|| Message::plain("settings-own-rules-error-load")),
            admin_note: Message::plain("settings-own-rules-admin-sets"),
            sign_in: guest,
        }
    }
}
