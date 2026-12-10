//! What the open search window takes from the config file without a
//! restart (native-ui-overhaul/14): the Servers' Remap rules, the language
//! and the thumbnail settings. Made in Settings or by hand, the new text goes
//! through [`LiveConfig::changed`], which says what to send and what to apply
//! (local Databases, Databases marked synced, native-ui-overhaul/12).

use crate::LocalSearcher;
use crate::sync_host::{SyncService, services_of};
use locate64_core::search_window::{Language, RemapRule, SearchWindowEvent};
use locate64_core::settings_window::{
    ThumbnailSettings, language_from_text, thumbnail_settings_from_text,
};
use locate64_core::{Config, Fingerprint, SyncedDatabaseDef, normal_url};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What the last config text said about the live state.
pub struct LiveConfig {
    /// Each Server's rules by normalised URL.
    remap: BTreeMap<String, Vec<RemapRule>>,
    language: Language,
    thumbnails: ThumbnailSettings,
    /// The local Databases' names, in config order.
    databases: Vec<String>,
    /// The Databases marked for syncing under each Server (by normalised URL).
    synced: BTreeMap<String, SyncedMarks>,
    /// What decides a Server's connection: its sign-in, as the config says.
    connections: BTreeMap<String, Connection>,
    /// The pinned certificate of each Server, by the URL as written.
    pins: BTreeMap<String, Fingerprint>,
    /// A change of the Servers or the marks was seen while the config did not
    /// parse as a whole: the next text that parses follows it.
    pending: bool,
}

/// What makes a Server's connection (a new token or account is a new one).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Connection {
    username: String,
    guest: bool,
    token_id: Option<i64>,
    token_storage: locate64_core::TokenStorage,
}

/// What a new config text changes.
#[derive(Debug, Default)]
pub struct Changes {
    /// For the search window.
    pub events: Vec<SearchWindowEvent>,
    /// The new thumbnail settings, for the thumbnail Executor.
    pub thumbnails: Option<ThumbnailSettings>,
    /// The local Databases' names when they differ now (the searcher and the
    /// icon lookups take them before `events` reach the window).
    pub local_databases: Option<Vec<String>>,
    /// The Servers whose Databases marked for syncing differ now, with every
    /// marked Database.
    pub synced: Vec<SyncedMarks>,
    /// A Server was signed in to, removed, signed out or signed in again, or
    /// continued as guest: the host reads the Servers' Databases again.
    pub servers: bool,
    /// Every pinned certificate (by the Server's URL as written) when they
    /// differ now, for the transport.
    pub pins: Option<Vec<(String, Fingerprint)>>,
    /// What the Servers and the sync coordinators have to follow, with the
    /// parsed config to follow it with.
    pub follow: Follow,
}

/// How the running Servers follow a changed config.
#[derive(Debug, Default)]
pub enum Follow {
    #[default]
    Nothing,
    /// A Server came, went or changed its sign-in (or an earlier such change
    /// is still waiting for a config that parses): ask the Servers again.
    Servers(Config),
    /// Only the Databases marked synced changed.
    Syncs(Config),
}

/// The Server probes of a running app: each one applies the newest config
/// that was followed, and they run one at a time, so a probe started by an
/// older change never applies an older config over a newer one.
#[derive(Default)]
pub struct Probes {
    latest: std::sync::Mutex<Option<Config>>,
    one_at_a_time: std::sync::Mutex<()>,
}

impl Probes {
    /// `config` is the newest to follow.
    pub fn set_latest(&self, config: Config) {
        *self.latest.lock().unwrap() = Some(config);
    }

    pub fn latest(&self) -> Option<Config> {
        self.latest.lock().unwrap().clone()
    }

    /// Runs `probe` with the newest config, after every earlier probe ended
    /// (what `probe` hands on is queued before the next one starts).
    pub fn run<R>(&self, probe: impl FnOnce(&Config) -> R) -> Option<R> {
        let _in_order = self.one_at_a_time.lock().unwrap();
        let config = self.latest()?;
        Some(probe(&config))
    }
}

/// The Databases marked for syncing under one Server's account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncedMarks {
    /// The Server's normalised URL.
    pub server: String,
    /// The User signed in.
    pub username: String,
    /// Every marked Database.
    pub marked: Vec<SyncedDatabaseDef>,
}

impl Changes {
    /// Hands what the host side keeps to it: the searcher takes the local
    /// Databases, and each sync service the marks of its Server. Returns
    /// whether the local Databases changed (the icon lookups follow). Call
    /// before `events` reach the window, which searches a new Database at once.
    pub fn apply_to_host(&self, searcher: &LocalSearcher, syncs: &[Arc<SyncService>]) -> bool {
        for marks in &self.synced {
            for service in services_of(syncs, &marks.server, &marks.username) {
                service.set_synced(marks.marked.clone());
            }
        }
        match &self.local_databases {
            Some(names) => {
                searcher.set_databases(names);
                true
            }
            None => false,
        }
    }
}

fn synced_of(text: &str) -> Option<BTreeMap<String, SyncedMarks>> {
    let (defs, _) = Config::parse_servers_lenient(text).ok()?;
    Some(
        defs.iter()
            .map(|d| {
                let server = normal_url(&d.url);
                let marks = SyncedMarks {
                    server: server.clone(),
                    username: d.username.clone(),
                    // the Guest has no account, so no Export sync
                    marked: if d.guest {
                        Vec::new()
                    } else {
                        d.synced.clone()
                    },
                };
                (server, marks)
            })
            .collect(),
    )
}

