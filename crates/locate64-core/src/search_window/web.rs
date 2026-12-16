//! Web-only parts of the search window: the header, the per-Database
//! "search locally" toggle and the sync it starts.
//!
//! The model does no I/O. Looking up the Export size, syncing and discarding
//! a Synced index are host commands; their answers arrive as events. Sync is
//! only ever started by the user (a confirmed toggle, or an explicit sync
//! request), or automatically on "Index updated" for a Database that is
//! searched locally, and never automatically on a metered connection.

use super::{
    SearchPath, SearchWindow, SearchWindowCommand, SearchWindowEvent, SourceId, SourceKind,
    SourceState,
};
use crate::settings_window::SettingsCategory;

/// The languages the window is available in at launch (Fluent catalogs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// English.
    #[default]
    En,
    /// German.
    De,
}

impl Language {
    /// Every language, in the picker's order.
    pub const ALL: [Language; 2] = [Language::En, Language::De];

    /// The Fluent catalog code.
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::De => "de",
        }
    }

    /// The language of a catalog code, for hosts turning input into events.
    pub fn from_code(code: &str) -> Option<Language> {
        Language::ALL.into_iter().find(|l| l.code() == code)
    }
}

/// An item of the User menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UserMenuItem {
    /// "Account…": opens Settings on the Account category (API tokens,
    /// Saved searches link, sign-in state).
    Account,
    /// The Saved searches stored in the User's account.
    AccountSavedSearches,
    /// End the session.
    SignOut,
    /// Sign in as a User (the Guest's only item).
    SignIn,
}

impl UserMenuItem {
    /// Every item of a User's menu, in menu order.
    pub const ALL: [UserMenuItem; 3] = [
        UserMenuItem::Account,
        UserMenuItem::AccountSavedSearches,
        UserMenuItem::SignOut,
    ];

    /// The items of the Guest's menu.
    pub const GUEST: [UserMenuItem; 1] = [UserMenuItem::SignIn];
}

/// One entry of the language picker.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LanguageChoice {
    /// The language.
    pub language: Language,
    /// Whether the window is shown in it.
    pub selected: bool,
}

/// The web header.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Header {
    /// The Server's name.
    pub server_name: Option<String>,
    /// The viewer is the Guest: the header says "Guest" and offers Sign in.
    pub guest: bool,
    /// The signed-in User's name (`admin (a)` for the Admin through the admin
    /// group); `None` for the Guest.
    pub user: Option<String>,
    /// The User menu, in order.
    pub user_menu: Vec<UserMenuItem>,
    /// The language picker.
    pub languages: Vec<LanguageChoice>,
}

/// Why a sync was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum SyncTrigger {
    /// The user asked for it (a confirmed toggle, or "sync now").
    Manual,
    /// The model started it on "Index updated"; never on a metered connection.
    Automatic,
}

/// The question shown when "search locally" is turned on.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SyncConfirmation {
    /// The Export size in bytes; `None` until the host has answered.
    pub export_size: Option<u64>,
    /// How much of the Export the browser already stores (a re-enabled
    /// Database), if the host knows.
    pub stored_bytes: Option<u64>,
    /// The Export size could not be looked up.
    pub lookup_failed: bool,
    /// The connection is metered: the UI warns before the user confirms.
    pub metered: bool,
}

/// A Database's "search locally" toggle.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct SearchLocally {
    /// Whether the Database is searched locally (once it is synced).
    pub enabled: bool,
    /// Set while the user is asked to confirm the sync.
    pub confirmation: Option<SyncConfirmation>,
    /// A sync is running.
    pub syncing: bool,
    /// A new Index version is available and, on a metered connection, was
    /// not synced automatically.
    pub sync_available: bool,
    /// The last sync failed.
    pub sync_failed: bool,
    /// The Synced index kept from the last session is being loaded: the row
    /// shows it loading and the toggle cannot be turned on meanwhile.
    pub restoring: bool,
    /// The Database's Export size, as the host last said it (the
    /// confirmation's lookup or the Settings list); kept when the toggle
    /// goes off. Never written inside `LocalSync::view`: the view is filled
    /// from `SourceState::export_size` when it is built.
    pub export_size: Option<u64>,
    /// Bytes the browser stores of the Database's Synced index, as the
    /// Settings list last learned it.
    pub stored_bytes: Option<u64>,
}

/// The browser's storage, for the Settings page's "Search locally" list.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StorageEstimate {
    /// Bytes the origin uses; `None` when the browser cannot say.
    pub usage: Option<u64>,
    /// Bytes the origin may use; `None` when the browser cannot say.
    pub quota: Option<u64>,
}

