//! The Web links section (ADR-0016): the Admin's list of Published path
//! prefix to URL, editable by the Admin and read-only for a User, and a
//! User's own list. The lists live on the Server; the host loads both with
//! `LoadWebLinks` (`GET /api/v1/web-links`, answered `{admin, own}`) and
//! replaces one with `StoreAdminWebLinks` (`PUT /api/v1/admin/web-links`) or
//! `StoreOwnWebLinks` (`PUT /api/v1/web-links/own`), each with `{links:
//! [{prefix, url}]}`; a 400 `invalid_web_links` names `links[i].prefix` or
//! `links[i].url` with a problem (`invalid_prefix`, `invalid_url`,
//! `duplicate_prefix`), which the host passes on as
//! [`WebLinksFailure::Rejected`].
//!
//! Rows are edited locally and stored together ("Save"), so a list is
//! checked here as it is typed, with the same rules the Server applies
//! ([`WebLinkRule::new`]). "Try a path" runs [`web_link`], the function the
//! Server resolves Hits with, over the rows as edited, so Settings and
//! results agree; [`matching_web_link_rule`] says which row matched.
//!
//! Which control sends what: a list's add form `WebLinkAdded`, a row's
//! fields `WebLinkEdited`, its delete button `WebLinkRemoved`, a list's Save
//! `WebLinksSaveRequested`, the test box `WebLinkTestPathEdited`, the
//! section's Retry `WebLinksReloadRequested`. A folder row's "Add a web link
//! for me…" arrives as `OwnWebLinkRequested`.

use super::SettingsWindowCommand;
use crate::message::Message;
use crate::web_link::{WebLinkError, WebLinkRule, matching_web_link_rule, web_link};
use std::collections::{BTreeMap, BTreeSet};

/// Whose list: the Admin's (for everyone) or the signed-in User's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum WebLinkScope {
    /// The Admin's links, applied to every viewer.
    Admin,
    /// The User's own links, which win over the Admin's for the same prefix.
    Own,
}

/// A Web link as typed or as the Server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct WebLinkText {
    /// The Published-path prefix.
    pub prefix: String,
    /// The URL it is served at.
    pub url: String,
}

impl WebLinkText {
    /// A link from its two texts.
    pub fn new(prefix: impl Into<String>, url: impl Into<String>) -> WebLinkText {
        WebLinkText {
            prefix: prefix.into(),
            url: url.into(),
        }
    }
}

/// Which field of a row the Server refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum WebLinkField {
    /// `links[i].prefix`.
    Prefix,
    /// `links[i].url`.
    Url,
}

/// What the Server found wrong with a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum WebLinkProblem {
    /// `invalid_prefix`.
    InvalidPrefix,
    /// `invalid_url`.
    InvalidUrl,
    /// `duplicate_prefix`.
    DuplicatePrefix,
}

impl WebLinkProblem {
    fn message(self) -> Message {
        Message::plain(match self {
            WebLinkProblem::InvalidPrefix => "settings-web-links-error-invalid-prefix",
            WebLinkProblem::InvalidUrl => "settings-web-links-error-invalid-url",
            WebLinkProblem::DuplicatePrefix => "settings-web-links-error-duplicate-prefix",
        })
    }
}

/// One field error of a Server's 400, `links[index].field`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct WebLinkFieldError {
    /// The row, as the list was sent.
    pub index: usize,
    /// The field.
    pub field: WebLinkField,
    /// What is wrong.
    pub problem: WebLinkProblem,
}

/// Why a store failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum WebLinksFailure {
    /// The Server refused rows: `invalid_web_links` with its field errors.
    Rejected(Vec<WebLinkFieldError>),
    /// Anything else: not signed in, unreachable, a Server error.
    Failed,
}

/// One row of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinkRowView {
    /// The prefix as typed.
    pub prefix: String,
    /// The URL as typed.
    pub url: String,
    /// What is wrong with the prefix (`settings-web-links-error-invalid-prefix`,
    /// `settings-web-links-error-duplicate-prefix`), by this model or the Server.
    pub prefix_error: Option<Message>,
    /// What is wrong with the URL (`settings-web-links-error-invalid-url`).
    pub url_error: Option<Message>,
}

/// One list of a Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinkListView {
    /// The viewer may edit the list: the Admin's own view of the Admin's list,
    /// and everyone's own list. Otherwise it is read-only.
    pub editable: bool,
    /// The rows, as edited.
    pub rows: Vec<WebLinkRowView>,
    /// The rows differ from what the Server has.
    pub dirty: bool,
    /// A store is in flight.
    pub saving: bool,
    /// Whether Save can be used: edited, every row valid, not saving.
    pub can_save: bool,
    /// Why the last store failed (`settings-web-links-error-store`).
    pub error: Option<Message>,
}

