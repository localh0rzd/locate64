//! The GUI host's sync coordinator (export-sync/09): keeps the Synced indexes
//! of the Server's Databases marked in the config up to date, at start-up,
//! when the Server announces "Index updated", and on demand.
//!
//! What to sync and when is `locate64_core::SyncCoordinator`'s; what a sync
//! does to the disk is `locate64_core::sync_stored`'s, the same as `locate64
//! remote sync`, so the GUI and the CLI share the Synced indexes. This glue
//! runs each sync on a thread of its own, turns the engine's events into
//! search-window events for the Database's row (progress, "last synced") and
//! never touches the previous Synced index before the new one is complete:
//! `sync_stored` writes the new Index file atomically.

use crate::LocalSearcher;
use crate::server::{ServerSearcher, Transport};
use crate::sync_http::TransportGet;
use crate::update_host::ServerLink;
use locate64_core::search_window::{SearchWindowEvent, SourceId};
use locate64_core::{
    Config, ServerStorage, StoredSync, StoredSyncError, SyncCoordinator, SyncProgress,
    SyncedDatabaseDef, SyncedSource, SyncedStorage, normal_url, server_source_id, sync_stored,
    unix_now,
};
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Where the search windows' models hear about syncs.
pub type EventSink = Box<dyn Fn(SearchWindowEvent) + Send + Sync>;

/// Starts a job on a thread of its own.
pub type Runner = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// The transport of a sync coordinator that can be retired: once it is, every
/// request fails, so a transfer that is still running stops before it writes.
struct Retirable {
    inner: Arc<dyn Transport>,
    retired: Arc<AtomicBool>,
}

impl Retirable {
    fn check(&self) -> Result<(), crate::server::TransportError> {
        if self.retired.load(Ordering::SeqCst) {
            Err("retired".into())
        } else {
            Ok(())
        }
    }
}

impl Transport for Retirable {
    fn send(
        &self,
        request: &crate::server::Request,
    ) -> Result<crate::server::Response, crate::server::TransportError> {
        self.check()?;
        let reply = self.inner.send(request);
        self.check()?;
        reply
    }

    fn send_bytes(
        &self,
        request: &crate::server::Request,
    ) -> Result<crate::server::BytesResponse, crate::server::TransportError> {
        self.check()?;
        let reply = self.inner.send_bytes(request);
        // retired while it was answered: the sync ends before it writes
        self.check()?;
        reply
    }

    fn send_streaming(
        &self,
        request: &crate::server::Request,
        cancel: &crate::server::CancelSignal,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<crate::server::StreamReply, crate::server::TransportError> {
        self.check()?;
        let reply = self.inner.send_streaming(request, cancel, on_line);
        self.check()?;
        reply
    }
}

/// What is stored of one Database's Synced index.
struct Stored {
    opened: Option<locate64_core::OpenedIndex>,
    last_synced: Option<u64>,
}

/// The Synced indexes of one Server's Databases.
pub struct SyncService {
    coordinator: Mutex<SyncCoordinator>,
    link: ServerLink,
    username: String,
    storage: ServerStorage,
    databases: Mutex<Vec<SyncedDatabaseDef>>,
    transport: Arc<dyn Transport>,
    sink: EventSink,
    runner: Runner,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    /// Searches the Synced indexes while the Server cannot be searched.
    searcher: Option<Arc<LocalSearcher>>,
    /// Databases whose Synced index was deleted by the user: nothing syncs
    /// them (and nothing of theirs is searched) until the config marks them
    /// again.
    blocked: Mutex<BTreeSet<String>>,
    /// The Server was removed or signed in again: another sync coordinator
    /// took over its Synced indexes. A retired one never installs, detaches,
    /// writes or announces anything.
    retired: Arc<AtomicBool>,
}

impl SyncService {
    /// `databases` are the Databases marked for syncing under the Server in
    /// the config; `username` is the User signed in as.
    pub fn new(
        link: ServerLink,
        username: &str,
        storage: ServerStorage,
        databases: Vec<SyncedDatabaseDef>,
        transport: Arc<dyn Transport>,
        sink: EventSink,
    ) -> Arc<SyncService> {
        let retired = Arc::new(AtomicBool::new(false));
        let transport: Arc<dyn Transport> = Arc::new(Retirable {
            inner: transport,
            retired: retired.clone(),
        });
        Arc::new(SyncService {
            coordinator: Mutex::new(SyncCoordinator::new(
                databases.iter().map(|d| (d.database.clone(), d.automatic)),
            )),
            link,
            username: username.to_string(),
            storage,
            databases: Mutex::new(databases),
            transport,
            sink,
            runner: Arc::new(|job| {
                std::thread::spawn(job);
            }),
            clock: Arc::new(unix_now),
            searcher: None,
            blocked: Mutex::default(),
            retired,
        })
    }

