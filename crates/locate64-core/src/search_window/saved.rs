//! Saved searches: the list, the one in use, and keeping them in step with
//! the host's storage.
//!
//! The host answers every `SaveSearch` with `SaveSearchStored` or
//! `SaveSearchFailed`. While a Saved search's save is unanswered, further
//! changes to it are held (the entry shows them at once) and sent as one
//! update after the answer. A failure rolls the entry back to the last
//! version the host confirmed.

use super::{
    Message, MessageArg, SearchWindow, SearchWindowCommand, SearchWindowEvent, SourceHealth,
    ViewSettings,
};
use crate::query::Query;

/// Most History items the Start panel lists.
pub const START_PANEL_HISTORY: usize = 10;

/// Longest Saved search name, in characters: the Server's limit.
pub const MAX_SAVED_SEARCH_NAME_CHARS: usize = 200;

/// Where a Saved search is stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SavedSearchStore {
    /// On this machine.
    #[default]
    Local,
    /// In the User's account on a Server (through the Server API).
    Account {
        /// The Server's name, as in [`super::Source::server`].
        server: String,
    },
}

/// A Saved search's identity: the Server's `id` when it has one, otherwise
/// the store and name. Local ones are unique by name; names are not unique
/// on a Server.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SavedSearchKey {
    /// Where it is stored.
    pub store: SavedSearchStore,
    /// Its name (identifies it while `id` is `None`).
    pub name: String,
    /// The Server's id of an account Saved search; `None` for local ones and
    /// for account ones the Server has not yet created.
    pub id: Option<i64>,
}

/// The one identity rule: the same store and, when both have the Server's
/// id, the same id; when neither has one, the same name; otherwise not the same.
fn same_identity(
    a: (&SavedSearchStore, Option<i64>, &str),
    b: (&SavedSearchStore, Option<i64>, &str),
) -> bool {
    a.0 == b.0
        && match (a.1, b.1) {
            (Some(x), Some(y)) => x == y,
            (None, None) => a.2 == b.2,
            _ => false,
        }
}

impl SavedSearchKey {
    /// Whether both name the same Saved search.
    fn same(&self, other: &SavedSearchKey) -> bool {
        same_identity(
            (&self.store, self.id, &self.name),
            (&other.store, other.id, &other.name),
        )
    }
}

/// A named Query with its view settings. The view settings are keyed per
/// Saved search: they travel with it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SavedSearch {
    /// The name; the Query text unless the User named it.
    pub name: String,
    /// Where it is stored (JSON: `Local` when left out).
    pub store: SavedSearchStore,
    /// The Query text (the chips are a projection of it).
    pub query: String,
    /// The view, columns, sort, Preview state and thumbnail size to restore.
    /// JSON: `view_settings`, the shape of [`saved_search_to_json`](super::saved_search_to_json).
    #[serde(rename = "view_settings")]
    pub settings: ViewSettings,
    /// The Server's id of an account Saved search; `None` for local ones and
    /// until the Server has created it (see `SaveSearchStored`).
    pub id: Option<i64>,
}

impl SavedSearch {
    /// The Saved search's identity.
    pub fn key(&self) -> SavedSearchKey {
        SavedSearchKey {
            store: self.store.clone(),
            name: self.name.clone(),
            id: self.id,
        }
    }

    /// Whether `key` names this Saved search.
    fn matches(&self, key: &SavedSearchKey) -> bool {
        same_identity(
            (&self.store, self.id, &self.name),
            (&key.store, key.id, &key.name),
        )
    }

    /// Whether its Query can be run: not blank, and well-formed.
    pub fn is_runnable(&self) -> bool {
        !self.query.trim().is_empty() && Query::parse(&self.query).is_ok()
    }
}

/// One line of the Start panel's syntax cheat sheet.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CheatSheetEntry {
    /// An example of the syntax, e.g. `size:>1M`.
    pub syntax: &'static str,
    /// What it does (`cheat-…`, no arguments).
    pub message: Message,
}

/// The syntax cheat sheet, in grammar order.
const CHEAT_SHEET: [(&str, &str); 11] = [
    ("path:src", "cheat-path"),
    ("ext:rs", "cheat-ext"),
    ("type:dir", "cheat-type"),
    ("size:>1M", "cheat-size"),
    ("modified:2024", "cheat-modified"),
    ("created:2024", "cheat-created"),
    ("regex:^img_\\d+", "cheat-regex"),
    ("case:Report", "cheat-case"),
    ("fold:off", "cheat-fold"),
    ("db:photos", "cheat-db"),
    ("source:local", "cheat-source"),
];