/// The row "try a path" matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinkMatch {
    /// The list.
    pub scope: WebLinkScope,
    /// The row's position in it.
    pub index: usize,
}

/// What "try a path" found.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinkTestView {
    /// The address the path gets; `None` when no row covers it.
    pub url: Option<String>,
    /// The row that decided it.
    pub matched: Option<WebLinkMatch>,
}

/// The Web links of one Server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinksServerView {
    /// The Server's base URL.
    pub url: String,
    /// The lists are being fetched.
    pub loading: bool,
    /// Why they could not be fetched (`settings-web-links-error-load`).
    pub load_error: Option<Message>,
    /// The Admin's list.
    pub admin: WebLinkListView,
    /// The User's own list.
    pub own: WebLinkListView,
    /// The path in the test box.
    pub test_path: String,
    /// The test's answer; `None` while the box is empty.
    pub test: Option<WebLinkTestView>,
    /// The own row "Add a web link for me…" added, for the host to focus
    /// (its URL is still to type).
    pub focused_own_row: Option<usize>,
}

/// The Web links section; `None` in the view for the Guest.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinksView {
    /// One entry per Server the viewer is signed in to.
    pub servers: Vec<WebLinksServerView>,
}

/// A Published-path prefix in the form the Server compares it, `None` when it
/// is not a valid prefix.
pub(super) fn prefix_key(prefix: &str) -> Option<String> {
    // the URL is a placeholder: only the prefix is asked about
    WebLinkRule::new(prefix, "http://x", false)
        .ok()
        .map(|r| r.prefix().to_string())
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Loading,
    Failed,
    Loaded,
}

#[derive(Default)]
struct ListState {
    saved: Vec<WebLinkText>,
    rows: Vec<WebLinkText>,
    saving: bool,
    server_errors: Vec<WebLinkFieldError>,
    error: Option<Message>,
}

impl ListState {
    fn set(&mut self, rows: Vec<WebLinkText>) {
        self.saved = rows.clone();
        self.rows = rows;
        self.saving = false;
        self.server_errors.clear();
        self.error = None;
    }

    fn edited(&mut self) {
        self.server_errors.clear();
        self.error = None;
    }

    /// The problems of each row, found here.
    fn local_problems(&self) -> Vec<(Option<WebLinkProblem>, Option<WebLinkProblem>)> {
        let mut seen = BTreeSet::new();
        self.rows
            .iter()
            .map(|r| match WebLinkRule::new(&r.prefix, &r.url, false) {
                Ok(rule) => (
                    (!seen.insert(rule.prefix().to_string()))
                        .then_some(WebLinkProblem::DuplicatePrefix),
                    None,
                ),
                Err(WebLinkError::InvalidPrefix) => {
                    // an unusable URL is reported too
                    let url = WebLinkRule::new("/", &r.url, false)
                        .is_err()
                        .then_some(WebLinkProblem::InvalidUrl);
                    (Some(WebLinkProblem::InvalidPrefix), url)
                }
                Err(WebLinkError::InvalidUrl) => (None, Some(WebLinkProblem::InvalidUrl)),
            })
            .collect()
    }

    fn valid(&self) -> bool {
        self.local_problems()
            .iter()
            .all(|(p, u)| p.is_none() && u.is_none())
    }

    fn view(&self, editable: bool) -> WebLinkListView {
        let local = self.local_problems();
        let rows: Vec<WebLinkRowView> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let server = |field| {
                    self.server_errors
                        .iter()
                        .find(|e| e.index == i && e.field == field)
                        .map(|e| e.problem)
                };
                WebLinkRowView {
                    prefix: r.prefix.clone(),
                    url: r.url.clone(),
                    prefix_error: local[i]
                        .0
                        .or_else(|| server(WebLinkField::Prefix))
                        .map(WebLinkProblem::message),
                    url_error: local[i]
                        .1
                        .or_else(|| server(WebLinkField::Url))
                        .map(WebLinkProblem::message),
                }
            })
            .collect();
        let dirty = self.rows != self.saved;
        WebLinkListView {
            editable,
            can_save: editable && dirty && !self.saving && self.valid(),
            dirty,
            saving: self.saving,
            rows,
            error: self.error.clone(),
        }
    }

    /// The rows that make valid rules.
    fn rules(&self, own: bool) -> Vec<(usize, WebLinkRule)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((i, WebLinkRule::new(&r.prefix, &r.url, own).ok()?)))
            .collect()
    }
}

