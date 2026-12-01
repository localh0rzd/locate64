//! Searching several Databases at once. Works on in-memory Indexes, so it
//! also compiles to WASM; only [`Databases::open`] touches the filesystem.

use crate::hit::Hit;
use crate::index::Index;
use crate::query::{ModifierValue, Query, QueryError};
use crate::search::{SearchContext, SearchOptions, compare_hits, hit_fold_key};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Something worth telling the user that did not stop a search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchWarning {
    /// The Database has never been updated, so it has no Index and no Hits.
    NeverUpdated { database: String },
    /// The Database's Index could not be read.
    Unreadable { database: String, message: String },
    /// The Query names a Source other than `local`, which is unavailable
    /// here. It matches nothing. `position` is the byte offset of the value.
    SourceUnavailable { source: String, position: usize },
}

/// The outcome of a multi-Database search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResults {
    /// Hits from every loaded Database in the requested order, each naming
    /// its Database ([`Hit::database`]).
    pub hits: Vec<Hit>,
    pub warnings: Vec<SearchWarning>,
}

/// How a streamed search ended. The Hits went to the sink as they were found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamOutcome {
    pub warnings: Vec<SearchWarning>,
    /// Hits handed to the sink.
    pub total: usize,
    /// The limit cut the stream: there are more Hits than were handed over.
    pub capped: bool,
    /// The scan was stopped before it finished, so Hits are missing.
    pub cancelled: bool,
}

impl StreamOutcome {
    /// Every Hit was handed over: nothing capped, cancelled or unsearchable.
    pub fn complete(&self) -> bool {
        self.warnings.is_empty() && !self.capped && !self.cancelled
    }
}

/// The outcome of counting Hits across several Databases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountResults {
    pub count: usize,
    pub warnings: Vec<SearchWarning>,
}

/// Why a configured Database has no Index to search.
#[derive(Clone)]
enum Cause {
    NeverUpdated,
    Unreadable(String),
}

/// The Databases a search runs over: loaded Indexes in configuration order,
/// plus Databases that are configured but have no usable Index.
#[derive(Default)]
pub struct Databases {
    loaded: Vec<Arc<Index>>,
    unavailable: Vec<(String, Cause)>,
}

impl Databases {
    pub fn new() -> Databases {
        Databases::default()
    }

    /// Adds an Index under the Database name `database`, which `db:` selects
    /// and Hits carry. Order matters only as the last tie-breaker between
    /// Hits with the same key and Published path.
    pub fn with_index(mut self, database: impl Into<String>, index: Index) -> Databases {
        self.loaded.push(Arc::new(index.with_database(database)));
        self
    }

    /// Adds a Synced index as a Source of its own. Its Hits carry the plain
    /// Database name (so `db:` selects it); only `source:` uses its id.
    pub fn with_synced_index(self, synced: &crate::export::SyncedIndex) -> Databases {
        self.with_shared_index(synced.shared_index())
    }

    /// Adds an Index that is shared with others (a cached filtered view) and
    /// already carries its Database's name.
    pub fn with_shared_index(mut self, index: Arc<Index>) -> Databases {
        self.loaded.push(index);
        self
    }

    /// These Databases as one viewer sees them: Databases for which
    /// `visible(name)` is false are left out entirely (not even as warnings
    /// or as a known `db:` name), and each remaining Index is replaced by
    /// `view(index)`.
    pub fn restricted<E>(
        &self,
        visible: impl Fn(&str) -> bool,
        mut view: impl FnMut(&Arc<Index>) -> Result<Arc<Index>, E>,
    ) -> Result<Databases, E> {
        let loaded = self
            .loaded
            .iter()
            .filter(|i| i.database().is_some_and(&visible))
            .map(&mut view)
            .collect::<Result<Vec<_>, E>>()?;
        let unavailable = self
            .unavailable
            .iter()
            .filter(|(n, _)| visible(n))
            .cloned()
            .collect();
        Ok(Databases {
            loaded,
            unavailable,
        })
    }

