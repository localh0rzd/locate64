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
//! Each row is saved when it is committed (ADR-0019): the whole list goes to
//! the Server, one store per list at a time. A row contributes its last
//! committed valid value; what is only typed, invalid or refused stays in the
//! row and is pending, and an existing link keeps its stored value meanwhile.
//! A list is checked as it is typed, with the same rules the Server applies
//! ([`WebLinkRule::new`]). "Try a path" runs [`web_link`], the function the
//! Server resolves Hits with, over the rows as edited, so Settings and
//! results agree; [`matching_web_link_rule`] says which row matched.
//!
//! The Server keeps no version of a list, so the last store wins. A change
//! made there by someone else is announced (`ServerConfigChanged`); the lists
//! are then read again and merged under what the user has not saved.
//!
//! Which control sends what: a row's fields `WebLinkTyped` on every key and
//! `WebLinkEdited` on Return or focus leaving, a list's add form
//! `WebLinkNewTyped` and `WebLinkAdded`, a row's Remove button
//! `WebLinkRemoved` (answered `WebLinkRemoveConfirmed` or
//! `WebLinkRemoveCancelled`), the test box `WebLinkTestPathEdited`, the
//! section's Retry `WebLinksReloadRequested`. A folder row's "Add a web link
//! for me…" arrives as `OwnWebLinkRequested`.

use super::{SavedKey, SettingsWindowCommand};
use crate::message::{Message, MessageArg};
use crate::web_link::{WebLinkError, WebLinkRule, matching_web_link_rule, web_link};
use std::collections::{BTreeMap, BTreeSet};

/// Whose list: the Admin's (for everyone) or the signed-in User's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum WebLinkScope {
    /// The Admin's links, applied to every viewer.
    Admin,
    /// The User's own links, which win over the Admin's for the same prefix.
    Own,
}

/// A Web link as typed or as the Server lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
    /// Names the row in its list while others are added, removed or read
    /// anew; the row's events carry it.
    pub id: u64,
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
    /// What the add form holds.
    pub new: WebLinkText,
    /// The removal awaiting the user's confirmation.
    pub removal: Option<WebLinkRemovalView>,
    /// A store is in flight.
    pub saving: bool,
    /// Why the last store failed (`settings-web-links-error-store`).
    pub error: Option<Message>,
}

/// "Remove this web link?": answered with `WebLinkRemoveConfirmed` or
/// `WebLinkRemoveCancelled`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct WebLinkRemovalView {
    /// The row (`WebLinkRowView::id`).
    pub id: u64,
    /// The question (`settings-web-links-remove-question`).
    pub question: Message,
    /// The confirming button's text (`settings-web-links-remove`).
    pub confirm: Message,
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
    /// The own row "Add a web link for me…" added (its id), for the host to
    /// focus: its URL is still to type.
    pub focused_own_row: Option<u64>,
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

/// What the user did to a list.
pub(super) enum WebLinkChange {
    /// A row's fields were typed into.
    Typed(u64, WebLinkText),
    /// A row's edit was committed.
    Commit(u64, WebLinkText),
    /// The add form was typed into.
    NewTyped(WebLinkText),
    /// The add form was confirmed.
    Add(WebLinkText),
    /// A row's Remove button: ask.
    Remove(u64),
    RemoveConfirmed,
    RemoveCancelled,
}

#[derive(Clone)]
struct Row {
    /// Names the row while others are added and removed.
    id: u64,
    /// The fields as typed.
    text: WebLinkText,
    /// What the row puts into the list: its last committed valid value.
    /// `None` leaves it out (a new row that was never valid).
    value: Option<WebLinkText>,
    /// What the Server has of it.
    stored: Option<WebLinkText>,
    /// The fields of a row without a value in which nothing was typed yet.
    blank: WebLinkText,
    /// The Server's refusal of the text.
    errors: Vec<WebLinkFieldError>,
    /// The user committed the text as it is: it becomes the value once the
    /// list can take it.
    committed: bool,
    /// What was sent in stores that were never answered: the Server may have
    /// any of it.
    unanswered: Vec<WebLinkText>,
}

/// Whether two links are one to the Server.
fn same(a: &WebLinkText, b: &WebLinkText) -> bool {
    a.url == b.url && prefix_key(&a.prefix) == prefix_key(&b.prefix)
}