/// What the host learned of one Database's storage.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DatabaseStorage {
    /// The Database's Source.
    pub source: SourceId,
    /// The Export size in bytes, if the Server said.
    pub export_size: Option<u64>,
    /// Bytes stored in the browser, if known.
    pub stored_bytes: Option<u64>,
}

/// What the window holds for one Source's "search locally".
#[derive(Clone, Debug, Default)]
pub(super) struct LocalSync {
    pub(super) view: SearchLocally,
    /// "Index updated" arrived during a sync: sync again after it.
    follow_up: bool,
    /// The Source moved to its Synced index while this sync ran, which
    /// already searched it.
    switched_during_sync: bool,
    /// The host's engine could not search the Synced index: the Server
    /// answers until the next sync ends.
    pub(super) unavailable: bool,
}

impl SearchWindow {
    pub(super) fn header(&self) -> Option<Header> {
        self.platform.web.then(|| Header {
            server_name: self.platform.server_name.clone(),
            guest: self.platform.viewer.is_guest(),
            user: self.header_user(),
            user_menu: if self.platform.viewer.is_guest() {
                UserMenuItem::GUEST.to_vec()
            } else {
                UserMenuItem::ALL.to_vec()
            },
            languages: Language::ALL
                .into_iter()
                .map(|language| LanguageChoice {
                    language,
                    selected: language == self.platform.language,
                })
                .collect(),
        })
    }

    /// What the header's User menu button says of the signed-in User.
    fn header_user(&self) -> Option<String> {
        if self.platform.viewer.is_guest() {
            return None;
        }
        let name = self.platform.user.as_deref()?;
        Some(match self.platform.oidc_account.as_deref() {
            Some(account) => format!("{name} ({account})"),
            None => name.to_string(),
        })
    }

    /// A Server's ⋯ User menu: native only, as the web header has it.
    pub(super) fn server_user_menu(&self, server: Option<&str>) -> Vec<UserMenuItem> {
        if self.platform.web {
            Vec::new()
        } else if self.is_guest_server(server) {
            UserMenuItem::GUEST.to_vec()
        } else {
            UserMenuItem::ALL.to_vec()
        }
    }

    /// Whether a Source has a "search locally" toggle: web only, for a
    /// Server's Databases, when the host supports local search.
    pub(super) fn has_toggle(&self, state: &SourceState) -> bool {
        self.offers_search_locally() && state.source.kind == SourceKind::Server
    }

    /// The window offers "search locally" at all: web, the host supports it,
    /// and the viewer is not the Guest (no account, so no Export sync).
    pub(super) fn offers_search_locally(&self) -> bool {
        self.platform.web && self.platform.local_search && !self.platform.viewer.is_guest()
    }

    /// The toggle of a Source's row.
    pub(super) fn search_locally_view(&self, state: &SourceState) -> Option<SearchLocally> {
        self.has_toggle(state).then(|| SearchLocally {
            export_size: state.export_size,
            ..state.local_sync.view.clone()
        })
    }

    /// The position of a Source that has a "search locally" toggle.
    pub(super) fn toggle_pos(&self, source: &SourceId) -> Option<usize> {
        let pos = self.position_of(source)?;
        self.has_toggle(&self.sources[pos]).then_some(pos)
    }

    /// Sync and Synced-index reports about a web Server Database whose toggle
    /// is off (or that has none, `local_search` off) are leftovers of a sync
    /// that was cancelled or discarded, or never wanted.
    pub(super) fn ignores_sync_reports(&self, pos: usize) -> bool {
        let state = &self.sources[pos];
        self.platform.web
            && state.source.kind == SourceKind::Server
            && !(self.platform.local_search && state.local_sync.view.enabled)
    }