    /// The loaded Indexes, in order.
    pub fn indexes(&self) -> impl Iterator<Item = &Arc<Index>> {
        self.loaded.iter()
    }

    /// Records a configured Database that has no Index yet.
    pub fn with_never_updated(mut self, database: impl Into<String>) -> Databases {
        self.unavailable
            .push((database.into(), Cause::NeverUpdated));
        self
    }

    /// Records a configured Database whose Index could not be read.
    pub fn with_unreadable(
        mut self,
        database: impl Into<String>,
        message: impl Into<String>,
    ) -> Databases {
        self.unavailable
            .push((database.into(), Cause::Unreadable(message.into())));
        self
    }

    /// Opens the stored Index of every Database in `config`, in config order.
    /// A Database without an Index, or with one that cannot be read, is
    /// recorded as such rather than failing the others.
    #[cfg(feature = "native")]
    pub fn open(data_dir: &std::path::Path, config: &crate::Config) -> Databases {
        Databases::open_named(data_dir, config.databases().iter().map(|d| d.name()))
    }

    /// Like [`Databases::open`] for Databases known only by name, in the
    /// given order.
    #[cfg(feature = "native")]
    pub fn open_named<N: AsRef<str>>(
        data_dir: &std::path::Path,
        names: impl IntoIterator<Item = N>,
    ) -> Databases {
        use crate::index::{OpenError, open_index};
        names.into_iter().fold(Databases::new(), |set, name| {
            let name = name.as_ref();
            match open_index(data_dir, name) {
                Ok(index) => set.with_index(name, index),
                Err(OpenError::NoIndex) => set.with_never_updated(name),
                Err(e) => set.with_unreadable(name, e.to_string()),
            }
        })
    }

    fn has_source(&self, id: &str) -> bool {
        self.loaded.iter().any(|i| {
            i.source()
                .is_some_and(|s| s.as_str().eq_ignore_ascii_case(id))
        })
    }

    fn knows(&self, name: &str) -> bool {
        self.loaded.iter().any(|i| i.database() == Some(name))
            || self.unavailable.iter().any(|(n, _)| n == name)
    }

    /// Validates the Query against these Databases: an unknown `db:` name is
    /// an error positioned at the name. On success returns the warnings a
    /// search would carry. Databases that cannot be searched are always
    /// reported, even when `db:` leaves them out.
    pub fn check(&self, query: &Query) -> Result<Vec<SearchWarning>, QueryError> {
        let mut warnings: Vec<SearchWarning> = self
            .unavailable
            .iter()
            .map(|(database, cause)| match cause {
                Cause::NeverUpdated => SearchWarning::NeverUpdated {
                    database: database.clone(),
                },
                Cause::Unreadable(message) => SearchWarning::Unreadable {
                    database: database.clone(),
                    message: message.clone(),
                },
            })
            .collect();
        let mut result = Ok(());
        if let Some(e) = query.expr() {
            e.for_each_modifier(&mut |m| match m.parsed() {
                ModifierValue::Db(name) if result.is_ok() && !self.knows(name) => {
                    result = Err(QueryError {
                        kind: crate::QueryErrorKind::Other,
                        message: format!("unknown database `{name}`"),
                        position: m.value_position(),
                    });
                }
                ModifierValue::Source(name)
                    if !name.eq_ignore_ascii_case("local") && !self.has_source(name) =>
                {
                    warnings.push(SearchWarning::SourceUnavailable {
                        source: name.clone(),
                        position: m.value_position(),
                    });
                }
                _ => {}
            });
        }
        result.map(|()| warnings)
    }

    /// Searches every Database and merges the Hits into one list in the
    /// requested order, at most the requested limit.
    pub fn search(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
    ) -> Result<SearchResults, QueryError> {
        self.search_inner(query, ctx, options, None)
            .map(|r| r.expect("a search without a token is never cancelled"))
    }