/// Gives the rows the values wanted for them (by place), as far as no two
/// rows then have one prefix. One that would clash keeps what it has; of two
/// wanted ones the later gives way.
fn take_values(rows: &mut [Row], mut wanted: Vec<(usize, WebLinkText)>) {
    loop {
        let mut keys: Vec<(bool, usize, Option<String>)> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let new = wanted.iter().find(|(w, _)| *w == i).map(|(_, link)| link);
                let link = new.or(row.value.as_ref());
                (new.is_some(), i, link.and_then(|l| prefix_key(&l.prefix)))
            })
            .collect();
        // the values that stay come first
        keys.sort_by_key(|(new, i, _)| (*new, *i));
        let mut seen = BTreeSet::new();
        let clash = keys.into_iter().find_map(|(new, i, key)| {
            let taken = !seen.insert(key?);
            (new && taken).then_some(i)
        });
        match clash {
            Some(i) => wanted.retain(|(w, _)| *w != i),
            None => break,
        }
    }
    for (i, link) in wanted {
        rows[i].value = Some(link);
    }
}

impl Row {
    fn typed(&self) -> bool {
        self.text != *self.value.as_ref().unwrap_or(&self.blank)
    }

    /// Typed and not committed, or committed and neither stored nor on its way.
    fn pending(&self, sending: bool) -> bool {
        self.typed() || (!sending && self.value != self.stored)
    }

    fn set_text(&mut self, text: WebLinkText) {
        if self.text != text {
            self.text = text;
            self.errors.clear();
            self.committed = false;
        }
    }
}

struct Sending {
    /// The rows of the list as it was sent, in its order.
    rows: Vec<(u64, WebLinkText)>,
    /// The store is the wizard's: the row it took and what was there.
    wizard: Option<(u64, Option<Row>)>,
}

#[derive(Default)]
struct ListState {
    /// What the Server has.
    server: Vec<WebLinkText>,
    rows: Vec<Row>,
    /// Confirmed removals the Server has not taken, with their positions.
    removed: Vec<(usize, Row)>,
    /// The add form.
    new: WebLinkText,
    /// The row whose removal is asked about.
    asking: Option<u64>,
    sending: Option<Sending>,
    /// A store got no answer: what the Server has is not known.
    unsure: bool,
    error: Option<Message>,
    next_id: u64,
}

/// Whether the add form holds something.
fn filled(link: &WebLinkText) -> bool {
    !link.prefix.trim().is_empty() || !link.url.trim().is_empty()
}

impl ListState {
    /// A row at the end that the Server does not have.
    fn push(&mut self, text: WebLinkText, blank: WebLinkText) -> usize {
        self.next_id += 1;
        self.rows.push(Row {
            id: self.next_id,
            text,
            value: None,
            stored: None,
            blank,
            errors: Vec::new(),
            committed: false,
            unanswered: Vec::new(),
        });
        self.rows.len() - 1
    }

    /// A row for a link the Server has.
    fn server_row(&mut self, link: WebLinkText) -> Row {
        self.next_id += 1;
        Row {
            id: self.next_id,
            text: link.clone(),
            value: Some(link.clone()),
            stored: Some(link),
            blank: WebLinkText::default(),
            errors: Vec::new(),
            committed: false,
            unanswered: Vec::new(),
        }
    }