    /// Keeps `searcher`'s Synced indexes of this Server's Databases current:
    /// a new one replaces the previous at the swap, and not before.
    pub fn with_searcher(self: Arc<Self>, searcher: Arc<LocalSearcher>) -> Arc<SyncService> {
        self.rebuilt(|s| s.searcher = Some(searcher))
    }

    /// Runs syncs with `runner` instead of a thread each.
    #[doc(hidden)]
    pub fn with_runner(self: Arc<Self>, runner: Runner) -> Arc<SyncService> {
        self.rebuilt(|s| s.runner = runner)
    }

    /// Counts "last synced" in Unix seconds from `clock`.
    #[doc(hidden)]
    pub fn with_clock(
        self: Arc<Self>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Arc<SyncService> {
        self.rebuilt(|s| s.clock = clock)
    }

    fn rebuilt(self: Arc<Self>, change: impl FnOnce(&mut SyncService)) -> Arc<SyncService> {
        let mut service = Arc::try_unwrap(self)
            .unwrap_or_else(|_| panic!("a service is configured before it is shared"));
        change(&mut service);
        Arc::new(service)
    }

    /// Lets go of the Synced indexes and ends for good: a sync still running
    /// stops at its next request, and whatever it ends with is dropped.
    pub fn retire(self: &Arc<Self>) {
        // first: a settle that checks after this never touches the indexes
        // the replacement attaches
        self.retired.store(true, Ordering::SeqCst);
        self.set_synced(Vec::new());
    }

    fn is_retired(&self) -> bool {
        self.retired.load(Ordering::SeqCst)
    }

    /// Whether a sync of `database` runs.
    #[doc(hidden)]
    pub fn is_running(&self, database: &str) -> bool {
        self.coordinator.lock().unwrap().is_running(database)
    }

    /// The user deleted the Synced index of `database` (settings-window/09):
    /// the searcher lets go of it (before its files go: a mapped file cannot
    /// be deleted on Windows), the row forgets its age, and nothing syncs the
    /// Database again until the config marks it again. A sync that runs now
    /// ends by deleting what it made.
    pub fn forget_synced_index(&self, database: &str) {
        self.blocked.lock().unwrap().insert(database.to_string());
        self.detach(database);
        (self.sink)(SearchWindowEvent::LastSyncedChanged {
            source: server_source_id(&self.link.url, database),
            age_secs: None,
        });
    }

    /// The config marks these Databases (again): none of them stays blocked.
    pub fn unblock_marked(&self, marked: &[SyncedDatabaseDef]) {
        self.blocked
            .lock()
            .unwrap()
            .retain(|d| !marked.iter().any(|m| m.database == *d));
    }

    /// Whether the config marks `database` now.
    fn is_marked(&self, database: &str) -> bool {
        self.databases
            .lock()
            .unwrap()
            .iter()
            .any(|d| d.database == database)
    }

    /// A sync ended: a Database still marked searches its stored index, one
    /// un-marked meanwhile lets go of it. `announce` is told which, in the
    /// same step: the check, the effect and the event happen under the marks'
    /// lock, so `set_synced` cannot land between them. The index is read
    /// before the lock is taken.
    fn settle_attachment(&self, database: &str, announce: impl FnOnce(bool)) -> bool {
        if self.is_retired() {
            return false;
        }
        let stored = self.load_stored(database);
        let databases = self.databases.lock().unwrap();
        if self.is_retired() {
            return false;
        }
        let marked = databases.iter().any(|d| d.database == database);
        if marked {
            self.install(database, &stored);
        } else {
            self.detach(database);
        }
        announce(marked);
        marked
    }

    fn is_blocked(&self, database: &str) -> bool {
        self.blocked.lock().unwrap().contains(database)
    }

    fn detach(&self, database: &str) {
        if let Some(searcher) = &self.searcher {
            searcher.set_synced(server_source_id(&self.link.url, database), None);
        }
    }

    /// Whether this serves `username`'s Synced indexes.
    pub fn is_user(&self, username: &str) -> bool {
        self.username == username
    }

    /// Whether this reaches its Server with `token`.
    fn has_token(&self, token: &str) -> bool {
        self.link.token == token
    }

    /// Whether this serves the Server at `url` (any spelling).
    pub fn serves(&self, url: &str) -> bool {
        locate64_core::normal_url(&self.link.url) == locate64_core::normal_url(url)
    }

    /// Opens the stored Synced indexes for the searcher (once, at start-up).
    /// One that cannot be opened is left out: the next sync makes it again.
    pub fn load_stored_indexes(&self) {
        for d in self.databases.lock().unwrap().clone() {
            self.attach(&d.database);
        }
    }

    /// Reads the stored Synced index of `database` and its state, if there
    /// are any. Takes no lock of the service: the files are read outside the
    /// marks' lock.
    fn load_stored(&self, database: &str) -> Stored {
        let file = self.storage.state(&self.username, database);
        let state = file.load().ok().flatten();
        let opened = state.as_ref().and_then(|state| {
            file.open_index(
                &self.storage,
                state,
                SyncedSource::new(&self.link.url, database),
            )
            .ok()
        });
        Stored {
            opened,
            last_synced: state.map(|s| s.last_synced),
        }
    }

    /// Makes `stored` the index searched for `database`, or none when there
    /// is none or the user deleted it. Cheap: call it under the marks' lock.
    fn install(&self, database: &str, stored: &Stored) {
        let Some(searcher) = &self.searcher else {
            return;
        };
        if self.is_blocked(database) {
            return self.detach(database);
        }
        searcher.set_synced(
            server_source_id(&self.link.url, database),
            stored.opened.as_ref().map(|o| &o.index),
        );
    }

    /// Makes the stored Synced index of `database` the one searched, or none
    /// when there is none.
    fn attach(&self, database: &str) {
        let stored = self.load_stored(database);
        self.install(database, &stored);
    }

    /// The age of each stored Synced index, for the models to show before any
    /// sync has run. Needs no network.
    pub fn restored_events(&self) -> Vec<SearchWindowEvent> {
        let now = (self.clock)();
        let databases = self.databases.lock().unwrap().clone();
        databases
            .iter()
            .filter_map(|d| {
                let state = self
                    .storage
                    .state(&self.username, &d.database)
                    .load()
                    .ok()??;
                Some(SearchWindowEvent::LastSyncedChanged {
                    source: server_source_id(&self.link.url, &d.database),
                    age_secs: Some(now.saturating_sub(state.last_synced)),
                })
            })
            .collect()
    }

    /// The config now marks `marked` under this Server (Settings or a config
    /// edit): a newly marked Database is blocked no more, its stored Synced
    /// index is searched and shown, and one marked "sync automatically" syncs
    /// now; a Database no longer marked is let go of. The ones that stay keep
    /// their syncs.
    pub fn set_synced(self: &Arc<Self>, marked: Vec<SyncedDatabaseDef>) {
        // The marks and what is dropped change under the marks' lock, as at
        // the end of a sync: no sync can attach what is just un-marked.
        let new: Vec<SyncedDatabaseDef> = {
            let mut databases = self.databases.lock().unwrap();
            let dropped: Vec<String> = databases
                .iter()
                .filter(|d| !marked.iter().any(|m| m.database == d.database))
                .map(|d| d.database.clone())
                .collect();
            *databases = marked.clone();
            let added = self
                .coordinator
                .lock()
                .unwrap()
                .set_marked(marked.iter().map(|d| (d.database.clone(), d.automatic)));
            for database in dropped {
                self.detach(&database);
                (self.sink)(SearchWindowEvent::LastSyncedChanged {
                    source: server_source_id(&self.link.url, &database),
                    age_secs: None,
                });
            }
            let new: Vec<SyncedDatabaseDef> = marked
                .into_iter()
                .filter(|d| added.contains(&d.database))
                .collect();
            self.unblock_marked(&new);
            new
        };
        // the stored indexes are read outside the lock, then installed if the
        // Database is still marked
        let now = (self.clock)();
        let stored: Vec<Stored> = new.iter().map(|d| self.load_stored(&d.database)).collect();
        {
            let databases = self.databases.lock().unwrap();
            for (d, stored) in new.iter().zip(&stored) {
                if !databases.iter().any(|m| m.database == d.database) {
                    continue;
                }
                self.install(&d.database, stored);
                if let Some(last) = stored.last_synced {
                    (self.sink)(SearchWindowEvent::LastSyncedChanged {
                        source: server_source_id(&self.link.url, &d.database),
                        age_secs: Some(now.saturating_sub(last)),
                    });
                }
            }
        }
        for d in new {
            let start = self.coordinator.lock().unwrap().index_updated(&d.database);
            if start {
                self.begin(d.database);
            }
        }
    }

    /// The GUI started and the Server is reachable.
    pub fn start_up(self: &Arc<Self>) {
        let started = self.coordinator.lock().unwrap().start_up();
        for database in started {
            self.begin(database);
        }
    }

    /// The Server announced "Index updated" for `database`.
    pub fn index_updated(self: &Arc<Self>, database: &str) {
        if self.coordinator.lock().unwrap().index_updated(database) {
            self.begin(database.to_string());
        }
    }

    /// The user asked to sync `database` now.
    pub fn request(self: &Arc<Self>, database: &str) {
        if self.coordinator.lock().unwrap().requested(database) {
            self.begin(database.to_string());
        }
    }

    /// The user chose "Sync now" on the row of `source`: syncs its Database
    /// (a running sync runs once more). `false` when `source` is not one of
    /// this Server's marked Databases, or one whose Synced index was deleted.
    pub fn request_source(self: &Arc<Self>, source: &SourceId) -> bool {
        let Some(database) = self
            .databases
            .lock()
            .unwrap()
            .iter()
            .find(|d| &server_source_id(&self.link.url, &d.database) == source)
            .map(|d| d.database.clone())
            .filter(|d| !self.is_blocked(d))
        else {
            return false;
        };
        self.request(&database);
        true
    }

    /// Starts the sync the coordinator allowed, unless the Synced index was
    /// deleted meanwhile.
    fn begin(self: &Arc<Self>, database: String) {
        if self.is_blocked(&database) {
            self.coordinator.lock().unwrap().failed(&database);
        } else {
            self.spawn(database);
        }
    }

    fn spawn(self: &Arc<Self>, database: String) {
        let me = self.clone();
        (self.runner)(Box::new(move || me.run(&database)));
    }

    /// Syncs `database`, and once more for as long as triggers arrived
    /// during the sync. Blocks.
    fn run(&self, database: &str) {
        loop {
            if self.is_retired() {
                self.coordinator.lock().unwrap().failed(database);
                return;
            }
            // deleted while this waited to run (or to run once more)
            if self.is_blocked(database) {
                self.end_blocked(database);
                return;
            }
            // un-marked while it waited: nothing to download
            if !self.is_marked(database) {
                // a re-mark landing now leaves a follow-up: it is kept
                if !self.coordinator.lock().unwrap().finished(database) {
                    return;
                }
                continue;
            }
            // a panic ends the sync as a failure, not as one that never ends
            let ok =
                catch_unwind(AssertUnwindSafe(|| self.sync_once(database))).unwrap_or_else(|_| {
                    if !self.is_retired() {
                        (self.sink)(SearchWindowEvent::SyncFailed {
                            source: server_source_id(&self.link.url, database),
                        });
                    }
                    false
                });
            if self.is_blocked(database) {
                // deleted while it ran: what it made goes again, and stays gone
                self.end_blocked(database);
                return;
            }
            let mut coordinator = self.coordinator.lock().unwrap();
            if ok {
                if !coordinator.finished(database) {
                    return;
                }
            } else {
                coordinator.failed(database);
                return;
            }
        }
    }

    /// The Synced index of `database` was deleted: nothing of it stays, and
    /// the run ends as a failure of the coordinator's.
    fn end_blocked(&self, database: &str) {
        if self.is_retired() {
            self.coordinator.lock().unwrap().failed(database);
            return;
        }
        // the searcher lets go first: a mapped file cannot be deleted on Windows
        self.detach(database);
        if let Err(e) = self.storage.forget(&self.username, database) {
            tracing::error!("deleting the Synced index of {database} failed: {e}");
        }
        (self.sink)(SearchWindowEvent::LastSyncedChanged {
            source: server_source_id(&self.link.url, database),
            age_secs: None,
        });
        self.coordinator.lock().unwrap().failed(database);
    }

    fn sync_once(&self, database: &str) -> bool {
        let source = server_source_id(&self.link.url, database);
        let say = |event| {
            if !self.is_retired() {
                (self.sink)(event)
            }
        };
        let progress_event = |percent| SearchWindowEvent::SyncProgressChanged {
            source: source.clone(),
            percent,
        };
        let last_synced = |age_secs| SearchWindowEvent::LastSyncedChanged {
            source: source.clone(),
            age_secs,
        };
        let def = self
            .databases
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.database == database)
            .cloned();
        if self.is_retired() {
            return false;
        }
        say(progress_event(Some(0)));
        let mut percent = SyncProgress::new();
        // the row already shows 0 %
        let mut shown = Some(0);
        let job = StoredSync {
            storage: &self.storage,
            username: &self.username,
            database,
            source: SyncedSource::new(&self.link.url, database),
            folded_names: def.as_ref().is_none_or(|d| d.folded_names).into(),
            now: (self.clock)(),
        };
        let transport = TransportGet::new(self.transport.clone(), &self.link.url, &self.link.token);
        let result = sync_stored(transport, &job, &mut |event| {
            if let Some(p) = percent.on(&event)
                && shown.replace(p) != Some(p)
            {
                say(progress_event(Some(p)));
            }
        });
        match result {
            Ok(_) => {
                self.settle_attachment(database, |marked| {
                    say(last_synced(marked.then_some(0)));
                });
                say(SearchWindowEvent::SyncFinished { source });
                true
            }
            Err(error) => {
                if matches!(error, StoredSyncError::Withdrawn { .. }) {
                    self.settle_attachment(database, |_| {});
                    say(last_synced(None));
                }
                say(SearchWindowEvent::SyncFailed { source });
                false
            }
        }
    }
}

static SERVICES: Mutex<Option<Arc<Vec<Arc<SyncService>>>>> = Mutex::new(None);

/// Makes `services` the ones the settings window's host tells about deleted
/// Synced indexes; the next call replaces them (Servers come and go).
pub fn install(services: Arc<Vec<Arc<SyncService>>>) {
    *SERVICES.lock().unwrap() = Some(services);
}

/// The installed services (none before `install`).
pub fn services() -> Arc<Vec<Arc<SyncService>>> {
    SERVICES.lock().unwrap().clone().unwrap_or_default()
}

/// "Sync now" on the row of `source`: the service of its Server syncs the
/// Database, or lets the running sync run once more. `false` when none
/// serves `source`.
pub fn sync_now(services: &[Arc<SyncService>], source: &SourceId) -> bool {
    services.iter().any(|s| s.request_source(source))
}

/// `sync_now`, and the `SyncFailed` event for the row when no service serves
/// `source` (no Synced storage, or a Source that is not a marked Database),
/// so the click is not silent.
pub fn sync_now_or_failed(
    services: &[Arc<SyncService>],
    source: &SourceId,
) -> Option<SearchWindowEvent> {
    (!sync_now(services, source)).then(|| SearchWindowEvent::SyncFailed {
        source: source.clone(),
    })
}

/// What `start_sync_services` works from.
pub struct SyncStart<'a> {
    pub config: &'a Config,
    pub servers: &'a ServerSearcher,
    /// Searches the Synced indexes while a Server is down.
    pub searcher: &'a Arc<LocalSearcher>,
    pub storage: &'a SyncedStorage,
    pub transport: Arc<dyn Transport>,
    /// Where the search windows' models hear about syncs.
    pub sink: Arc<dyn Fn(SearchWindowEvent) + Send + Sync>,
    /// Counts "last synced" from this instead of the system clock.
    #[doc(hidden)]
    pub clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
    /// Runs syncs with this instead of a thread each.
    #[doc(hidden)]
    pub runner: Option<Runner>,
}

