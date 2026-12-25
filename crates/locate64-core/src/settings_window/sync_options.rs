//! Servers section, per-Database sync options: for each signed-in Server its
//! Databases with the Export size and the toggles "keep a Synced index",
//! "include Folded names" and "sync automatically".

use super::remap::ServerListFailure;
use crate::message::{Message, MessageArg};
use crate::{Fingerprint, ServerDef, SyncedDatabaseDef, size_text, valid_database_name};
use std::collections::BTreeMap;
use toml_edit::{DocumentMut, Item, Table, TableLike};

/// One option of a Database's sync settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum SyncOption {
    /// "Keep a Synced index": the mark `[servers."<url>".synced.<db>]`.
    Keep,
    /// "Include Folded names": the key `folded_names`.
    FoldedNames,
    /// "Sync automatically": the key `automatic`.
    Automatic,
}

/// What a Server says about one of its Databases (`GET /api/v1/databases`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub struct SyncDatabaseInfo {
    /// The Database's name.
    pub name: String,
    /// `export_size`: only known once this Rule set has asked for its Export.
    pub export_size: Option<u64>,
    /// `has_folded_names`: only known with the Export size.
    pub has_folded_names: Option<bool>,
    /// Whether the Database has a Transform (`transform` is not null); the
    /// Folded-name stream exists only then.
    pub has_transform: bool,
}

/// One Database of a Server, with its sync options.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct SyncDatabaseView {
    /// The Database's name on the Server.
    pub name: String,
    /// The Export size in bytes, when the Server reported it.
    pub export_size: Option<u64>,
    /// The Export size as text; empty when unknown.
    pub export_size_text: String,
    /// "Keep a Synced index".
    pub keep: bool,
    /// "Include Folded names"; `None` hides the toggle (no Folded-name stream).
    pub folded_names: Option<bool>,
    /// "Sync automatically".
    pub automatic: bool,
    /// Whether the two options apply, that is the Synced index is kept.
    pub options_enabled: bool,
}

/// One signed-in Server of the sync options.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct SyncServerView {
    /// The Server's base URL.
    pub url: String,
    /// The Databases are being fetched.
    pub loading: bool,
    /// Why the Databases could not be listed.
    pub error: Option<Message>,
    /// Why a Synced index could not be deleted.
    pub deletion_error: Option<Message>,
    /// Its Databases, in name order.
    pub databases: Vec<SyncDatabaseView>,
}

/// A Synced index whose "keep" was turned off and awaits the user's answer;
/// until then it is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct SyncIndexRemoval {
    /// The Server's base URL.
    pub server: String,
    /// The Database's name.
    pub database: String,
}

/// What the Server last said about its Databases.
struct Listing {
    /// Whose Databases these are: another User sees others.
    username: String,
    /// The request the answer is awaited for.
    request: u64,
    loading: bool,
    error: Option<Message>,
    deletion_error: Option<Message>,
    databases: Vec<SyncDatabaseInfo>,
}

/// The section's state: what each Server listed, the removals asked about.
#[derive(Default)]
pub(super) struct SyncSection {
    listings: BTreeMap<String, Listing>,
    last_request: u64,
    asked: Vec<Asked>,
}

/// A removal asked about, with whose Synced index it is.
struct Asked {
    view: SyncIndexRemoval,
    username: String,
    pin: Option<Fingerprint>,
}

/// What the host needs to delete the Synced index that was confirmed.
pub(super) struct Deletion {
    pub(super) url: String,
    pub(super) username: String,
    pub(super) pin: Option<Fingerprint>,
    pub(super) database: String,
}

impl SyncSection {
    pub(super) fn pending_removals(&self) -> Vec<SyncIndexRemoval> {
        self.asked.iter().map(|o| o.view.clone()).collect()
    }