    pub(super) fn handle_web(&mut self, event: SearchWindowEvent) {
        use SearchWindowEvent as E;
        match event {
            E::LanguageChosen(language) => {
                if self.platform.web && language != self.platform.language {
                    self.platform.language = language;
                    self.commands
                        .push(SearchWindowCommand::SetLanguage { language });
                }
            }
            E::UserMenuItemChosen { item, ref server }
                if self.is_guest_server(if self.platform.web {
                    None
                } else {
                    server.as_deref()
                }) != (item == UserMenuItem::SignIn) =>
            {
                // the Guest has only Sign in, and a User has no use for it
            }
            E::UserMenuItemChosen { item, server } => {
                // Web: the header's menu, for the one Server. Native: a
                // Server's ⋯ menu, for a Server among the Sources.
                let server = if self.platform.web {
                    Some(None)
                } else {
                    server
                        .filter(|s| {
                            self.sources
                                .iter()
                                .any(|x| x.source.server.as_ref() == Some(s))
                        })
                        .map(Some)
                };
                if let Some(server) = server {
                    let command = match item {
                        UserMenuItem::Account => SearchWindowCommand::OpenSettings {
                            category: Some(SettingsCategory::Account),
                        },
                        UserMenuItem::SignIn => SearchWindowCommand::OpenSettings {
                            category: Some(SettingsCategory::SignIn),
                        },
                        _ => SearchWindowCommand::UserMenuAction { item, server },
                    };
                    self.commands.push(command);
                }
            }
            E::SearchLocallyToggled { source, enabled } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    self.toggle_search_locally(pos, enabled);
                }
            }
            E::SearchLocallyListOpened => {
                if self.offers_search_locally() {
                    self.storage_list_open = true;
                    self.estimate_storage();
                }
            }
            E::SearchLocallyListClosed => self.storage_list_open = false,
            E::StorageEstimated {
                usage,
                quota,
                databases,
            } => {
                if self.storage_list_open {
                    self.search_locally_storage = Some(StorageEstimate { usage, quota });
                    for d in databases {
                        if let Some(pos) = self.toggle_pos(&d.source) {
                            // a size the Server could not say now does not erase one learned
                            if d.export_size.is_some() {
                                self.sources[pos].export_size = d.export_size;
                            }
                            self.sources[pos].local_sync.view.stored_bytes = d.stored_bytes;
                        }
                    }
                }
            }
            E::ExportSizeReceived {
                source,
                bytes,
                stored_bytes,
            } => {
                if let Some(pos) = self.toggle_pos(&source)
                    && let Some(c) = &mut self.sources[pos].local_sync.view.confirmation
                {
                    c.export_size = Some(bytes);
                    c.stored_bytes = stored_bytes;
                    c.lookup_failed = false;
                    self.sources[pos].export_size = Some(bytes);
                }
            }
            E::ExportSizeFailed { source } => {
                if let Some(pos) = self.toggle_pos(&source)
                    && let Some(c) = &mut self.sources[pos].local_sync.view.confirmation
                {
                    c.export_size = None;
                    c.lookup_failed = true;
                }
            }
            E::SearchLocallyConfirmed { source } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    let view = &mut self.sources[pos].local_sync.view;
                    if view
                        .confirmation
                        .as_ref()
                        .is_some_and(|c| c.export_size.is_some())
                    {
                        view.confirmation = None;
                        view.enabled = true;
                        self.start_sync(pos, SyncTrigger::Manual);
                    }
                }
            }
            E::SearchLocallyDeclined { source } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    self.sources[pos].local_sync.view.confirmation = None;
                }
            }
            E::SearchLocallyRestoring { source } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    let view = &mut self.sources[pos].local_sync.view;
                    if !view.enabled {
                        view.confirmation = None;
                        view.restoring = true;
                    }
                }
            }
            E::SearchLocallyRestoreEnded { source } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    self.sources[pos].local_sync.view.restoring = false;
                }
            }
            E::LocalSearchUnavailable { source } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    let was = self.sources[pos].searches_synced_index();
                    self.sources[pos].local_sync.unavailable = true;
                    if was {
                        self.search_path_changed(pos);
                    }
                }
            }
            E::LocalEngineBusy { source } => {
                self.engine_busy.push(source);
                self.engine_busy_changed();
            }
            E::LocalEngineFree { source } => {
                if let Some(at) = self.engine_busy.iter().position(|s| *s == source) {
                    self.engine_busy.remove(at);
                    self.engine_busy_changed();
                }
            }
            E::SearchLocallyRestored { source, age_secs } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    let was = self.sources[pos].searches_synced_index();
                    self.sources[pos].last_synced_age_secs = age_secs;
                    let sync = &mut self.sources[pos].local_sync;
                    sync.unavailable = false;
                    sync.view.restoring = false;
                    sync.view.confirmation = None;
                    sync.view.enabled = true;
                    self.estimate_storage();
                    if was != self.sources[pos].searches_synced_index() {
                        self.search_path_changed(pos);
                    }
                    // The index may be an old one: look for a newer version now, unless the
                    // connection is metered (then the row only offers it). A version announced
                    // during the restore was ignored, this covers it.
                    if age_secs.is_some() && !self.sources[pos].local_sync.view.syncing {
                        self.sync_or_flag(pos);
                    }
                }
            }
            E::SyncRequested { source } => {
                if let Some(pos) = self.toggle_pos(&source) {
                    let view = &self.sources[pos].local_sync.view;
                    if view.enabled && !view.syncing {
                        self.start_sync(pos, SyncTrigger::Manual);
                    }
                }
            }
            E::SyncProgressChanged { source, percent } => {
                if let Some(pos) = self.position_of(&source)
                    && !self.ignores_sync_reports(pos)
                {
                    self.sources[pos].sync_progress = percent.map(|p| p.min(100));
                }
            }
            E::SyncFinished { source } => {
                if let Some(pos) = self.position_of(&source)
                    && !self.ignores_sync_reports(pos)
                {
                    self.sync_finished(pos);
                }
            }
            E::MeteredConnectionChanged(metered) => {
                self.platform.metered_connection = metered;
                for state in &mut self.sources {
                    if let Some(c) = &mut state.local_sync.view.confirmation {
                        c.metered = metered;
                    }
                }
            }
            E::SyncFailed { source } => {
                if let Some(pos) = self.position_of(&source)
                    && !self.ignores_sync_reports(pos)
                {
                    let state = &mut self.sources[pos];
                    state.sync_progress = None;
                    state.local_sync.follow_up = false;
                    state.local_sync.switched_during_sync = false;
                    state.local_sync.view.syncing = false;
                    state.local_sync.view.sync_failed = true;
                    self.estimate_storage();
                }
            }
            _ => debug_assert!(false, "not a web event"),
        }
    }

    /// Tells the host the set of Databases searched locally when it changed.
    pub(super) fn persist_search_locally(&mut self) {
        if !self.platform.web || !self.platform.local_search {
            return;
        }
        let now: Vec<SourceId> = self
            .sources
            .iter()
            .filter(|s| s.keeps_synced_index())
            .map(|s| s.source.id.clone())
            .collect();
        if now != self.persisted_search_locally {
            self.persisted_search_locally = now.clone();
            self.commands
                .push(SearchWindowCommand::PersistSearchLocally { sources: now });
        }
    }

    fn toggle_search_locally(&mut self, pos: usize, enabled: bool) {
        let metered = self.platform.metered_connection;
        let id = self.sources[pos].source.id.clone();
        let sync = &mut self.sources[pos].local_sync;
        if enabled {
            if let Some(c) = &mut sync.view.confirmation {
                // Turning it on again retries a failed lookup.
                if c.lookup_failed {
                    c.lookup_failed = false;
                    self.commands
                        .push(SearchWindowCommand::LookUpExportSize { source: id });
                }
                return;
            }
            if sync.view.enabled || sync.view.restoring {
                return;
            }
            sync.view.confirmation = Some(SyncConfirmation {
                export_size: None,
                stored_bytes: None,
                lookup_failed: false,
                metered,
            });
            self.commands
                .push(SearchWindowCommand::LookUpExportSize { source: id });
        } else if sync.view.confirmation.take().is_some() {
            // The question was open: nothing was synced.
        } else if sync.view.enabled {
            let was_syncing = sync.view.syncing;
            let was_local = self.sources[pos].searches_synced_index();
            let sync = &mut self.sources[pos].local_sync;
            *sync = LocalSync::default();
            let state = &mut self.sources[pos];
            state.sync_progress = None;
            state.last_synced_age_secs = None;
            if was_syncing {
                self.commands
                    .push(SearchWindowCommand::CancelSync { source: id.clone() });
            }
            self.commands
                .push(SearchWindowCommand::DiscardSyncedIndex { source: id });
            if was_local {
                self.search_path_changed(pos);
            }
            self.estimate_storage();
        }
    }

    /// While the Settings list is open, asks the host for the storage
    /// figures again (they changed).
    pub(super) fn estimate_storage(&mut self) {
        if !self.storage_list_open {
            return;
        }
        let sources: Vec<SourceId> = self
            .sources
            .iter()
            .filter(|s| self.has_toggle(s))
            .map(|s| s.source.id.clone())
            .collect();
        self.commands
            .push(SearchWindowCommand::EstimateStorage { sources });
    }

    fn start_sync(&mut self, pos: usize, trigger: SyncTrigger) {
        let sync = &mut self.sources[pos].local_sync;
        sync.view.syncing = true;
        sync.view.sync_failed = false;
        sync.view.sync_available = false;
        sync.follow_up = false;
        sync.switched_during_sync = false;
        self.commands.push(SearchWindowCommand::SyncSource {
            source: self.sources[pos].source.id.clone(),
            trigger,
        });
    }

    /// A newer Index version exists for a Source: sync it if it is searched
    /// locally, automatically unless the connection is metered.
    pub(super) fn index_updated_sync(&mut self, pos: usize) {
        if !self.platform.web || !self.sources[pos].local_sync.view.enabled {
            return;
        }
        if self.sources[pos].local_sync.view.syncing {
            self.sources[pos].local_sync.follow_up = true;
        } else {
            self.sync_or_flag(pos);
        }
    }

    /// A sync ended and its Synced index was swapped in: refresh the Hits
    /// unless the Source switched to searching it meanwhile (that switch
    /// already searched), and run the follow-up the sync queued.
    pub(super) fn sync_finished(&mut self, pos: usize) {
        let sync = &mut self.sources[pos].local_sync;
        sync.view.syncing = false;
        sync.view.sync_failed = false;
        let was_unavailable = std::mem::take(&mut sync.unavailable);
        let follow_up = std::mem::take(&mut sync.follow_up);
        let switched = std::mem::take(&mut sync.switched_during_sync);
        self.sources[pos].sync_progress = None;
        self.estimate_storage();
        if was_unavailable && self.sources[pos].searches_synced_index() {
            // It was searched on the Server meanwhile: its Hits are searched locally again.
            self.search_path_changed(pos);
        } else if !switched && self.sources[pos].searches_synced_index() {
            // Its Hits answer the Index version before the swap.
            self.refresh_source(pos);
        }
        if follow_up {
            self.sync_or_flag(pos);
        }
    }

    fn sync_or_flag(&mut self, pos: usize) {
        if self.platform.metered_connection {
            self.sources[pos].local_sync.view.sync_available = true;
        } else {
            self.start_sync(pos, SyncTrigger::Automatic);
        }
    }

    /// A Source switched between Server search and Local search of its Synced
    /// index: its held Hits are searched again on the other side.
    pub(super) fn search_path_changed(&mut self, pos: usize) {
        let state = &mut self.sources[pos];
        state.local_sync.switched_during_sync = state.local_sync.view.syncing;
        if !state.checked {
            state.narrow.forget();
            state.refresh_pending = false;
            return;
        }
        self.research_source(pos, true);
    }

    /// Abandons what a checked Source is searching and searches it again for
    /// the current Query on its path now (a late answer of the abandoned
    /// search is dropped). The held Hits are cleared when `clear_hits`. When
    /// the phase of its new path has not started, the Source waits for it (the
    /// Server pause is scheduled if needed).
    fn research_source(&mut self, pos: usize, clear_hits: bool) {
        self.abandon_search(pos, clear_hits);
        if self.is_start_panel() {
            return;
        }
        self.search_source_if_started(pos);
        if self.sources[pos].search_path() == SearchPath::Server && !self.server_started {
            self.schedule_server_pause();
        }
    }

    /// The host's engine started or stopped loading a Synced index: every
    /// other locally searched Source is searched on the Server while it is
    /// busy, and locally again once it is free. A local search still waiting
    /// behind the engine moves to the Server at once, when it can go there
    /// (its late answer is dropped: nothing awaits it any more); held Hits stay
    /// until the next Query. A Source that falls back to its Synced index
    /// because its Server is unreachable keeps waiting for the engine.
    fn engine_busy_changed(&mut self) {
        for pos in 0..self.sources.len() {
            let id = &self.sources[pos].source.id;
            let busy_elsewhere = self.engine_busy.iter().any(|b| b != id);
            let state = &mut self.sources[pos];
            if state.engine_busy_elsewhere == busy_elsewhere {
                continue;
            }
            let before = state.search_path();
            state.engine_busy_elsewhere = busy_elsewhere;
            if !state.checked || state.search_path() == before {
                continue;
            }
            // Back to Local with the abandoned local search still the host's to
            // answer: take it again instead of sending the same one twice.
            if state.search_path() == SearchPath::Local
                && state.abandoned_local == Some(self.generation)
                && !state.is_searching()
            {
                state.abandoned_local = None;
                state.local_in_flight = true;
                state.searched_for_generation = Some(self.generation);
                state.held_path = SearchPath::Local;
                continue;
            }
            // A search under way moves only when it can go to the Server; one
            // not started yet (or abandoned) simply starts on the new path.
            let unsearched = state.searched_for_generation != Some(self.generation);
            let moves = state.local_in_flight && !state.falls_back_to_synced();
            if unsearched || moves {
                let was_local = self.sources[pos].local_in_flight;
                self.research_source(pos, false);
                if was_local {
                    self.sources[pos].abandoned_local = Some(self.generation);
                }
            }
        }
    }
}
