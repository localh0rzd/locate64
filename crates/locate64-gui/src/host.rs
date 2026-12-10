use locate64_core::search_window::{LOCAL_HIT_LIMIT, SearchWindowEvent, Source, SourceId};
use locate64_core::{
    Config, Databases, Order, Query, QueryZone, SearchContext, SearchOptions, SyncedIndex,
};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

/// One local Database: its Source and its open Index.
type LocalDatabase = (SourceId, Arc<RwLock<Arc<Databases>>>);

/// Searches the local Databases of a Config, one Source per Database.
pub struct LocalSearcher {
    data_dir: PathBuf,
    /// Each Database's open Index; swapped by [`LocalSearcher::reopen`], the list
    /// by [`LocalSearcher::set_databases`].
    databases: RwLock<Vec<LocalDatabase>>,
    /// The Synced indexes of Server Sources, searched when the Server's own
    /// search is not (the model falls back to them while it is unreachable).
    synced: RwLock<HashMap<SourceId, Arc<Databases>>>,
    /// Newest search counter announced by the model; older searches are stale.
    latest: AtomicU64,
    /// The Query time zone of every search.
    zone: QueryZone,
}

impl LocalSearcher {
    /// Opens the stored Index of every Database in `config`.
    pub fn open(data_dir: &Path, config: &Config) -> LocalSearcher {
        let databases = config
            .databases()
            .iter()
            .map(|d| {
                (
                    SourceId::new(d.name()),
                    Arc::new(RwLock::new(Arc::new(Databases::open_named(
                        data_dir,
                        [d.name()],
                    )))),
                )
            })
            .collect();
        LocalSearcher {
            data_dir: data_dir.to_path_buf(),
            databases: RwLock::new(databases),
            synced: RwLock::default(),
            latest: AtomicU64::new(0),
            zone: QueryZone::system(),
        }
    }

    /// Counts calendar dates in `zone` instead of the system zone. The host
    /// passes the zone the model was given (`Platform::time_zone`), so
    /// narrowing held Hits and a fresh Local search agree even when the
    /// system zone has no IANA name (ADR 0013).
    pub fn in_zone(mut self, zone: QueryZone) -> LocalSearcher {
        self.zone = zone;
        self
    }

    /// Makes `index` the Synced index searched for the Server Source
    /// `source`, or (`None`) forgets it. Searches already running keep the
    /// one they started with, so a swap never interrupts them.
    pub fn set_synced(&self, source: SourceId, index: Option<&SyncedIndex>) {
        let mut synced = self.synced.write().unwrap_or_else(|e| e.into_inner());
        match index {
            Some(index) => {
                synced.insert(source, Arc::new(Databases::new().with_synced_index(index)));
            }
            None => {
                synced.remove(&source);
            }
        }
    }

    /// The local Databases are now `names`, in config order: a new one is opened
    /// (empty until its first Update), a gone one is dropped, the others keep
    /// their open Index. Searches already running keep what they started with.
    pub fn set_databases(&self, names: &[String]) {
        let mut databases = self.databases.write().unwrap_or_else(|e| e.into_inner());
        let mut old = std::mem::take(&mut *databases);
        *databases = names
            .iter()
            .map(|name| {
                let id = SourceId::new(name);
                match old.iter().position(|(o, _)| *o == id) {
                    Some(i) => old.remove(i),
                    None => (
                        id,
                        Arc::new(RwLock::new(Arc::new(Databases::open_named(
                            &self.data_dir,
                            [name.as_str()],
                        )))),
                    ),
                }
            })
            .collect();
    }

    /// Opens the stored Index of `source` again, after an Update replaced it.
    /// Searches already running keep the one they started with.
    pub fn reopen(&self, source: &SourceId) {
        let slot = self
            .databases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(id, _)| id == source)
            .map(|(id, slot)| (id.clone(), slot.clone()));
        if let Some((id, slot)) = slot {
            // An Index that cannot be read keeps the working one.
            match locate64_core::open_index(&self.data_dir, id.as_str()) {
                Ok(index) => {
                    let fresh = Arc::new(Databases::new().with_index(id.as_str(), index));
                    *slot.write().unwrap_or_else(|e| e.into_inner()) = fresh;
                }
                Err(e) => tracing::error!("cannot reopen the Index of {}: {e}", id.as_str()),
            }
        }
    }

    /// The model's Sources, in config order.
    pub fn sources(&self) -> Vec<Source> {
        self.databases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, _)| Source::local(id.as_str()))
            .collect()
    }

    /// The ids of the local Sources: their Hits are files on this machine.
    pub fn source_ids(&self) -> Vec<SourceId> {
        self.databases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Records that the model has moved on to search counter `generation`:
    /// searches of older counters are skipped or their results dropped.
    pub fn supersede_before(&self, generation: u64) {
        self.latest.fetch_max(generation, Ordering::SeqCst);
    }

    fn is_stale(&self, generation: u64) -> bool {
        self.latest.load(Ordering::SeqCst) > generation
    }

    /// Runs one local search and returns its events: `SearchTimed`, then
    /// `LocalHitsReceived`. Empty when a newer search superseded it (before or
    /// while it ran). A Database without a usable Index, or a panic in the
    /// search, yields no Hits.
    pub fn run(
        &self,
        generation: u64,
        source: &SourceId,
        query: &Query,
        order: Order,
    ) -> Vec<SearchWindowEvent> {
        if self.is_stale(generation) {
            return Vec::new();
        }
        let started = Instant::now();
        let mut hits = catch_unwind(AssertUnwindSafe(|| self.search(source, query, order)))
            .unwrap_or_else(|_| {
                tracing::error!("local search of {} panicked", source.as_str());
                Vec::new()
            });
        let elapsed_ms = started.elapsed().as_millis() as u64;
        if self.is_stale(generation) {
            return Vec::new();
        }
        let capped = hits.len() > LOCAL_HIT_LIMIT;
        hits.truncate(LOCAL_HIT_LIMIT);
        vec![
            SearchWindowEvent::SearchTimed {
                generation,
                source: source.clone(),
                elapsed_ms,
            },
            SearchWindowEvent::LocalHitsReceived {
                generation,
                source: source.clone(),
                hits,
                capped,
            },
        ]
    }

    fn search(&self, source: &SourceId, query: &Query, order: Order) -> Vec<locate64_core::Hit> {
        let synced = self
            .synced
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(source)
            .cloned();
        let local = self
            .databases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(id, _)| id == source)
            .map(|(_, dbs)| dbs.read().unwrap_or_else(|e| e.into_inner()).clone());
        synced
            .as_deref()
            .or(local.as_deref())
            .and_then(|dbs| {
                dbs.search(
                    query,
                    &SearchContext::system_clock_in(self.zone.clone()),
                    &SearchOptions::new().order(order).limit(LOCAL_HIT_LIMIT + 1),
                )
                .ok()
            })
            .map(|r| r.hits)
            .unwrap_or_default()
    }
}