    /// The listing is being fetched again; what was listed stays until the
    /// answer. Returns the number the answer has to carry.
    pub(super) fn requested(&mut self, server: &ServerDef) -> u64 {
        self.last_request += 1;
        let request = self.last_request;
        let listing = self.listings.entry(server.url.clone()).or_insert(Listing {
            username: server.username.clone(),
            request,
            loading: true,
            error: None,
            deletion_error: None,
            databases: Vec::new(),
        });
        listing.request = request;
        listing.loading = true;
        listing.deletion_error = None;
        request
    }

    /// Forgets the listings of Servers that are gone, signed out, or signed in
    /// as another User now (an answer still on its way finds nothing), and the
    /// questions about a Synced index that is not kept anymore.
    pub(super) fn retain(&mut self, servers: &[ServerDef]) {
        self.asked
            .retain(|o| is_marked(servers, &o.view.server, &o.username, &o.view.database));
        self.listings.retain(|url, l| {
            servers
                .iter()
                .any(|s| s.url == *url && s.token_id.is_some() && s.username == l.username)
        });
    }

    /// The answer being waited for will not come (the Server could not be
    /// asked).
    pub(super) fn lost(&mut self, url: &str) {
        if let Some(listing) = self.listings.get_mut(url) {
            listing.loading = false;
        }
    }

    fn clear_deletion_error(&mut self, url: &str) {
        if let Some(listing) = self.listings.get_mut(url) {
            listing.deletion_error = None;
        }
    }

    /// Whether `url` has a listing (or one being fetched).
    pub(super) fn has_listing(&self, url: &str) -> bool {
        self.listings.contains_key(url)
    }

    /// The host could not delete the Synced index of `database`.
    pub(super) fn deletion_failed(&mut self, url: &str, database: &str) {
        if let Some(listing) = self.listings.get_mut(url) {
            listing.deletion_error = Some(Message {
                id: "settings-servers-sync-delete-failed",
                args: vec![("database", MessageArg::Text(database.to_string()))],
            });
        }
    }

    /// The Synced index of `database` is to be kept: there is nothing to ask.
    pub(super) fn withdraw_removal(&mut self, url: &str, database: &str) {
        self.clear_deletion_error(url);
        self.asked
            .retain(|o| !(o.view.server == url && o.view.database == database));
    }

    pub(super) fn reported(
        &mut self,
        url: &str,
        request: u64,
        result: Result<Vec<SyncDatabaseInfo>, ServerListFailure>,
    ) {
        let Some(listing) = self
            .listings
            .get_mut(url)
            .filter(|l| l.loading && l.request == request)
        else {
            return;
        };
        listing.loading = false;
        match result {
            Ok(databases) => {
                listing.error = None;
                // names the Server makes up must not reach the config
                listing.databases = databases
                    .into_iter()
                    .filter(|d| valid_database_name(&d.name))
                    .collect();
            }
            Err(failure) => listing.error = Some(failure.message()),
        }
    }

    /// Whether the Server listed `database` or the config marks it.
    pub(super) fn knows(&self, server: &ServerDef, database: &str) -> bool {
        server.synced.iter().any(|s| s.database == database)
            || self
                .listings
                .get(&server.url)
                .is_some_and(|l| l.databases.iter().any(|d| d.name == database))
    }

    /// Asks whether to stop keeping the Synced index of `database` (once).
    pub(super) fn ask_removal(&mut self, server: &ServerDef, database: &str) {
        self.withdraw_removal(&server.url, database);
        self.asked.push(Asked {
            view: SyncIndexRemoval {
                server: server.url.clone(),
                database: database.to_string(),
            },
            username: server.username.clone(),
            pin: server.tls_fingerprint.clone(),
        });
    }

    /// The question about `database` is answered.
    pub(super) fn take_removal(&mut self, url: &str, database: &str) -> Option<Deletion> {
        let at = self
            .asked
            .iter()
            .position(|o| o.view.server == url && o.view.database == database)?;
        let o = self.asked.remove(at);
        self.clear_deletion_error(url);
        Some(Deletion {
            url: o.view.server,
            username: o.username,
            pin: o.pin,
            database: o.view.database,
        })
    }