/// What the window shows while there is no Query.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StartPanel {
    /// The most recent History, at most [`START_PANEL_HISTORY`] Queries.
    /// Choose one with `HistoryItemChosen` to run it.
    pub history: Vec<String>,
    /// The Saved searches, as in the sidebar. Choose one with `SavedSearchChosen`.
    pub saved_searches: Vec<SavedSearch>,
    /// The syntax cheat sheet.
    pub cheat_sheet: Vec<CheatSheetEntry>,
    /// Source status: the sidebar's rows.
    pub sources: Vec<super::SourceRow>,
}

/// The Saved search in use, and the Database's own settings meanwhile.
pub(super) struct InUse {
    pub(super) key: SavedSearchKey,
    /// What is shown again when the Saved search ends. Kept current when the
    /// Database's stored settings arrive meanwhile.
    pub(super) parked: ViewSettings,
}

/// A save the host has not answered yet.
pub(super) struct PendingSave {
    /// What was sent.
    sent: SavedSearch,
    /// The last version the host confirmed (`None`: it is new).
    previous: Option<SavedSearch>,
    /// The entry changed after `sent`: send it again once this is answered.
    dirty: bool,
}

impl SearchWindow {
    fn find_saved(&self, key: &SavedSearchKey) -> Option<usize> {
        self.saved_searches.iter().position(|s| s.matches(key))
    }

    fn pending_index(&self, key: &SavedSearchKey) -> Option<usize> {
        self.pending_saves.iter().position(|p| p.sent.matches(key))
    }

    /// The Saved search in use.
    pub(super) fn saved_in_use(&self) -> Option<&SavedSearch> {
        let in_use = self.in_use.as_ref()?;
        self.find_saved(&in_use.key)
            .map(|i| &self.saved_searches[i])
    }

    /// Hands the Saved search at `at` to the host; `previous` is the last
    /// confirmed version. While an earlier save of it is unanswered this
    /// only marks it changed.
    fn send_saved(&mut self, at: usize, previous: Option<SavedSearch>) {
        let search = self.saved_searches[at].clone();
        let key = search.key();
        if let Some(i) = self.pending_index(&key) {
            self.pending_saves[i].dirty = true;
            return;
        }
        self.pending_saves.push(PendingSave {
            sent: search.clone(),
            previous,
            dirty: false,
        });
        self.commands
            .push(SearchWindowCommand::SaveSearch { search });
    }

    /// A view setting changed while a Saved search is in use: store it with
    /// the Saved search (not with the Database).
    pub(super) fn store_changed_settings(&mut self) {
        let Some(in_use) = &self.in_use else {
            return;
        };
        if let Some(at) = self.find_saved(&in_use.key.clone()) {
            let previous = self.saved_searches[at].clone();
            self.saved_searches[at].settings = self.settings.clone();
            self.send_saved(at, Some(previous));
        }
    }

    /// Where ☆ can save: Local, then each Server among the Sources that can
    /// be reached.
    pub(super) fn save_targets(&self) -> Vec<SavedSearchStore> {
        let mut targets = vec![SavedSearchStore::Local];
        for state in &self.sources {
            let Some(server) = state.source.server.as_ref() else {
                continue;
            };
            if self.is_guest_server(Some(server)) {
                // the Guest's history and Saved searches stay on the device
                continue;
            }
            if state.health != SourceHealth::Reachable {
                continue;
            }
            let store = SavedSearchStore::Account {
                server: server.clone(),
            };
            if !targets.contains(&store) {
                targets.push(store);
            }
        }
        targets
    }

    /// Adds `search` after the last one of its store: Local first, then
    /// accounts in the order they were first seen. Returns its position.
    fn insert_saved(&mut self, search: SavedSearch) -> usize {
        let at = match self
            .saved_searches
            .iter()
            .rposition(|s| s.store == search.store)
        {
            Some(i) => i + 1,
            None if search.store == SavedSearchStore::Local => 0,
            None => self.saved_searches.len(),
        };
        self.saved_searches.insert(at, search);
        at
    }

