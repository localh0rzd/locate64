use locate64_core::search_window::{LOCAL_HIT_LIMIT, SearchWindowEvent, Source, SourceId};
use locate64_core::{
    Config, Databases, Order, Query, QueryZone, SearchContext, SearchOptions, SyncedIndex,
};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime};

/// One local Database: its Source and its open Index.
type LocalDatabase = (SourceId, Arc<RwLock<Arc<Databases>>>);

/// What a stat of an Index file says about the version in it: when a
/// replacement (another process, the nightly timer) changes any part, the
/// Index is read again. `None`: no file.
type IndexStamp = Option<(u64, Option<SystemTime>, u64)>;

fn stamp_of(data_dir: &Path, database: &str) -> IndexStamp {
    let meta = std::fs::metadata(locate64_core::index_path(data_dir, database)).ok()?;
    #[cfg(unix)]
    let identity = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let identity = 0;
    Some((meta.len(), meta.modified().ok(), identity))
}

/// Searches the local Databases of a Config, one Source per Database.
pub struct LocalSearcher {
    data_dir: PathBuf,
    /// Each Database's open Index; swapped by [`LocalSearcher::reopen`], the list
    /// by [`LocalSearcher::set_databases`].
    databases: RwLock<Vec<LocalDatabase>>,
    /// The Synced indexes of Server Sources, searched when the Server's own
    /// search is not (the model falls back to them while it is unreachable).
    synced: RwLock<HashMap<SourceId, Arc<Databases>>>,
    /// The Index file each Database was last opened from, for
    /// [`LocalSearcher::reopen_changed`].
    stamps: Mutex<HashMap<SourceId, IndexStamp>>,
    /// Newest search counter announced by the model; older searches are stale.
    latest: AtomicU64,
    /// The Query time zone of every search.
    zone: QueryZone,
}

impl LocalSearcher {
    /// Opens the stored Index of every Database in `config`.
    pub fn open(data_dir: &Path, config: &Config) -> LocalSearcher {
        let mut stamps = HashMap::new();
        let databases = config
            .databases()
            .iter()
            .map(|d| {
                stamps.insert(SourceId::new(d.name()), stamp_of(data_dir, d.name()));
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
            stamps: Mutex::new(stamps),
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
                        {
                            let stamp = stamp_of(&self.data_dir, name);
                            self.note_stamp(id.clone(), stamp);
                            id
                        },
                        Arc::new(RwLock::new(Arc::new(Databases::open_named(
                            &self.data_dir,
                            [name.as_str()],
                        )))),
                    ),
                }
            })
            .collect();
    }

    /// Opens the stored Index of `source` again, after an Update replaced it,
    /// and says whether a new one is held now. Searches already running keep
    /// the one they started with. An Index that is gone or cannot be read keeps
    /// the working one; a file that is no Index is not looked at again by
    /// [`Self::reopen_if_changed`] until it is written again, and a read error
    /// is tried again at the next look.
    pub fn reopen(&self, source: &SourceId) -> bool {
        let slot = self
            .databases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(id, _)| id == source)
            .map(|(id, slot)| (id.clone(), slot.clone()));
        let Some((id, slot)) = slot else {
            return false;
        };
        // taken before the open: a replacement during it is seen next time
        let stamp = stamp_of(&self.data_dir, id.as_str());
        if stamp.is_none() {
            // deleted: nothing to open, and nothing to look at again
            self.note_stamp(id, None);
            return false;
        }
        match locate64_core::open_index(&self.data_dir, id.as_str()) {
            Ok(index) => {
                let fresh = Arc::new(Databases::new().with_index(id.as_str(), index));
                *slot.write().unwrap_or_else(|e| e.into_inner()) = fresh;
                self.note_stamp(id, stamp);
                true
            }
            Err(e) => {
                tracing::error!("cannot reopen the Index of {}: {e}", id.as_str());
                // A file that is read but is no Index stays that until it is written again: the
                // stamp is remembered so the next look does not open and log it again. A read
                // error may pass, so it is tried again.
                if matches!(e, locate64_core::OpenError::Invalid(_)) {
                    self.note_stamp(id, stamp);
                }
                false
            }
        }
    }

    fn note_stamp(&self, id: SourceId, stamp: IndexStamp) {
        self.stamps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, stamp);
    }

    /// As [`Self::reopen`], unless the Index file is the one `source` was
    /// opened from already (the look of an earlier tick saw the replacement).
    pub fn reopen_if_changed(&self, source: &SourceId) -> bool {
        let known = self
            .stamps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(source)
            .cloned();
        if known.as_ref() == Some(&stamp_of(&self.data_dir, source.as_str())) {
            return false;
        }
        self.reopen(source)
    }

    /// Opens again each Database whose Index file is not the one it was
    /// opened from (written by another process: `locate64 update`, the
    /// nightly timer; or a Database that had none) and returns the ones that
    /// were opened. One stat per Database, no writes; it may block on a slow
    /// mount, so call it off the UI thread.
    pub fn reopen_changed(&self) -> Vec<SourceId> {
        self.source_ids()
            .into_iter()
            .filter(|id| self.reopen_if_changed(id))
            .collect()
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
