//! The host's storage jobs: view settings per Database, Saved searches
//! (local file and each Server's account) and the User menu. Every job may
//! block (files, HTTP), so the app runs them on a thread of its own, in order.

use crate::history::HistoryFile;
use crate::saved_searches::LocalSavedSearches;
use crate::server::{ConnId, ServerSearcher};
use crate::view_settings::ViewSettingsStore;
use locate64_core::search_window::{
    SavedSearch, SavedSearchStore, SearchWindowCommand, SearchWindowEvent, SourceId, UserMenuItem,
    ViewSettings,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, mpsc};

/// One unit of storage work.
#[derive(Clone, Debug, PartialEq)]
pub enum StorageJob {
    /// Answered with `ViewSettingsLoaded`.
    LoadViewSettings(SourceId),
    PersistViewSettings(SourceId, ViewSettings),
    /// Answered with `SaveSearchStored` or `SaveSearchFailed`, always.
    SaveSearch(SavedSearch),
    /// Answered with `SavedSearchesLoaded`, or nothing when a Server fails.
    LoadSavedSearches(SavedSearchStore),
    /// Replaces the History file with the model's list, most recent first.
    StoreHistory(Vec<String>),
}

/// Which queue a job waits in: files never wait behind a Server's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// Files on this machine.
    Local,
    /// A Server's account (HTTP).
    Remote,
}

impl StorageJob {
    /// The queue the job belongs in. Jobs of one lane run in order.
    pub fn lane(&self) -> Lane {
        match self {
            StorageJob::SaveSearch(SavedSearch {
                store: SavedSearchStore::Account { .. },
                ..
            })
            | StorageJob::LoadSavedSearches(SavedSearchStore::Account { .. }) => Lane::Remote,
            _ => Lane::Local,
        }
    }

    /// What the model is told when the job could not run at all (the worker
    /// is gone or the job panicked): the answers it is waiting for, as
    /// failures. Nothing the model waits for goes unanswered.
    pub fn fallback_events(&self) -> Vec<SearchWindowEvent> {
        match self {
            StorageJob::LoadViewSettings(database) => {
                vec![SearchWindowEvent::ViewSettingsLoaded {
                    database: database.clone(),
                    settings: None,
                }]
            }
            StorageJob::SaveSearch(search) => {
                vec![SearchWindowEvent::SaveSearchFailed { key: search.key() }]
            }
            StorageJob::PersistViewSettings(..)
            | StorageJob::LoadSavedSearches(_)
            | StorageJob::StoreHistory(_) => Vec::new(),
        }
    }
}

/// Runs storage jobs on two threads, one per [`Lane`], and hands the model
/// events they produce to `deliver` (which must hop to the UI thread).
pub struct StorageQueue {
    local: mpsc::Sender<StorageJob>,
    remote: mpsc::Sender<StorageJob>,
}

impl StorageQueue {
    /// Starts the two worker threads.
    /// For tests, which have no connection to check an answer against; the
    /// app uses `spawn_with_origin`.
    pub fn spawn(
        storage: Storage,
        deliver: impl Fn(Vec<SearchWindowEvent>) + Send + Sync + 'static,
    ) -> StorageQueue {
        Self::spawn_with_origin(storage, move |events, _| deliver(events))
    }

    /// Like `spawn`; an answer got through a Server connection also names it,
    /// so the host can drop it on arrival if that sign-in is gone.
    pub fn spawn_with_origin(
        storage: Storage,
        deliver: impl Fn(Vec<SearchWindowEvent>, Option<ConnId>) + Send + Sync + 'static,
    ) -> StorageQueue {
        let storage = Arc::new(storage);
        let deliver = Arc::new(deliver);
        let lane = |name: &str| {
            let (tx, rx) = mpsc::channel::<StorageJob>();
            let (storage, deliver) = (storage.clone(), deliver.clone());
            let started = std::thread::Builder::new()
                .name(format!("storage-{name}"))
                .spawn(move || {
                    for job in rx {
                        let fallback = job.fallback_events();
                        let (events, origin) =
                            catch_unwind(AssertUnwindSafe(|| storage.execute_with_origin(job)))
                                .unwrap_or((fallback, None));
                        if !events.is_empty() {
                            // A failing `deliver` must not end the worker.
                            let _ = catch_unwind(AssertUnwindSafe(|| deliver(events, origin)));
                        }
                    }
                });
            // No thread: the sender is dead and `submit` reports the fallback.
            if started.is_err() {
                tracing::error!("cannot start the {name} storage thread");
            }
            tx
        };
        StorageQueue {
            local: lane("local"),
            remote: lane("remote"),
        }
    }

    /// A queue whose workers are gone: every `submit` hands the job's
    /// fallback back. For tests, and for a host that cannot start threads.
    pub fn disconnected() -> StorageQueue {
        StorageQueue {
            local: mpsc::channel().0,
            remote: mpsc::channel().0,
        }
    }

    /// Queues `job`. When its worker is gone the job cannot run: the events
    /// the model is waiting for are returned and must be delivered.
    pub fn submit(&self, job: StorageJob) -> Result<(), Vec<SearchWindowEvent>> {
        let queue = match job.lane() {
            Lane::Local => &self.local,
            Lane::Remote => &self.remote,
        };
        queue.send(job).map_err(|e| e.0.fallback_events())
    }
}