    /// A Saved search comes into use: the Database's settings are parked
    /// (unless another Saved search already parked them).
    fn enter_saved_search(&mut self, key: SavedSearchKey) {
        match &mut self.in_use {
            Some(in_use) => in_use.key = key,
            None => {
                self.in_use = Some(InUse {
                    key,
                    parked: self.settings.clone(),
                })
            }
        }
    }

    /// The Saved search in use ends: the Database's settings are shown again.
    /// That is not an edit and not stored: they are what is stored.
    pub(super) fn end_saved_search(&mut self) {
        self.change_is_not_an_edit = true;
        if let Some(in_use) = self.in_use.take() {
            self.apply_view_settings(in_use.parked);
        }
    }

    /// Shows the settings of the Saved search at `at`, which is in use.
    fn show_saved_settings(&mut self, at: usize) {
        let settings = self.saved_searches[at].settings.clone();
        if settings != self.settings {
            self.apply_view_settings(settings);
            self.change_is_not_an_edit = true;
        }
    }

    /// Whether a Query can be saved now: it is not empty or malformed and
    /// there is somewhere to store it.
    pub(super) fn can_save(&self) -> bool {
        !self.is_start_panel() && self.query_error.is_none() && !self.save_targets().is_empty()
    }

    pub(super) fn save_search(&mut self, name: Option<String>, store: SavedSearchStore) {
        if !self.can_save() || !self.save_targets().contains(&store) {
            return;
        }
        let name = name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.query.trim());
        let name: String = name
            .chars()
            .take(MAX_SAVED_SEARCH_NAME_CHARS)
            .collect::<String>()
            .trim_end()
            .to_string();
        let mut search = SavedSearch {
            name,
            store,
            query: self.query.clone(),
            settings: self.settings.clone(),
            id: None,
        };
        // Names are not unique on a Server: the one in use is the one saved
        // again, then one not yet created, then the first.
        let named = |s: &SavedSearch| s.store == search.store && s.name == search.name;
        let existing = self
            .saved_in_use()
            .filter(|s| named(s))
            .and_then(|s| self.find_saved(&s.key()))
            .or_else(|| {
                self.saved_searches
                    .iter()
                    .position(|s| named(s) && s.id.is_none())
            })
            .or_else(|| self.saved_searches.iter().position(named));
        let (at, previous) = match existing {
            Some(i) => {
                search.id = self.saved_searches[i].id;
                let previous = std::mem::replace(&mut self.saved_searches[i], search);
                (i, Some(previous))
            }
            None => (self.insert_saved(search), None),
        };
        let key = self.saved_searches[at].key();
        self.enter_saved_search(key);
        self.send_saved(at, previous);
    }

    pub(super) fn choose_saved_search(&mut self, key: SavedSearchKey) {
        let Some(saved) = self
            .find_saved(&key)
            .map(|i| self.saved_searches[i].clone())
        else {
            self.saved_search_notice = Some(Message::plain("saved-search-unavailable"));
            return;
        };
        self.enter_saved_search(saved.key());
        // The Database's answer, if still pending, is kept: the Saved
        // search's settings are not an edit of the Database's.
        self.apply_view_settings(saved.settings.sanitized());
        self.change_is_not_an_edit = true;
        let end = saved.query.chars().count();
        self.replace_query(saved.query, end);
        self.handle(SearchWindowEvent::EnterPressed);
        // chosen from the phone's Sources sheet: the sheet has done its job
        if self.sheet == Some(super::Sheet::Sources) {
            self.close_sheet();
        }
    }

    /// The host's answer to a save.
    pub(super) fn save_stored(&mut self, key: SavedSearchKey, id: Option<i64>) {
        let Some(p) = self.pending_index(&key) else {
            return;
        };
        let pending = self.pending_saves.remove(p);
        let Some(mut at) = self.find_saved(&key) else {
            return;
        };
        let mut confirmed = pending.sent;
        if let (Some(id), SavedSearchStore::Account { .. }) = (id, &key.store) {
            confirmed.id = Some(id);
            self.saved_searches[at].id = Some(id);
            // A reload may have listed it already: one entry remains, ours,
            // the latest version. If the loaded copy has an unanswered save of
            // its own, that save is answered first and then sends ours.
            let new_key = self.saved_searches[at].key();
            let dups: Vec<usize> = (0..self.saved_searches.len())
                .filter(|&i| i != at && self.saved_searches[i].matches(&new_key))
                .collect();
            if let Some(p) = self.pending_index(&new_key) {
                self.pending_saves[p].dirty |= !dups.is_empty();
            }
            for &i in dups.iter().rev() {
                self.saved_searches.remove(i);
            }
            at -= dups.iter().filter(|&&i| i < at).count();
            if let Some(in_use) = &mut self.in_use
                && in_use.key.same(&key)
            {
                in_use.key = new_key;
            }
        }
        if pending.dirty {
            self.send_saved(at, Some(confirmed));
        }
    }

    /// The host's answer to a failed save: back to the last confirmed version.
    pub(super) fn save_failed(&mut self, key: SavedSearchKey) {
        let Some(p) = self.pending_index(&key) else {
            return;
        };
        let pending = self.pending_saves.remove(p);
        self.saved_search_notice = Some(Message::plain("saved-search-save-failed"));
        let Some(at) = self.find_saved(&key) else {
            return;
        };
        let used = self
            .in_use
            .as_ref()
            .is_some_and(|in_use| in_use.key.same(&key));
        match pending.previous {
            Some(previous) => {
                self.saved_searches[at] = previous;
                if used {
                    self.show_saved_settings(at);
                }
            }
            None => {
                self.saved_searches.remove(at);
                if used {
                    self.end_saved_search();
                }
            }
        }
    }

    /// A store's Saved searches were loaded. Entries whose save is still
    /// unanswered keep their pending version over the loaded one.
    pub(super) fn saved_searches_loaded(
        &mut self,
        store: SavedSearchStore,
        searches: Vec<SavedSearch>,
        skipped: u64,
    ) {
        let mine: Vec<(usize, SavedSearch)> = self
            .pending_saves
            .iter()
            .enumerate()
            .filter(|(_, p)| p.sent.store == store)
            .filter_map(|(n, p)| {
                Some((
                    n,
                    self.saved_searches[self.find_saved(&p.sent.key())?].clone(),
                ))
            })
            .collect();
        self.saved_searches.retain(|s| s.store != store);
        let mut skipped = skipped;
        for mut search in searches {
            search.store = store.clone();
            if !search.is_runnable() {
                skipped += 1;
                continue;
            }
            search.settings = search.settings.sanitized();
            if store == SavedSearchStore::Local {
                // Local ones are unique by name; the last one wins.
                search.id = None;
            }
            let key = search.key();
            self.saved_searches.retain(|s| !s.matches(&key));
            self.insert_saved(search);
        }
        // The pending versions stay over the loaded ones; what they replace
        // is now the last confirmed version.
        for (n, search) in mine {
            self.pending_saves[n].previous = match self.find_saved(&search.key()) {
                Some(i) => Some(std::mem::replace(&mut self.saved_searches[i], search)),
                None => {
                    self.insert_saved(search);
                    None
                }
            };
        }
        let seen = self.skipped_seen.iter().position(|(s, _)| *s == store);
        let before = seen.map_or(0, |i| self.skipped_seen[i].1);
        match seen {
            Some(i) => self.skipped_seen[i].1 = skipped,
            None => self.skipped_seen.push((store.clone(), skipped)),
        }
        if skipped > 0 && skipped != before {
            self.saved_search_notice = Some(Message {
                id: "saved-search-skipped",
                args: vec![("count", MessageArg::Number(skipped))],
            });
        }
        if let Some(key) = self.in_use.as_ref().map(|u| u.key.clone()) {
            match self.find_saved(&key) {
                None => self.end_saved_search(),
                Some(i) => {
                    // The name may have changed on the Server.
                    let fresh = self.saved_searches[i].key();
                    if let Some(in_use) = &mut self.in_use {
                        in_use.key = fresh;
                    }
                    self.show_saved_settings(i);
                }
            }
        }
    }

    pub(super) fn start_panel(&self) -> Option<StartPanel> {
        self.is_start_panel().then(|| StartPanel {
            history: self
                .history
                .iter()
                .take(START_PANEL_HISTORY)
                .cloned()
                .collect(),
            saved_searches: self.saved_searches.clone(),
            cheat_sheet: CHEAT_SHEET
                .iter()
                .map(|&(syntax, id)| CheatSheetEntry {
                    syntax,
                    message: Message::plain(id),
                })
                .collect(),
            sources: self.sidebar().rows,
        })
    }
}