    /// Takes the Server's list, keeping what the user has not saved. A link is
    /// the row that holds it already (a store whose answer was lost), else the
    /// row that had its prefix on the Server; rows the Server does not have
    /// stay after the row they followed.
    fn load(&mut self, links: Vec<WebLinkText>) {
        let mut old: Vec<Option<Row>> = std::mem::take(&mut self.rows)
            .into_iter()
            .map(Some)
            .collect();
        let order: Vec<u64> = old.iter().flatten().map(|r| r.id).collect();
        let mut found: Vec<Option<Row>> = links
            .iter()
            .map(|link| {
                let holds = |r: &Row| r.value.as_ref().is_some_and(|v| same(v, link));
                // committed here, but it had to give way to another row
                let shows = |r: &Row| r.committed && same(&r.text, link);
                let find = |old: &[Option<Row>], is: &dyn Fn(&Row) -> bool| {
                    old.iter().position(|r| r.as_ref().is_some_and(is))
                };
                if let Some(at) = find(&old, &holds).or_else(|| find(&old, &shows)) {
                    return old[at].take();
                }
                // sent, never answered, and changed since
                let sent = |r: &Row| r.unanswered.iter().any(|u| same(u, link));
                let at = find(&old, &sent)?;
                let mut row = old[at].take()?;
                row.stored = Some(link.clone());
                Some(row)
            })
            .collect();
        for (link, row) in links.iter().zip(&mut found) {
            if row.is_none() {
                let key = prefix_key(&link.prefix);
                let at = old.iter().position(|r| {
                    r.as_ref()
                        .and_then(|r| r.stored.as_ref())
                        .is_some_and(|s| prefix_key(&s.prefix) == key)
                });
                *row = at.and_then(|at| old[at].take());
            }
        }
        for (link, row) in links.iter().zip(found) {
            let row = match row {
                Some(mut row) => {
                    if row.committed && same(&row.text, link) {
                        row.value = Some(link.clone());
                    }
                    let typed = row.typed();
                    let unsaved = row.value != row.stored
                        && !row.value.as_ref().is_some_and(|v| same(v, link));
                    if !unsaved {
                        if !typed {
                            row.text = link.clone();
                        }
                        row.value = Some(link.clone());
                    }
                    row.stored = Some(link.clone());
                    row.unanswered.clear();
                    row
                }
                None => self.server_row(link.clone()),
            };
            self.rows.push(row);
        }
        // the user's new rows, and what they did to links removed there
        for (k, row) in old.into_iter().enumerate() {
            let Some(mut row) = row else { continue };
            row.unanswered.clear();
            let unsaved = row.value.is_some() && row.value != row.stored;
            if !unsaved && row.typed() {
                row.value = None;
            } else if !unsaved && row.stored.is_some() {
                continue;
            }
            if row.stored.take().is_some() {
                row.blank = WebLinkText::default();
            }
            let before = order[..k]
                .iter()
                .rev()
                .find_map(|id| self.rows.iter().position(|r| r.id == *id));
            self.rows.insert(before.map_or(0, |i| i + 1), row);
        }
        self.server = links;
        self.unsure = false;
        self.removed.clear();
        self.error = None;
        self.unclash();
    }

    /// Values the Server does not have give way to what it has: a clash with
    /// it leaves the text typed, marked as taken.
    fn unclash(&mut self) {
        let mut wanted = Vec::new();
        for (i, row) in self.rows.iter_mut().enumerate() {
            if row.value != row.stored
                && let Some(value) = std::mem::replace(&mut row.value, row.stored.clone())
            {
                wanted.push((i, value));
            }
        }
        take_values(&mut self.rows, wanted);
    }

    /// The list as committed: what the Server is to have.
    fn committed(&self) -> Vec<(u64, WebLinkText)> {
        self.rows
            .iter()
            .filter_map(|r| Some((r.id, r.value.clone()?)))
            .collect()
    }

    /// The next list to store, unless one is on its way or the Server has it.
    fn flush(&mut self) -> Option<Vec<WebLinkText>> {
        if self.sending.is_some() {
            return None;
        }
        // what an answer just freed can now be taken
        self.accept();
        let rows = self.committed();
        let links: Vec<WebLinkText> = rows.iter().map(|(_, l)| l.clone()).collect();
        if links == self.server && !self.unsure {
            for row in &mut self.rows {
                row.stored = row.value.clone();
            }
            self.removed.clear();
            return None;
        }
        self.error = None;
        self.sending = Some(Sending { rows, wizard: None });
        Some(links)
    }

