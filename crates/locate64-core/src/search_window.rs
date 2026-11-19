//! The search-window model: all search-window behaviour, free of I/O and UI.
//!
//! The host feeds it [`SearchWindowEvent`]s, reads the [`ViewState`] and drains
//! [`SearchWindowCommand`]s to execute. Time only enters as events.

use crate::hit::Hit;
use crate::search::{Order, compare_hits};

/// Typing pause before a local search starts.
const LOCAL_DEBOUNCE_MS: u32 = 150;

/// Identifies a Source within one search window.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SourceId(String);

impl SourceId {
    /// A Source id from its name.
    pub fn new(id: impl Into<String>) -> SourceId {
        SourceId(id.into())
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A place Hits come from. Only local Databases so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    id: SourceId,
}

impl Source {
    /// A local Database Source with the given id.
    pub fn local(id: impl Into<String>) -> Source {
        Source {
            id: SourceId::new(id),
        }
    }
}

/// Platform inputs. Empty for now; later issues add native/web, macOS, etc.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Platform {}

/// Something that happened, reported by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchWindowEvent {
    /// The Query text was edited.
    QueryChanged(String),
    /// A debounce timer requested earlier has elapsed.
    DebounceElapsed {
        /// Search counter of the request that scheduled the timer (not an Index version).
        generation: u64,
    },
    /// A local search finished.
    LocalHitsReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Source that was searched.
        source: SourceId,
        /// Its Hits, in any order.
        hits: Vec<Hit>,
    },
}

/// A side effect the host should perform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchWindowCommand {
    /// Send `DebounceElapsed` back after `delay_ms`.
    ScheduleDebounce {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// How long to wait, in milliseconds.
        delay_ms: u32,
    },
    /// Search a local Source and answer with `LocalHitsReceived`.
    RunLocalSearch {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// The Source to search.
        source: SourceId,
        /// The Query text.
        query: String,
    },
}

/// What the window shows in its main area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The Start panel (no Query).
    StartPanel,
    /// The result list.
    Results,
}

/// A Fluent message argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageArg {
    /// A number.
    Number(u64),
    /// Plain text.
    Text(String),
}

/// A Fluent message id with arguments; the UI renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The Fluent message id.
    pub id: &'static str,
    /// Named arguments.
    pub args: Vec<(&'static str, MessageArg)>,
}

/// One visible row of the result list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The Source the Hit came from.
    pub source: SourceId,
    /// The Hit.
    pub hit: Hit,
}

/// Everything a UI renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewState {
    /// The Query text.
    pub query: String,
    /// Start panel or results.
    pub mode: Mode,
    /// Visible rows, in display order.
    pub rows: Vec<Row>,
    /// Status-bar count; `None` in the Start panel and until the current search returns.
    pub status: Option<Message>,
}

/// The search-window model.
pub struct SearchWindow {
    sources: Vec<Source>,
    query: String,
    /// Per-search counter, bumped on every Query edit.
    generation: u64,
    /// Search counter the held Hits belong to.
    hits_generation: Option<u64>,
    /// Hits per Source, in `sources` order.
    hits: Vec<Vec<Hit>>,
    commands: Vec<SearchWindowCommand>,
}

impl SearchWindow {
    /// A window over the given Sources, showing the Start panel.
    pub fn new(sources: Vec<Source>, _platform: Platform) -> SearchWindow {
        let hits = vec![Vec::new(); sources.len()];
        SearchWindow {
            sources,
            query: String::new(),
            generation: 0,
            hits_generation: None,
            hits,
            commands: Vec::new(),
        }
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SearchWindowEvent) {
        match event {
            SearchWindowEvent::QueryChanged(text) => {
                self.generation += 1;
                self.query = text;
                if self.is_start_panel() {
                    self.hits.iter_mut().for_each(Vec::clear);
                    self.hits_generation = None;
                } else {
                    // Previous rows stay until the new search returns.
                    self.commands.push(SearchWindowCommand::ScheduleDebounce {
                        generation: self.generation,
                        delay_ms: LOCAL_DEBOUNCE_MS,
                    });
                }
            }
            SearchWindowEvent::DebounceElapsed { generation } => {
                if generation != self.generation || self.is_start_panel() {
                    return;
                }
                for source in &self.sources {
                    self.commands.push(SearchWindowCommand::RunLocalSearch {
                        generation,
                        source: source.id.clone(),
                        query: self.query.clone(),
                    });
                }
            }
            SearchWindowEvent::LocalHitsReceived {
                generation,
                source,
                hits,
            } => {
                if generation != self.generation || self.is_start_panel() {
                    return;
                }
                let Some(pos) = self.sources.iter().position(|s| s.id == source) else {
                    return;
                };
                if self.hits_generation != Some(generation) {
                    self.hits.iter_mut().for_each(Vec::clear);
                    self.hits_generation = Some(generation);
                }
                self.hits[pos] = hits;
            }
        }
    }

    /// Takes the side effects queued since the last call.
    pub fn drain_commands(&mut self) -> Vec<SearchWindowCommand> {
        std::mem::take(&mut self.commands)
    }

    /// The current view state.
    pub fn view(&self) -> ViewState {
        let start = self.is_start_panel();
        let mut rows: Vec<(usize, Row)> = self
            .hits
            .iter()
            .enumerate()
            .flat_map(|(n, hits)| {
                hits.iter().map(move |hit| {
                    (
                        n,
                        Row {
                            source: self.sources[n].id.clone(),
                            hit: hit.clone(),
                        },
                    )
                })
            })
            .collect();
        rows.sort_by(|(na, a), (nb, b)| {
            compare_hits(Order::Ranked, &a.hit, "", &b.hit, "").then(na.cmp(nb))
        });
        let status = (!start && self.hits_generation == Some(self.generation)).then(|| Message {
            id: "status-hit-count",
            args: vec![("count", MessageArg::Number(rows.len() as u64))],
        });
        ViewState {
            query: self.query.clone(),
            mode: if start {
                Mode::StartPanel
            } else {
                Mode::Results
            },
            rows: rows.into_iter().map(|(_, r)| r).collect(),
            status,
        }
    }

    fn is_start_panel(&self) -> bool {
        self.query.trim().is_empty()
    }
}