    pub(super) fn view(&self, servers: &[ServerDef]) -> Vec<SyncServerView> {
        servers
            .iter()
            .filter(|s| s.token_id.is_some() && !s.guest)
            .map(|server| {
                let listing = self.listings.get(&server.url);
                let mut rows: BTreeMap<&str, SyncDatabaseView> = BTreeMap::new();
                for info in listing.iter().flat_map(|l| &l.databases) {
                    let marked = server.synced.iter().find(|s| s.database == info.name);
                    let has_stream = info.has_folded_names.unwrap_or(info.has_transform);
                    rows.insert(
                        &info.name,
                        row(
                            &info.name,
                            info.export_size,
                            has_stream.then(|| marked.is_none_or(|m| m.folded_names)),
                            marked,
                        ),
                    );
                }
                for marked in &server.synced {
                    rows.entry(&marked.database)
                        .or_insert_with(|| row(&marked.database, None, None, Some(marked)));
                }
                SyncServerView {
                    url: server.url.clone(),
                    loading: listing.is_some_and(|l| l.loading),
                    error: listing.and_then(|l| l.error.clone()),
                    deletion_error: listing.and_then(|l| l.deletion_error.clone()),
                    databases: rows.into_values().collect(),
                }
            })
            .collect()
    }
}

/// Whether the config of `servers` marks `database` of the Server at `url`
/// for `username`.
fn is_marked(servers: &[ServerDef], url: &str, username: &str, database: &str) -> bool {
    servers.iter().any(|s| {
        s.url == url && s.username == username && s.synced.iter().any(|m| m.database == database)
    })
}

fn row(
    name: &str,
    export_size: Option<u64>,
    folded_names: Option<bool>,
    marked: Option<&SyncedDatabaseDef>,
) -> SyncDatabaseView {
    SyncDatabaseView {
        name: name.to_string(),
        export_size,
        export_size_text: size_text(export_size),
        keep: marked.is_some(),
        folded_names,
        automatic: marked.is_some_and(|m| m.automatic),
        options_enabled: marked.is_some(),
    }
}

/// `[servers."<url>".synced]`, created when `create`, in the form the
/// Server's own entry has (a table, or inline).
fn synced_table<'a>(
    doc: &'a mut DocumentMut,
    url: &str,
    create: bool,
) -> Option<&'a mut dyn TableLike> {
    let entry = doc.get_mut("servers")?.as_table_like_mut()?.get_mut(url)?;
    let is_table = entry.is_table();
    let entry = entry.as_table_like_mut()?;
    if create && entry.get("synced").is_none_or(|i| !i.is_table_like()) {
        let mut table = Table::new();
        // only `[servers."<url>".synced.<database>]` headers show
        table.set_implicit(true);
        let item = if is_table {
            Item::Table(table)
        } else {
            Item::Value(table.into_inline_table().into())
        };
        entry.insert("synced", item);
    }
    entry.get_mut("synced")?.as_table_like_mut()
}

/// Marks `database` (`[servers."<url>".synced.<database>]`, defaults apply).
/// An existing mark is left as it is.
pub(super) fn write_mark(doc: &mut DocumentMut, url: &str, database: &str) {
    let is_table = doc
        .get("servers")
        .and_then(|s| s.get(url))
        .is_some_and(Item::is_table);
    let Some(synced) = synced_table(doc, url, true) else {
        return;
    };
    if synced.get(database).is_none() {
        let item = if is_table {
            Item::Table(Table::new())
        } else {
            Item::Value(toml_edit::InlineTable::new().into())
        };
        synced.insert(database, item);
    }
}

/// Sets a boolean key of a marked Database.
pub(super) fn write_option(
    doc: &mut DocumentMut,
    url: &str,
    database: &str,
    option: SyncOption,
    on: bool,
) {
    let key = match option {
        SyncOption::Keep => return,
        SyncOption::FoldedNames => "folded_names",
        SyncOption::Automatic => "automatic",
    };
    if let Some(mark) = synced_table(doc, url, false)
        .and_then(|t| t.get_mut(database))
        .and_then(Item::as_table_like_mut)
    {
        mark.insert(key, toml_edit::value(on));
    }
}
