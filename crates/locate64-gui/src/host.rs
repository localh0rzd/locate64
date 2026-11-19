use locate64_core::search_window::{SearchWindowEvent, Source, SourceId};
use locate64_core::{Config, Databases, Query, SearchContext, SearchOptions};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Upper bound on Hits one local search returns to the window. The model
/// clones and orders every held Hit on each view, so this keeps that bounded.
// TODO(search-window/02,03): the cap must move into the model, with a capped
// flag on `LocalHitsReceived`, before the status bar or sorting ship.
const LOCAL_HIT_LIMIT: usize = 10_000;

/// Searches the local Databases of a Config, one Source per Database.
pub struct LocalSearcher {
    databases: Vec<(SourceId, Databases)>,
    /// Newest search counter announced by the model; older searches are stale.
    latest: AtomicU64,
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
                    Databases::open_named(data_dir, [d.name()]),
                )
            })
            .collect();
        LocalSearcher {
            databases,
            latest: AtomicU64::new(0),
        }
    }

    /// The model's Sources, in config order.
    pub fn sources(&self) -> Vec<Source> {
        self.databases
            .iter()
            .map(|(id, _)| Source::local(id.as_str()))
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

    /// Runs one local search. Returns `None` when a newer search superseded it
    /// (before or while it ran). A Query that does not parse, a Database
    /// without a usable Index, or a panic in the search yields no Hits (Query
    /// errors and warnings come with the status-bar ticket).
    pub fn run(
        &self,
        generation: u64,
        source: &SourceId,
        query: &str,
    ) -> Option<SearchWindowEvent> {
        if self.is_stale(generation) {
            return None;
        }
        let hits =
            catch_unwind(AssertUnwindSafe(|| self.search(source, query))).unwrap_or_else(|_| {
                eprintln!("locate64-gui: search for `{query}` panicked");
                Vec::new()
            });
        (!self.is_stale(generation)).then(|| SearchWindowEvent::LocalHitsReceived {
            generation,
            source: source.clone(),
            hits,
        })
    }

    fn search(&self, source: &SourceId, query: &str) -> Vec<locate64_core::Hit> {
        let databases = self.databases.iter().find(|(id, _)| id == source);
        Query::parse(query)
            .ok()
            .zip(databases)
            .and_then(|(query, (_, dbs))| {
                dbs.search(
                    &query,
                    &SearchContext::system_clock(),
                    &SearchOptions::new().limit(LOCAL_HIT_LIMIT),
                )
                .ok()
            })
            .map(|r| r.hits)
            .unwrap_or_default()
    }
}