/// Makes the sync coordinator of every signed-in Server with Databases marked
/// for syncing, including one that did not answer at start-up (its stored
/// Synced indexes still serve searches): the stored indexes are loaded and
/// their ages sent to the sink. The Databases marked "sync automatically" of
/// a Server that answered sync now (export-sync/09, 13); an unreachable one
/// syncs when it announces "Index updated" or on demand.
pub fn start_sync_services(start: SyncStart<'_>) -> Vec<Arc<SyncService>> {
    follow_servers(&start, &[])
}

/// The services there should be now (the config or the kept Servers changed):
/// a service whose Server is still kept with the same account and token stays
/// as it is, one whose Server is gone or signed in again lets go of its
/// Synced indexes, and a Server with Databases marked for syncing and no
/// service gets one (as at start-up). The marks of the staying ones are
/// `SyncService::set_synced`'s.
pub fn follow_servers(
    start: &SyncStart<'_>,
    current: &[Arc<SyncService>],
) -> Vec<Arc<SyncService>> {
    let mut kept: Vec<Arc<SyncService>> = Vec::new();
    let mut wanted = Vec::new();
    for kept_conn in start.servers.connections() {
        let (url, token) = (kept_conn.url, kept_conn.token);
        let Some(def) = start
            .config
            .servers()
            .iter()
            .find(|d| normal_url(&d.url) == normal_url(&url))
            // the Guest has no account, so no Export sync even for a hand-edited entry
            .filter(|d| !d.guest)
        else {
            continue;
        };
        // signed in as another User while that probe is still to land: the
        // kept connection (and its token) is the old User's, so wait for it
        if def.username != kept_conn.username {
            continue;
        }
        match current
            .iter()
            .find(|s| s.serves(&url) && s.is_user(&def.username) && s.has_token(&token))
        {
            Some(service) => kept.push(service.clone()),
            None if !def.synced.is_empty() => wanted.push((url, token, def)),
            None => {}
        }
    }
    // the old ones go first: a new service of the same Server attaches the
    // indexes they let go of
    for service in current
        .iter()
        .filter(|c| !kept.iter().any(|k| Arc::ptr_eq(k, c)))
    {
        service.retire();
    }
    let mut services = kept;
    for (url, token, def) in wanted {
        let sink = start.sink.clone();
        let mut service = SyncService::new(
            ServerLink { url, token },
            &def.username,
            start.storage.server(&def.url, def.tls_fingerprint.as_ref()),
            def.synced.clone(),
            start.transport.clone(),
            Box::new(move |event| sink(event)),
        )
        .with_searcher(start.searcher.clone());
        if let Some(clock) = &start.clock {
            service = service.with_clock(clock.clone());
        }
        if let Some(runner) = &start.runner {
            service = service.with_runner(runner.clone());
        }
        service.load_stored_indexes();
        for event in service.restored_events() {
            (start.sink)(event);
        }
        if !start.servers.is_unreachable(&def.url) {
            service.start_up();
        }
        services.push(service);
    }
    services
}

/// The sync services of the Server the config names by `url` and `username`
/// (the services serve one User's Synced indexes each).
pub fn services_of<'a>(
    services: &'a [Arc<SyncService>],
    url: &'a str,
    username: &'a str,
) -> impl Iterator<Item = &'a Arc<SyncService>> {
    services
        .iter()
        .filter(move |s| s.serves(url) && s.is_user(username))
}