    /// Gives the committed rows their text as value, as far as the list stays
    /// one the Server can take: a row may wait for another to free its prefix,
    /// and two may swap theirs. A text the Server refused is not sent again
    /// as it is.
    fn accept(&mut self) {
        let wanted = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.committed
                    && r.errors.is_empty()
                    && r.value.as_ref() != Some(&r.text)
                    && WebLinkRule::new(&r.text.prefix, &r.text.url, false).is_ok()
            })
            .map(|(i, r)| (i, r.text.clone()))
            .collect();
        take_values(&mut self.rows, wanted);
    }

    fn at(&self, id: u64) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    fn change(&mut self, change: WebLinkChange) -> Option<Vec<WebLinkText>> {
        match change {
            WebLinkChange::Typed(id, text) => {
                let index = self.at(id)?;
                self.rows[index].set_text(text);
                None
            }
            WebLinkChange::Commit(id, text) => {
                let index = self.at(id)?;
                let row = &mut self.rows[index];
                row.set_text(text);
                row.committed = true;
                self.accept();
                self.flush()
            }
            WebLinkChange::NewTyped(text) => {
                self.new = text;
                None
            }
            WebLinkChange::Add(text) => {
                self.new = WebLinkText::default();
                let index = self.push(text, WebLinkText::default());
                self.rows[index].committed = true;
                self.accept();
                self.flush()
            }
            WebLinkChange::Remove(id) => {
                self.asking = Some(self.rows[self.at(id)?].id);
                None
            }
            WebLinkChange::RemoveConfirmed => {
                let asked = self.asking.take()?;
                let index = self.at(asked)?;
                let row = self.rows.remove(index);
                self.removed.push((index, row));
                self.accept();
                self.flush()
            }
            WebLinkChange::RemoveCancelled => {
                self.asking = None;
                None
            }
        }
    }

    /// Removals the Server did not take come back.
    fn restore_removed(&mut self) {
        for (at, mut row) in std::mem::take(&mut self.removed).into_iter().rev() {
            let Some(stored) = row.stored.clone() else {
                continue;
            };
            row.text = stored.clone();
            row.value = Some(stored);
            row.errors.clear();
            row.committed = false;
            self.rows.insert(at.min(self.rows.len()), row);
        }
        // what took their prefixes meanwhile gives way again
        self.unclash();
    }

    /// The row the wizard's `link` took goes back to what it was, but for
    /// what was typed in it since.
    fn undo_wizard(&mut self, id: u64, before: Option<Row>, link: Option<WebLinkText>) {
        let Some(i) = self.rows.iter().position(|r| r.id == id) else {
            return;
        };
        let row = &mut self.rows[i];
        let untouched = Some(&row.text) == link.as_ref();
        match before {
            Some(before) => {
                row.value = before.value;
                if untouched {
                    row.text = before.text;
                    row.errors = before.errors;
                    row.committed = before.committed;
                }
                // nothing of the user's in it: it takes what the Server has
                if row.value == row.stored && !row.typed() {
                    row.unanswered.clear();
                }
            }
            None if untouched => {
                self.rows.remove(i);
            }
            None => row.value = None,
        }
    }

    /// Takes the Server's refusal of rows of the list sent: they give up their
    /// value and keep their text. Whether the list is now another one, worth
    /// sending.
    fn refused(&mut self, sent: &[(u64, WebLinkText)], errors: Vec<WebLinkFieldError>) -> bool {
        let mut another = false;
        for error in errors {
            let Some((id, link)) = sent.get(error.index) else {
                continue;
            };
            let Some(row) = self.rows.iter_mut().find(|r| r.id == *id) else {
                another |= self.removed.iter().any(|(_, r)| r.id == *id);
                continue;
            };
            if row.text == *link {
                row.errors.push(error);
            }
            if row.value.as_ref() != Some(link) {
                another = true;
            } else if row.value != row.stored {
                row.value = row.stored.clone();
                another = true;
            }
        }
        another
    }

    /// The store of `sent` got no answer: the Server may have any of it.
    fn unanswered(&mut self, sent: &[(u64, WebLinkText)]) {
        self.unsure = true;
        for row in &mut self.rows {
            let link = sent.iter().find(|(i, _)| *i == row.id).map(|(_, l)| l);
            let new = link.filter(|l| Some(*l) != row.stored.as_ref());
            row.unanswered.extend(new.cloned());
        }
        self.error = Some(Message::plain("settings-web-links-error-store"));
    }

    /// The answer to the store on its way; the next list to store, if any.
    fn stored(&mut self, result: Result<(), WebLinksFailure>) -> Option<Vec<WebLinkText>> {
        let sending = self.sending.take()?;
        match result {
            Ok(()) => {
                let sent = |id: u64| {
                    let row = sending.rows.iter().find(|(i, _)| *i == id);
                    row.map(|(_, link)| link.clone())
                };
                self.server = sending.rows.iter().map(|(_, l)| l.clone()).collect();
                self.unsure = false;
                for row in &mut self.rows {
                    row.stored = sent(row.id);
                    row.unanswered.clear();
                }
                for (_, row) in &mut self.removed {
                    row.stored = sent(row.id);
                }
                self.removed.retain(|(_, r)| r.stored.is_some());
                self.error = None;
                self.flush()
            }
            // the wizard says why itself; its link is no edit of this list
            Err(failure) if sending.wizard.is_some() => {
                let (id, before) = sending.wizard?;
                let rejected = matches!(failure, WebLinksFailure::Rejected(_));
                if !rejected {
                    self.unanswered(&sending.rows);
                }
                let link = sending.rows.into_iter().find(|(i, _)| *i == id);
                self.undo_wizard(id, before, link.map(|(_, link)| link));
                self.unclash();
                // what was committed meanwhile still goes, when the Server is there
                if rejected {
                    return self.flush();
                }
                self.restore_removed();
                None
            }
            Err(WebLinksFailure::Rejected(errors)) => {
                if self.refused(&sending.rows, errors) {
                    self.unclash();
                    return self.flush();
                }
                // nothing to leave out, so nothing to point at
                if self.rows.iter().all(|r| r.errors.is_empty()) {
                    self.error = Some(Message::plain("settings-web-links-error-store"));
                }
                self.restore_removed();
                None
            }
            Err(WebLinksFailure::Failed) => {
                self.unanswered(&sending.rows);
                self.restore_removed();
                None
            }
        }
    }

    /// Whether the store on its way leaves something committed behind.
    fn queued(&self) -> bool {
        self.sending.as_ref().is_some_and(|sending| {
            let sent = sending.rows.iter().map(|(_, l)| l);
            !sent.eq(self.committed().iter().map(|(_, l)| l))
        })
    }

    /// Whether something here is not saved and not on its way.
    fn pending(&self) -> bool {
        filled(&self.new) || self.rows.iter().any(|r| r.pending(self.sending.is_some()))
    }

    /// The footer's Save: takes the add form as a row and commits every row.
    fn save(&mut self) -> Option<Vec<WebLinkText>> {
        let new = std::mem::take(&mut self.new);
        if filled(&new) {
            self.push(new, WebLinkText::default());
        }
        // it asks the Server again, whatever it said before
        for row in &mut self.rows {
            row.errors.clear();
            row.committed = true;
        }
        self.accept();
        self.flush()
    }

    /// Drops what is pending; nothing is written for it.
    fn discard(&mut self) {
        let sending = self.sending.is_some();
        self.new = WebLinkText::default();
        self.asking = None;
        self.error = None;
        self.rows.retain_mut(|row| {
            if !sending {
                row.value = row.stored.clone();
            }
            let Some(value) = &row.value else {
                return false;
            };
            row.text = value.clone();
            row.errors.clear();
            true
        });
    }

    /// Whether the store on its way took the row for the wizard, whose link
    /// has no mark.
    fn is_wizards(&self, id: u64) -> bool {
        let wizard = self.sending.as_ref().and_then(|s| s.wizard.as_ref());
        wizard.is_some_and(|(row, _)| *row == id)
    }

    /// The rows whose change the store on its way carries, with their text as
    /// sent.
    fn sent_changes(&self) -> Vec<(u64, String)> {
        let Some(sending) = &self.sending else {
            return Vec::new();
        };
        sending
            .rows
            .iter()
            .filter(|(id, _)| !self.is_wizards(*id))
            .filter(|(id, link)| {
                let row = self.rows.iter().find(|r| r.id == *id);
                // what an unanswered store may have left there is replaced too
                row.is_some_and(|r| r.stored.as_ref() != Some(link) || !r.unanswered.is_empty())
            })
            .map(|(id, link)| (*id, row_value(link)))
            .collect()
    }

    /// The problems of each row, found here. Of two rows with one prefix the
    /// one still being edited is marked.
    fn local_problems(&self) -> Vec<(Option<WebLinkProblem>, Option<WebLinkProblem>)> {
        let mut problems = vec![(None, None); self.rows.len()];
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        order.sort_by_key(|&i| self.rows[i].typed());
        let mut seen = BTreeSet::new();
        for i in order {
            let r = &self.rows[i].text;
            problems[i] = match WebLinkRule::new(&r.prefix, &r.url, false) {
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
            };
        }
        // text the list cannot take: another row still holds its prefix, though
        // it no longer shows it
        for (i, row) in self.rows.iter().enumerate() {
            let waits = row.value.as_ref() != Some(&row.text);
            if !waits || problems[i] != (None, None) {
                continue;
            }
            let key = prefix_key(&row.text.prefix);
            let held = self.rows.iter().enumerate().any(|(j, other)| {
                let value = other.value.as_ref();
                j != i && value.and_then(|v| prefix_key(&v.prefix)) == key
            });
            if held && key.is_some() {
                problems[i].0 = Some(WebLinkProblem::DuplicatePrefix);
            }
        }
        problems
    }

    fn view(&self, editable: bool) -> WebLinkListView {
        let local = self.local_problems();
        let rows: Vec<WebLinkRowView> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let server = |field| {
                    r.errors
                        .iter()
                        .find(|e| e.field == field)
                        .map(|e| e.problem)
                };
                WebLinkRowView {
                    id: r.id,
                    prefix: r.text.prefix.clone(),
                    url: r.text.url.clone(),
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
        let removal = self.asking.and_then(|id| {
            let row = &self.rows[self.at(id)?];
            let link = row.stored.as_ref().unwrap_or(&row.text);
            let name = if link.prefix.is_empty() {
                &link.url
            } else {
                &link.prefix
            };
            Some(WebLinkRemovalView {
                id,
                question: Message {
                    id: "settings-web-links-remove-question",
                    args: vec![("prefix", MessageArg::Text(name.clone()))],
                },
                confirm: Message::plain("settings-web-links-remove"),
            })
        });
        WebLinkListView {
            editable,
            rows,
            new: self.new.clone(),
            removal,
            saving: self.sending.is_some(),
            error: self.error.clone(),
        }
    }

    /// The rows that make valid rules.
    fn rules(&self, own: bool) -> Vec<(usize, WebLinkRule)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let rule = WebLinkRule::new(&r.text.prefix, &r.text.url, own);
                Some((i, rule.ok()?))
            })
            .collect()
    }
}