#[derive(Default)]
struct ServerState {
    phase: Phase,
    admin: ListState,
    own: ListState,
    test_path: String,
    /// Prefixes asked for with "Add a web link for me…" before the lists loaded.
    pending_own: Vec<String>,
    focused_own_row: Option<usize>,
}

#[derive(Default)]
pub(super) struct WebLinksSection {
    servers: BTreeMap<String, ServerState>,
}

impl WebLinksSection {
    /// `LoadWebLinks` for each of `servers` not asked yet.
    pub(super) fn load_needed<'a>(
        &mut self,
        servers: impl IntoIterator<Item = &'a str>,
    ) -> Vec<SettingsWindowCommand> {
        servers
            .into_iter()
            .filter_map(|server| {
                let state = self.servers.entry(server.to_string()).or_default();
                (state.phase == Phase::Idle).then(|| {
                    state.phase = Phase::Loading;
                    SettingsWindowCommand::LoadWebLinks {
                        storage: Default::default(),
                        pin: None,
                        server: server.to_string(),
                    }
                })
            })
            .collect()
    }

    /// Where the Admin's list of `server` stands, for the wizard.
    pub(super) fn admin_status(&self, server: &str) -> super::wizard::LinksStatus {
        use super::wizard::LinksStatus;
        match self.servers.get(server) {
            Some(s) if s.phase == Phase::Loaded => LinksStatus::Loaded {
                dirty: s.admin.rows != s.admin.saved,
                saving: s.admin.saving,
                rows: s.admin.rows.clone(),
            },
            Some(s) if s.phase == Phase::Failed => LinksStatus::Failed,
            _ => LinksStatus::Loading,
        }
    }

    /// The wizard's Web link: `link` is added to the Admin's list (its row
    /// replaced when the prefix is there) and the list stored. The row and
    /// the command; `None` unless the list is loaded, saved and idle.
    pub(super) fn store_appended(
        &mut self,
        server: &str,
        link: WebLinkText,
    ) -> Option<(usize, SettingsWindowCommand)> {
        let state = self.servers.get_mut(server)?;
        let list = &mut state.admin;
        if state.phase != Phase::Loaded || list.saving || list.rows != list.saved {
            return None;
        }
        let key = prefix_key(&link.prefix)?;
        let at = list
            .rows
            .iter()
            .position(|r| prefix_key(&r.prefix).as_deref() == Some(key.as_str()));
        let index = match at {
            Some(i) => {
                list.rows[i] = link;
                i
            }
            None => {
                list.rows.push(link);
                list.rows.len() - 1
            }
        };
        list.edited();
        list.saving = true;
        Some((
            index,
            SettingsWindowCommand::StoreAdminWebLinks {
                storage: Default::default(),
                pin: None,
                server: server.to_string(),
                links: list.rows.clone(),
            },
        ))
    }

    /// Drops the edits of the Admin's list: the rows are what the Server has.
    pub(super) fn discard_admin_edits(&mut self, server: &str) {
        if let Some(state) = self.servers.get_mut(server) {
            let saved = state.admin.saved.clone();
            state.admin.set(saved);
        }
    }

    /// Retry: `LoadWebLinks` again.
    pub(super) fn reload(&mut self, server: &str) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        if state.phase == Phase::Loading {
            return None;
        }
        state.phase = Phase::Loading;
        Some(SettingsWindowCommand::LoadWebLinks {
            storage: Default::default(),
            pin: None,
            server: server.to_string(),
        })
    }

    /// Loads the lists again when they are loaded, saved and idle: edits
    /// that wait are not thrown away.
    pub(super) fn reload_if_clean(&mut self, server: &str) -> Option<SettingsWindowCommand> {
        let state = self.servers.get(server)?;
        let clean = state.phase == Phase::Loaded
            && !state.admin.saving
            && !state.own.saving
            && state.admin.rows == state.admin.saved
            && state.own.rows == state.own.saved;
        if clean { self.reload(server) } else { None }
    }

    pub(super) fn loaded(&mut self, server: &str, admin: Vec<WebLinkText>, own: Vec<WebLinkText>) {
        let Some(state) = self.servers.get_mut(server) else {
            return;
        };
        state.phase = Phase::Loaded;
        state.admin.set(admin);
        state.own.set(own);
        for prefix in std::mem::take(&mut state.pending_own) {
            state.add_own_draft(prefix);
        }
    }

    pub(super) fn load_failed(&mut self, server: &str) {
        if let Some(state) = self.servers.get_mut(server) {
            state.phase = Phase::Failed;
        }
    }

    /// "Add a web link for me…": a row for `prefix` is added to the own list.
    pub(super) fn own_requested(&mut self, server: &str, prefix: String) {
        let state = self.servers.entry(server.to_string()).or_default();
        if state.phase == Phase::Loaded {
            state.add_own_draft(prefix);
        } else {
            state.pending_own.push(prefix);
        }
    }

    fn list(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        editable: bool,
    ) -> Option<&mut ListState> {
        let state = self.servers.get_mut(server)?;
        if state.phase != Phase::Loaded || !editable {
            return None;
        }
        Some(match scope {
            WebLinkScope::Admin => &mut state.admin,
            WebLinkScope::Own => &mut state.own,
        })
    }

    /// Edits `server`'s list; ignored when the viewer may not edit it.
    pub(super) fn edit(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        editable: bool,
        change: impl FnOnce(&mut Vec<WebLinkText>),
    ) {
        if let Some(list) = self.list(server, scope, editable) {
            change(&mut list.rows);
            list.edited();
            if scope == WebLinkScope::Own {
                // positions moved: the row asked for is no longer known
                self.servers
                    .get_mut(server)
                    .expect("listed")
                    .focused_own_row = None;
            }
        }
    }

    /// Save: the store command when the list is edited and valid.
    pub(super) fn save(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        editable: bool,
    ) -> Option<SettingsWindowCommand> {
        let list = self.list(server, scope, editable)?;
        if list.saving || list.rows == list.saved || !list.valid() {
            return None;
        }
        list.saving = true;
        list.error = None;
        list.server_errors.clear();
        let links = list.rows.clone();
        let server = server.to_string();
        Some(match scope {
            WebLinkScope::Admin => SettingsWindowCommand::StoreAdminWebLinks {
                server,
                storage: Default::default(),
                pin: None,
                links,
            },
            WebLinkScope::Own => SettingsWindowCommand::StoreOwnWebLinks {
                server,
                storage: Default::default(),
                pin: None,
                links,
            },
        })
    }

    pub(super) fn stored(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        result: Result<(), WebLinksFailure>,
    ) {
        let Some(state) = self.servers.get_mut(server) else {
            return;
        };
        let list = match scope {
            WebLinkScope::Admin => &mut state.admin,
            WebLinkScope::Own => &mut state.own,
        };
        if !list.saving {
            return;
        }
        list.saving = false;
        match result {
            Ok(()) => {
                list.saved = list.rows.clone();
                list.edited();
            }
            Err(WebLinksFailure::Rejected(errors)) => {
                list.server_errors = errors;
                list.error = None;
            }
            Err(WebLinksFailure::Failed) => {
                list.error = Some(Message::plain("settings-web-links-error-store"));
            }
        }
    }

    pub(super) fn set_test_path(&mut self, server: &str, path: String) {
        if let Some(state) = self.servers.get_mut(server) {
            state.test_path = path;
        }
    }

    pub(super) fn view(&self, servers: &[(String, bool)]) -> WebLinksView {
        let blank = ServerState::default();
        WebLinksView {
            servers: servers
                .iter()
                .map(|(url, admin)| {
                    let state = self.servers.get(url).unwrap_or(&blank);
                    WebLinksServerView {
                        url: url.clone(),
                        loading: state.phase == Phase::Loading,
                        load_error: (state.phase == Phase::Failed)
                            .then(|| Message::plain("settings-web-links-error-load")),
                        admin: state.admin.view(*admin),
                        own: state.own.view(true),
                        test_path: state.test_path.clone(),
                        test: state.test(),
                        focused_own_row: state.focused_own_row,
                    }
                })
                .collect(),
        }
    }
}

impl ServerState {
    fn add_own_draft(&mut self, prefix: String) {
        self.own.edited();
        self.focused_own_row = match self.own.rows.iter().position(|r| r.prefix == prefix) {
            Some(i) => Some(i),
            None => {
                self.own.rows.push(WebLinkText::new(prefix, ""));
                Some(self.own.rows.len() - 1)
            }
        };
    }

    /// The test box's answer over the rows as edited that are valid: the
    /// Admin's, then the User's own.
    fn test(&self) -> Option<WebLinkTestView> {
        if self.test_path.is_empty() {
            return None;
        }
        let mut rules = Vec::new();
        let mut origin = Vec::new();
        for (scope, own, list) in [
            (WebLinkScope::Admin, false, &self.admin),
            (WebLinkScope::Own, true, &self.own),
        ] {
            for (index, rule) in list.rules(own) {
                rules.push(rule);
                origin.push(WebLinkMatch { scope, index });
            }
        }
        let matched = matching_web_link_rule(&self.test_path, &rules).map(|(i, _)| origin[i]);
        Some(WebLinkTestView {
            url: web_link(&self.test_path, &rules),
            matched,
        })
    }
}
