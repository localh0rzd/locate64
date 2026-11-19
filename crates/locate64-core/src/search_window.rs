//! The search-window model: all search-window behaviour, free of I/O and UI.
//!
//! The host feeds it [`SearchWindowEvent`]s, reads the [`ViewState`] and drains
//! [`SearchWindowCommand`]s to execute. Time only enters as events.

use crate::hit::Hit;
pub use crate::message::{Message, MessageArg};
use crate::search::{Order, compare_hits};

/// Typing pause before a local search starts.
const LOCAL_DEBOUNCE_MS: u32 = 150;
/// Typing pause before a Server search starts.
const SERVER_PAUSE_MS: u32 = 400;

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

/// A place Hits come from: a local Database or a Database on a Server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    id: SourceId,
    kind: SourceKind,
}

/// Where a Source is searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// A local Database or Synced index, searched by Local search.
    Local,
    /// A Database on a Server, searched by Server search.
    Server,
}

impl Source {
    /// A local Database Source with the given id.
    pub fn local(id: impl Into<String>) -> Source {
        Source {
            id: SourceId::new(id),
            kind: SourceKind::Local,
        }
    }

    /// A Database on a Server, searched by Server search.
    pub fn server(id: impl Into<String>) -> Source {
        Source {
            id: SourceId::new(id),
            kind: SourceKind::Server,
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
    /// Enter was pressed in the Query field: start pending searches now.
    EnterPressed,
    /// A Server-search pause timer requested earlier has elapsed.
    ServerPauseElapsed {
        /// Search counter of the request that scheduled the timer (not an Index version).
        generation: u64,
    },
    /// One page of a Server search arrived.
    ServerPageReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// Offset of the page's first Hit; 0 replaces the Source's Hits, later pages append.
        offset: u64,
        /// The page's Hits, in any order.
        hits: Vec<Hit>,
        /// How many Hits the Server found in all (at most its cap), not just on this page.
        total: u64,
        /// Whether the Server capped the result.
        capped: bool,
    },
    /// The last page of a Server search was received.
    ServerSearchFinished {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// A Source was checked or unchecked.
    SourceToggled {
        /// The Source.
        source: SourceId,
        /// Its new state.
        checked: bool,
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
    /// Send `ServerPauseElapsed` back after `delay_ms`.
    ScheduleServerPause {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// How long to wait, in milliseconds.
        delay_ms: u32,
    },
    /// Start a Server search and answer with `ServerPageReceived` pages.
    StartServerSearch {
        /// Search counter to echo back (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
        /// The Query text.
        query: String,
    },
    /// Abandon a Server search that a newer one superseded.
    CancelServerSearch {
        /// Search counter of the search to abandon (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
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
    /// Whether the Source column is shown (more than one Source checked).
    pub show_source_column: bool,
    /// Status-bar count; `None` in the Start panel and until the current search returns.
    pub status: Option<Message>,
}

/// One Source with everything the window holds for it.
struct SourceState {
    source: Source,
    checked: bool,
    /// Hits received for the current search.
    hits: Vec<Hit>,
    /// Hits the Server reports in all; only meaningful for Server Sources.
    total: u64,
    /// The Server capped the current result.
    capped: bool,
    /// Generation of a Server search started and not yet finished.
    in_flight_generation: Option<u64>,
    /// A local search was started for the current Query and has not answered.
    local_in_flight: bool,
}

impl SourceState {
    fn clear_result(&mut self) {
        self.hits.clear();
        self.total = 0;
        self.capped = false;
    }
}

/// The search-window model.
pub struct SearchWindow {
    sources: Vec<SourceState>,
    query: String,
    /// Per-search counter, bumped on every Query edit.
    generation: u64,
    /// Search counter the held Hits belong to.
    hits_generation: Option<u64>,
    commands: Vec<SearchWindowCommand>,
    local_started: bool,
    server_started: bool,
}

impl SearchWindow {
    /// A window over the given Sources, showing the Start panel.
    pub fn new(sources: Vec<Source>, _platform: Platform) -> SearchWindow {
        SearchWindow {
            sources: sources
                .into_iter()
                .map(|source| SourceState {
                    source,
                    checked: true,
                    hits: Vec::new(),
                    total: 0,
                    capped: false,
                    in_flight_generation: None,
                    local_in_flight: false,
                })
                .collect(),
            query: String::new(),
            generation: 0,
            hits_generation: None,
            commands: Vec::new(),
            local_started: false,
            server_started: false,
        }
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SearchWindowEvent) {
        match event {
            SearchWindowEvent::QueryChanged(text) => {
                self.generation += 1;
                self.local_started = false;
                self.server_started = false;
                self.query = text;
                for pos in 0..self.sources.len() {
                    self.cancel_in_flight(pos);
                    self.sources[pos].local_in_flight = false;
                }
                if self.is_start_panel() {
                    self.sources.iter_mut().for_each(SourceState::clear_result);
                    self.hits_generation = None;
                } else {
                    // Previous rows stay until the new search returns.
                    self.commands.push(SearchWindowCommand::ScheduleDebounce {
                        generation: self.generation,
                        delay_ms: LOCAL_DEBOUNCE_MS,
                    });
                    if self.active(SourceKind::Server).next().is_some() {
                        self.commands
                            .push(SearchWindowCommand::ScheduleServerPause {
                                generation: self.generation,
                                delay_ms: SERVER_PAUSE_MS,
                            });
                    }
                }
            }
            SearchWindowEvent::DebounceElapsed { generation } => {
                if self.is_current(generation) {
                    self.start_local();
                }
            }
            SearchWindowEvent::EnterPressed => {
                if !self.is_start_panel() {
                    self.start_local();
                    self.start_server();
                }
            }
            SearchWindowEvent::ServerPauseElapsed { generation } => {
                if self.is_current(generation) {
                    self.start_server();
                }
            }
            SearchWindowEvent::ServerPageReceived {
                generation,
                source,
                offset,
                hits,
                total,
                capped,
            } => {
                let Some(pos) = self.accept_result(generation, &source) else {
                    return;
                };
                let state = &mut self.sources[pos];
                if offset == 0 {
                    state.hits = hits;
                } else if offset == state.hits.len() as u64 {
                    state.hits.extend(hits);
                } else {
                    return; // duplicate or out-of-order page
                }
                state.total = total;
                state.capped |= capped;
            }
            SearchWindowEvent::ServerSearchFinished { generation, source } => {
                if let Some(pos) = self.accept_result(generation, &source) {
                    let state = &mut self.sources[pos];
                    if state.in_flight_generation == Some(generation) {
                        state.in_flight_generation = None;
                    }
                }
            }
            SearchWindowEvent::SourceToggled { source, checked } => {
                if let Some(pos) = self.position_of(&source) {
                    self.sources[pos].checked = checked;
                    if !checked {
                        self.cancel_in_flight(pos);
                        self.sources[pos].local_in_flight = false;
                    }
                }
            }
            SearchWindowEvent::LocalHitsReceived {
                generation,
                source,
                hits,
            } => {
                if let Some(pos) = self.accept_result(generation, &source) {
                    self.sources[pos].hits = hits;
                    self.sources[pos].local_in_flight = false;
                }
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
            .sources
            .iter()
            .enumerate()
            .filter(|(_, state)| state.checked)
            .flat_map(|(pos, state)| {
                state.hits.iter().map(move |hit| {
                    (
                        pos,
                        Row {
                            source: state.source.id.clone(),
                            hit: hit.clone(),
                        },
                    )
                })
            })
            .collect();
        rows.sort_by(|(pa, a), (pb, b)| {
            compare_hits(Order::Ranked, &a.hit, "", &b.hit, "").then(pa.cmp(pb))
        });
        let checked = || self.sources.iter().filter(|s| s.checked);
        let capped = checked().any(|s| s.capped);
        // Local Sources count their Hits; Servers report their own total.
        let count: u64 = checked()
            .map(|s| match s.source.kind {
                SourceKind::Local => s.hits.len() as u64,
                SourceKind::Server => s.total,
            })
            .sum();
        let status = (!start && self.hits_generation == Some(self.generation) && !self.pending())
            .then(|| Message {
                id: if capped {
                    "status-hit-count-capped"
                } else {
                    "status-hit-count"
                },
                args: vec![("count", MessageArg::Number(count))],
            });
        ViewState {
            query: self.query.clone(),
            mode: if start {
                Mode::StartPanel
            } else {
                Mode::Results
            },
            show_source_column: checked().count() > 1,
            rows: rows.into_iter().map(|(_, r)| r).collect(),
            status,
        }
    }

    /// Checked Sources of one kind, as (position, state).
    fn active(&self, kind: SourceKind) -> impl Iterator<Item = (usize, &SourceState)> {
        self.sources
            .iter()
            .enumerate()
            .filter(move |(_, s)| s.source.kind == kind && s.checked)
    }

    fn position_of(&self, id: &SourceId) -> Option<usize> {
        self.sources.iter().position(|s| &s.source.id == id)
    }

    /// Whether `generation` is the current, non-empty search.
    fn is_current(&self, generation: u64) -> bool {
        generation == self.generation && !self.is_start_panel()
    }

    /// The single guard for incoming results: the position of a known Source,
    /// provided the result belongs to the current search. Adopts the generation.
    fn accept_result(&mut self, generation: u64, source: &SourceId) -> Option<usize> {
        if !self.is_current(generation) {
            return None;
        }
        let pos = self.position_of(source)?;
        // Discard Hits of an older search when the first answer of a new one arrives.
        if self.hits_generation != Some(generation) {
            self.sources.iter_mut().for_each(SourceState::clear_result);
            self.hits_generation = Some(generation);
        }
        Some(pos)
    }

    /// A Server search for the current Query is waiting to start or still running.
    fn pending(&self) -> bool {
        let waiting = !self.server_started && self.active(SourceKind::Server).next().is_some();
        // Unchecking clears both in-flight markers, so no `checked` test is needed.
        waiting
            || self
                .sources
                .iter()
                .any(|s| s.in_flight_generation.is_some() || s.local_in_flight)
    }

    fn cancel_in_flight(&mut self, pos: usize) {
        if let Some(generation) = self.sources[pos].in_flight_generation.take() {
            self.commands.push(SearchWindowCommand::CancelServerSearch {
                generation,
                source: self.sources[pos].source.id.clone(),
            });
        }
    }

    fn start_local(&mut self) {
        if self.local_started {
            return;
        }
        self.local_started = true;
        let started: Vec<_> = self.active(SourceKind::Local).map(|(pos, _)| pos).collect();
        for pos in started {
            self.sources[pos].local_in_flight = true;
            self.commands.push(SearchWindowCommand::RunLocalSearch {
                generation: self.generation,
                source: self.sources[pos].source.id.clone(),
                query: self.query.clone(),
            });
        }
    }

    fn start_server(&mut self) {
        if self.server_started {
            return;
        }
        self.server_started = true;
        let started: Vec<_> = self
            .active(SourceKind::Server)
            .map(|(pos, _)| pos)
            .collect();
        for pos in started {
            self.sources[pos].in_flight_generation = Some(self.generation);
            self.commands.push(SearchWindowCommand::StartServerSearch {
                generation: self.generation,
                source: self.sources[pos].source.id.clone(),
                query: self.query.clone(),
            });
        }
    }

    fn is_start_panel(&self) -> bool {
        self.query.trim().is_empty()
    }
}