/// Each Server's connection by normal URL, and the pins by URL as written.
type Connections = (BTreeMap<String, Connection>, BTreeMap<String, Fingerprint>);

fn connections_of(text: &str) -> Option<Connections> {
    let (defs, _) = Config::parse_servers_lenient(text).ok()?;
    let connections = defs
        .iter()
        .map(|d| {
            (
                normal_url(&d.url),
                Connection {
                    username: d.username.clone(),
                    guest: d.guest,
                    token_id: d.token_id,
                    token_storage: d.token_storage,
                },
            )
        })
        .collect();
    let pins = defs
        .iter()
        .filter_map(|d| Some((d.url.clone(), d.tls_fingerprint.clone()?)))
        .collect();
    Some((connections, pins))
}

fn databases_of(text: &str) -> Option<Vec<String>> {
    let config = Config::parse(text).ok()?;
    Some(
        config
            .databases()
            .iter()
            .map(|d| d.name().to_string())
            .collect(),
    )
}

fn remap_of(text: &str) -> Option<BTreeMap<String, Vec<RemapRule>>> {
    let (defs, _) = Config::parse_servers_lenient(text).ok()?;
    Some(
        defs.iter()
            .map(|d| {
                (
                    normal_url(&d.url),
                    d.remap.iter().map(|r| r.to_rule()).collect(),
                )
            })
            .collect(),
    )
}

impl LiveConfig {
    /// Starts from the config `text` read at startup. The events are the
    /// Remap rules of every Server (the window starts without any).
    pub fn start(text: &str, os_language: Option<&str>) -> (LiveConfig, Vec<SearchWindowEvent>) {
        let remap = remap_of(text).unwrap_or_default();
        let events = remap
            .iter()
            .map(|(server, rules)| SearchWindowEvent::RemapRulesChanged {
                server: server.clone(),
                rules: rules.clone(),
            })
            .collect();
        let (connections, pins) = connections_of(text).unwrap_or_default();
        let live = LiveConfig {
            remap,
            language: language_from_text(text, os_language),
            thumbnails: thumbnail_settings_from_text(text),
            databases: databases_of(text).unwrap_or_default(),
            synced: synced_of(text).unwrap_or_default(),
            connections,
            pins,
            pending: false,
        };
        (live, events)
    }

    /// The language in use now.
    pub fn language(&self) -> Language {
        self.language
    }

    /// The thumbnail settings in use now.
    pub fn thumbnails(&self) -> &ThumbnailSettings {
        &self.thumbnails
    }

    /// The config is now `text`: what differs from before. Text that does not
    /// parse (a half-made edit) changes nothing.
    pub fn changed(&mut self, text: &str, os_language: Option<&str>) -> Changes {
        let mut changes = self.read(text, os_language);
        let wanted = changes.servers || self.pending;
        if wanted || !changes.synced.is_empty() {
            match Config::parse(text) {
                Ok(config) => {
                    self.pending = false;
                    changes.follow = if wanted {
                        Follow::Servers(config)
                    } else {
                        Follow::Syncs(config)
                    };
                }
                // a half-made edit: followed with the next text that parses
                Err(_) => self.pending = true,
            }
        }
        changes
    }

    fn read(&mut self, text: &str, os_language: Option<&str>) -> Changes {
        let mut changes = Changes::default();
        if let Some(now) = databases_of(text) {
            if now != self.databases {
                self.databases = now.clone();
                changes
                    .events
                    .push(SearchWindowEvent::LocalDatabasesChanged {
                        databases: now.clone(),
                    });
                changes.local_databases = Some(now);
            }
        }
        if let Some(now) = synced_of(text) {
            for (server, marks) in &now {
                let before = self.synced.get(server);
                let unmarked = marks.marked.is_empty() && before.is_none();
                if before != Some(marks) && !unmarked {
                    changes.synced.push(marks.clone());
                }
            }
            self.synced = now;
        }
        if let Some((now, pins)) = connections_of(text) {
            changes.servers = now != self.connections;
            self.connections = now;
            if pins != self.pins {
                changes.pins = Some(pins.clone().into_iter().collect());
                self.pins = pins;
            }
        }
        if let Some(now) = remap_of(text) {
            // a Server gone from the config loses its rules
            for server in self.remap.keys().filter(|s| !now.contains_key(*s)) {
                changes.events.push(SearchWindowEvent::RemapRulesChanged {
                    server: server.clone(),
                    rules: Vec::new(),
                });
            }
            for (server, rules) in &now {
                if self.remap.get(server) != Some(rules) {
                    changes.events.push(SearchWindowEvent::RemapRulesChanged {
                        server: server.clone(),
                        rules: rules.clone(),
                    });
                }
            }
            self.remap = now;
        } else {
            return changes;
        }
        let language = language_from_text(text, os_language);
        if language != self.language {
            self.language = language;
            changes
                .events
                .push(SearchWindowEvent::LanguageChanged(language));
        }
        let thumbnails = thumbnail_settings_from_text(text);
        if thumbnails != self.thumbnails {
            self.thumbnails = thumbnails.clone();
            changes.thumbnails = Some(thumbnails);
        }
        changes
    }
}