/// A row's text, to see whether it is still what was saved.
fn row_value(link: &WebLinkText) -> String {
    format!("{}\n{}", link.prefix, link.url)
}

fn load_command(server: &str) -> SettingsWindowCommand {
    SettingsWindowCommand::LoadWebLinks {
        storage: Default::default(),
        pin: None,
        server: server.to_string(),
    }
}

/// `drain_commands` fills in the Server's token storage and pin.
fn store_command(
    server: &str,
    scope: WebLinkScope,
    links: Vec<WebLinkText>,
) -> SettingsWindowCommand {
    let server = server.to_string();
    match scope {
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
    focused_own_row: Option<u64>,
    /// The Server changed the lists while a store was on its way.
    stale: bool,
    /// `LoadWebLinks` not answered yet.
    loads: u32,
    /// A store began while one was: its answer may be older than the store.
    spoiled: bool,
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
                    state.load(server)
                })
            })
            .collect()
    }

    /// Where the Admin's list of `server` stands, for the wizard.
    pub(super) fn admin_status(&self, server: &str) -> super::wizard::LinksStatus {
        use super::wizard::LinksStatus;
        match self.servers.get(server) {
            Some(s) if s.phase == Phase::Loaded => LinksStatus::Loaded {
                saving: s.admin.sending.is_some(),
                rows: s.admin.committed().into_iter().map(|(_, l)| l).collect(),
            },
            Some(s) if s.phase == Phase::Failed => LinksStatus::Failed,
            _ => LinksStatus::Loading,
        }
    }

    /// The wizard's Web link: `link` is added to the Admin's list (the row
    /// with its prefix replaced) and the list stored; what is only typed in
    /// other rows stays behind. The link's place in the list sent and the
    /// command; `None` unless the list is loaded and idle.
    pub(super) fn store_appended(
        &mut self,
        server: &str,
        link: WebLinkText,
    ) -> Option<(usize, SettingsWindowCommand)> {
        let state = self.servers.get_mut(server)?;
        let list = &mut state.admin;
        if state.phase != Phase::Loaded || list.sending.is_some() {
            return None;
        }
        let key = prefix_key(&link.prefix)?;
        let at = list.rows.iter().position(|r| {
            r.value
                .as_ref()
                .is_some_and(|v| prefix_key(&v.prefix).as_deref() == Some(key.as_str()))
        });
        let (i, before) = match at {
            Some(i) => (i, Some(list.rows[i].clone())),
            None => (list.push(link.clone(), WebLinkText::default()), None),
        };
        let row = &mut list.rows[i];
        // what is being typed in the row stays
        if before.is_some() && !row.typed() {
            row.set_text(link.clone());
        }
        row.value = Some(link);
        let id = row.id;
        let rows = list.committed();
        let index = rows.iter().position(|(r, _)| *r == id)?;
        let links = rows.iter().map(|(_, l)| l.clone()).collect();
        list.error = None;
        list.sending = Some(Sending {
            rows,
            wizard: Some((id, before)),
        });
        Some((index, state.store(server, WebLinkScope::Admin, links)))
    }

    /// Retry: `LoadWebLinks` again.
    pub(super) fn reload(&mut self, server: &str) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        if state.phase == Phase::Loading {
            return None;
        }
        state.phase = Phase::Loading;
        Some(state.load(server))
    }

    /// The Server changed the lists: loaded ones are read again, and merged
    /// under what is not saved. While a store is on its way, after it.
    pub(super) fn refresh(&mut self, server: &str) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        if state.phase != Phase::Loaded {
            return None;
        }
        if state.storing() {
            state.stale = true;
            return None;
        }
        Some(state.load(server))
    }

    pub(super) fn loaded(
        &mut self,
        server: &str,
        admin: Vec<WebLinkText>,
        own: Vec<WebLinkText>,
    ) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        if let Some(again) = state.answered_late(server) {
            return again;
        }
        state.phase = Phase::Loaded;
        state.admin.load(admin);
        state.own.load(own);
        for prefix in std::mem::take(&mut state.pending_own) {
            state.add_own_draft(prefix);
        }
        None
    }

    pub(super) fn load_failed(&mut self, server: &str) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        if let Some(again) = state.answered_late(server) {
            return again;
        }
        // a refresh that failed leaves the lists as they were
        if state.phase == Phase::Loading {
            state.phase = Phase::Failed;
        }
        None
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

    /// Changes `server`'s list; ignored when the viewer may not edit it or it
    /// is not loaded. The store to send, if any.
    pub(super) fn change(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        editable: bool,
        change: WebLinkChange,
    ) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        if state.phase != Phase::Loaded || !editable {
            return None;
        }
        let links = state.list_mut(scope).change(change)?;
        Some(state.store(server, scope, links))
    }

    /// What the answer of the store on its way, if it is a success, saves.
    pub(super) fn sent_changes(&self, server: &str, scope: WebLinkScope) -> Vec<(u64, String)> {
        self.list(server, scope)
            .map_or_else(Vec::new, ListState::sent_changes)
    }

    fn list(&self, server: &str, scope: WebLinkScope) -> Option<&ListState> {
        let state = self.servers.get(server)?;
        Some(match scope {
            WebLinkScope::Admin => &state.admin,
            WebLinkScope::Own => &state.own,
        })
    }

    /// The row's text while it is what the Server has and nothing else is
    /// typed in it.
    pub(super) fn saved_text(&self, server: &str, scope: WebLinkScope, id: u64) -> Option<String> {
        let list = self.list(server, scope)?;
        let row = &list.rows[list.at(id)?];
        (!row.typed() && row.value == row.stored).then(|| row_value(&row.text))
    }

    /// The lists with a store on its way, and their rows that it, or the one
    /// queued behind it, changes.
    pub(super) fn saving_marks(&self) -> Vec<SavedKey> {
        let mut keys = Vec::new();
        for server in self.servers.keys() {
            for scope in [WebLinkScope::Admin, WebLinkScope::Own] {
                let Some(list) = self.list(server, scope).filter(|l| l.sending.is_some()) else {
                    continue;
                };
                keys.push(SavedKey::WebLinks {
                    server: server.clone(),
                    scope,
                });
                let changed = list
                    .rows
                    .iter()
                    .filter(|r| r.value.is_some() && !list.is_wizards(r.id))
                    .filter(|r| r.value != r.stored || !r.unanswered.is_empty());
                keys.extend(changed.map(|r| SavedKey::WebLink {
                    server: server.clone(),
                    scope,
                    id: r.id,
                }));
            }
        }
        keys
    }

    /// The answer to a store; what to send next.
    pub(super) fn stored(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        result: Result<(), WebLinksFailure>,
    ) -> Vec<SettingsWindowCommand> {
        let Some(state) = self.servers.get_mut(server) else {
            return Vec::new();
        };
        let next = state.list_mut(scope).stored(result);
        let mut commands = Vec::new();
        commands.extend(next.map(|links| state.store(server, scope, links)));
        if state.stale && !state.storing() {
            state.stale = false;
            commands.push(state.load(server));
        }
        commands
    }

    /// The lists with something pending, of the Servers `listed` (as for the
    /// view).
    pub(super) fn pending(&self, listed: &[(String, bool)]) -> Vec<(String, WebLinkScope)> {
        let mut pending = Vec::new();
        for (server, admin) in listed {
            let Some(state) = self.servers.get(server) else {
                continue;
            };
            if *admin && state.admin.pending() {
                pending.push((server.clone(), WebLinkScope::Admin));
            }
            if state.own.pending() {
                pending.push((server.clone(), WebLinkScope::Own));
            }
        }
        pending
    }

    /// Whether a store of a listed Server is on its way.
    pub(super) fn storing(&self, listed: &[(String, bool)]) -> bool {
        listed
            .iter()
            .any(|(s, _)| self.servers.get(s).is_some_and(ServerState::storing))
    }

    /// Whether a list of a listed Server holds something committed that the
    /// store on its way does not carry.
    pub(super) fn queued(&self, listed: &[(String, bool)]) -> bool {
        listed
            .iter()
            .filter_map(|(s, _)| self.servers.get(s))
            .any(|s| s.admin.queued() || s.own.queued())
    }

    /// The footer's Save of one list.
    pub(super) fn save(
        &mut self,
        server: &str,
        scope: WebLinkScope,
    ) -> Option<SettingsWindowCommand> {
        let state = self.servers.get_mut(server)?;
        let links = state.list_mut(scope).save()?;
        Some(state.store(server, scope, links))
    }

    pub(super) fn discard(&mut self, server: &str, scope: WebLinkScope) {
        if let Some(state) = self.servers.get_mut(server) {
            state.list_mut(scope).discard();
        }
    }

    /// The window went: what was not committed goes with it.
    pub(super) fn discard_all(&mut self) {
        for state in self.servers.values_mut() {
            state.admin.discard();
            state.own.discard();
            state.focused_own_row = None;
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
    fn list_mut(&mut self, scope: WebLinkScope) -> &mut ListState {
        match scope {
            WebLinkScope::Admin => &mut self.admin,
            WebLinkScope::Own => &mut self.own,
        }
    }

    fn storing(&self) -> bool {
        self.admin.sending.is_some() || self.own.sending.is_some()
    }

    /// `LoadWebLinks`, counted until its answer.
    fn load(&mut self, server: &str) -> SettingsWindowCommand {
        self.loads += 1;
        load_command(server)
    }

    /// The store of a list that was just marked as sending.
    fn store(
        &mut self,
        server: &str,
        scope: WebLinkScope,
        links: Vec<WebLinkText>,
    ) -> SettingsWindowCommand {
        self.spoiled |= self.loads > 0;
        store_command(server, scope, links)
    }

    /// Takes one answer of `LoadWebLinks`. `Some` when it must not be used:
    /// a store began after it was asked. The lists are asked for again once
    /// every such answer is in, and after the stores.
    fn answered_late(&mut self, server: &str) -> Option<Option<SettingsWindowCommand>> {
        self.loads = self.loads.saturating_sub(1);
        if !self.spoiled {
            return None;
        }
        if self.loads > 0 {
            return Some(None);
        }
        self.spoiled = false;
        if self.storing() {
            self.stale = true;
            return Some(None);
        }
        Some(Some(self.load(server)))
    }

    fn add_own_draft(&mut self, prefix: String) {
        let at = self.own.rows.iter().position(|r| r.text.prefix == prefix);
        let at = at.unwrap_or_else(|| {
            let text = WebLinkText::new(prefix, "");
            self.own.push(text.clone(), text)
        });
        self.focused_own_row = Some(self.own.rows[at].id);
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