/// The job a model command asks for, if it is a storage command.
pub fn job_for(command: &SearchWindowCommand) -> Option<StorageJob> {
    match command {
        SearchWindowCommand::LoadViewSettings { database } => {
            Some(StorageJob::LoadViewSettings(database.clone()))
        }
        SearchWindowCommand::PersistViewSettings { database, settings } => Some(
            StorageJob::PersistViewSettings(database.clone(), settings.clone()),
        ),
        SearchWindowCommand::LoadAccountSavedSearches { server } => {
            Some(StorageJob::LoadSavedSearches(SavedSearchStore::Account {
                server: server.clone(),
            }))
        }
        SearchWindowCommand::SaveSearch { search } => Some(StorageJob::SaveSearch(search.clone())),
        SearchWindowCommand::StoreHistory { entries } => {
            Some(StorageJob::StoreHistory(entries.clone()))
        }
        _ => None,
    }
}

/// Executes storage jobs.
pub struct Storage {
    view_settings: ViewSettingsStore,
    local: LocalSavedSearches,
    servers: Arc<ServerSearcher>,
    history: HistoryFile,
}

impl Storage {
    /// Stores next to the config file, in `config_dir`.
    pub fn new(config_dir: &Path, servers: Arc<ServerSearcher>) -> Storage {
        Storage {
            view_settings: ViewSettingsStore::in_dir(config_dir),
            local: LocalSavedSearches::in_dir(config_dir),
            servers,
            history: HistoryFile::in_dir(config_dir),
        }
    }

    /// The loads to run at startup: the local Saved searches, then each
    /// signed-in Server's.
    pub fn startup_jobs(&self) -> Vec<StorageJob> {
        std::iter::once(SavedSearchStore::Local)
            .chain(
                self.servers
                    .server_urls()
                    .into_iter()
                    .map(|server| SavedSearchStore::Account { server }),
            )
            .map(StorageJob::LoadSavedSearches)
            .collect()
    }

    /// Runs `job` and returns the events to feed the model.
    pub fn execute(&self, job: StorageJob) -> Vec<SearchWindowEvent> {
        self.execute_with_origin(job).0
    }

    /// `execute`, with the Server connection an account's answer came through.
    pub fn execute_with_origin(&self, job: StorageJob) -> (Vec<SearchWindowEvent>, Option<ConnId>) {
        let mut origin = None;
        let events = self.run(job, &mut origin);
        (events, origin)
    }

    fn run(&self, job: StorageJob, origin: &mut Option<ConnId>) -> Vec<SearchWindowEvent> {
        match job {
            StorageJob::LoadViewSettings(database) => {
                let settings = self.view_settings.load(&database);
                vec![SearchWindowEvent::ViewSettingsLoaded { database, settings }]
            }
            StorageJob::PersistViewSettings(database, settings) => {
                if let Err(e) = self.view_settings.store(&database, &settings) {
                    tracing::error!("cannot store the view settings: {e}");
                }
                Vec::new()
            }
            StorageJob::SaveSearch(search) => {
                let key = search.key();
                let stored = match &search.store {
                    SavedSearchStore::Local => self.local.upsert(&search).map(|()| None),
                    SavedSearchStore::Account { .. } => self
                        .servers
                        .save_search(&search)
                        .map_err(std::io::Error::other),
                };
                match stored {
                    Ok(id) => vec![SearchWindowEvent::SaveSearchStored { key, id }],
                    Err(e) => {
                        tracing::error!("cannot store the Saved search: {e}");
                        vec![SearchWindowEvent::SaveSearchFailed { key }]
                    }
                }
            }
            StorageJob::StoreHistory(entries) => {
                if let Err(e) = self.history.store(&entries) {
                    tracing::error!("cannot write the History file: {e}");
                }
                Vec::new()
            }
            StorageJob::LoadSavedSearches(store) => {
                let searches = match &store {
                    SavedSearchStore::Local => Ok(self.local.load()),
                    SavedSearchStore::Account { server } => {
                        self.servers.saved_searches_of(server).map(|(s, n, id)| {
                            *origin = Some(id);
                            (s, n)
                        })
                    }
                };
                match searches {
                    Ok((searches, skipped)) => {
                        vec![SearchWindowEvent::SavedSearchesLoaded {
                            store,
                            searches,
                            skipped,
                        }]
                    }
                    Err(_) => Vec::new(),
                }
            }
        }
    }
}

/// What a User menu item does on the native GUI.
#[derive(Clone, Debug, PartialEq)]
pub enum UserMenuResult {
    /// Open the Settings window, where Servers are signed out and API tokens
    /// are minted and revoked.
    OpenSettings,
    Job(StorageJob),
    Nothing,
}

/// Carries out a User menu item for `server` (the Server's name, as in `Source::server`).
/// "Account Saved searches" reloads that account's list; the Server has no
/// page for them until the web UI exists (search-window/17).
pub fn user_menu_action(item: UserMenuItem, server: Option<&str>) -> UserMenuResult {
    match (item, server) {
        (UserMenuItem::SignOut, _) => UserMenuResult::OpenSettings,
        // the model opens Settings for these itself (`SearchWindowCommand::OpenSettings`)
        (UserMenuItem::Account | UserMenuItem::SignIn, _) => UserMenuResult::Nothing,
        (UserMenuItem::AccountSavedSearches, Some(server)) => {
            UserMenuResult::Job(StorageJob::LoadSavedSearches(SavedSearchStore::Account {
                server: server.to_string(),
            }))
        }
        (UserMenuItem::AccountSavedSearches, None) => UserMenuResult::Nothing,
    }
}