    /// Like [`Databases::search`], but gives up with `Ok(None)` once `cancel`
    /// is set. The token is checked between scan chunks, so the search stops
    /// promptly even on a huge Index.
    pub fn search_cancellable(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
        cancel: &AtomicBool,
    ) -> Result<Option<SearchResults>, QueryError> {
        self.search_inner(query, ctx, options, Some(cancel))
    }

    /// Evaluates the Query and hands the Hits to `sink` in batches as they are
    /// found, in no particular order (the client sorts). At most `limit` Hits
    /// are handed over; when there are more, the outcome is `capped`. The
    /// scan stops, with the outcome `cancelled`, once `cancel` is set
    /// (checked between scan chunks) or `sink` returns `false`; a cancelled
    /// outcome is never complete.
    pub fn search_streaming(
        &self,
        query: &Query,
        ctx: &SearchContext,
        limit: Option<usize>,
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(Vec<Hit>) -> bool,
    ) -> Result<StreamOutcome, QueryError> {
        let warnings = self.check(query)?;
        let mut total = 0usize;
        let mut capped = false;
        let mut cancelled = false;
        for index in &self.loaded {
            let room = limit.map_or(usize::MAX, |n| n - total);
            let finished = index.search_streaming(query, ctx, room, cancel, &mut |mut batch| {
                let room = limit.map_or(usize::MAX, |n| n - total);
                if batch.len() > room {
                    batch.truncate(room);
                    capped = true;
                }
                total += batch.len();
                if !batch.is_empty() && !sink(batch) {
                    cancelled = true;
                    return false;
                }
                !capped
            });
            if !finished && !capped {
                cancelled = true;
            }
            if capped || cancelled {
                break;
            }
        }
        Ok(StreamOutcome {
            warnings,
            total,
            capped,
            cancelled,
        })
    }

    fn search_inner(
        &self,
        query: &Query,
        ctx: &SearchContext,
        options: &SearchOptions,
        cancel: Option<&AtomicBool>,
    ) -> Result<Option<SearchResults>, QueryError> {
        let warnings = self.check(query)?;
        let search_one = |i: &Index| match cancel {
            Some(c) => i.search_cancellable(query, ctx, options, c),
            None => Some(i.search_with_options(query, ctx, options)),
        };
        // One Index (or none) is already in order.
        if self.loaded.len() <= 1 {
            let hits = match self.loaded.first() {
                Some(i) => match search_one(i) {
                    Some(hits) => hits,
                    None => return Ok(None),
                },
                None => Vec::new(),
            };
            return Ok(Some(SearchResults { hits, warnings }));
        }
        let order = options.requested_order();
        // The first `limit` Hits overall are among the first `limit` of each
        // Database, so each Index is limited before merging. Folded sort keys
        // are computed once per Hit, not once per comparison.
        let mut merged: Vec<(String, usize, Hit)> = Vec::new();
        for (n, index) in self.loaded.iter().enumerate() {
            let Some(hits) = search_one(index) else {
                return Ok(None);
            };
            merged.extend(hits.into_iter().map(|h| (hit_fold_key(order, &h), n, h)));
        }
        let cancelled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
        if cancelled() {
            return Ok(None);
        }
        merged
            .sort_by(|(fa, na, a), (fb, nb, b)| compare_hits(order, a, fa, b, fb).then(na.cmp(nb)));
        if let Some(n) = options.requested_limit() {
            merged.truncate(n);
        }
        if cancelled() {
            return Ok(None);
        }
        Ok(Some(SearchResults {
            hits: merged.into_iter().map(|(_, _, h)| h).collect(),
            warnings,
        }))
    }

    /// The number of Hits across every Database, without building any.
    pub fn count(&self, query: &Query, ctx: &SearchContext) -> Result<CountResults, QueryError> {
        let warnings = self.check(query)?;
        let count = self.loaded.iter().map(|i| i.count_with(query, ctx)).sum();
        Ok(CountResults { count, warnings })
    }
}
