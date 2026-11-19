//! The search-window model: all search-window behaviour, free of I/O and UI.
//!
//! The host feeds it [`SearchWindowEvent`]s, reads the [`ViewState`] and drains
//! [`SearchWindowCommand`]s to execute. Time only enters as events.

use crate::hit::Hit;
pub use crate::message::{Message, MessageArg};
use crate::query::{Query, QueryErrorKind};
use crate::search::{Order, compare_hits};
use std::sync::Arc;

/// Typing pause before a local search starts.
const LOCAL_DEBOUNCE_MS: u32 = 150;
/// Typing pause before a Server search starts.
const SERVER_PAUSE_MS: u32 = 400;
/// Most Hits one local search may hand to the window: a performance cap of
/// the host, not a limit of the Index. Hosts search for this many plus one,
/// to learn whether the result was capped.
pub const LOCAL_HIT_LIMIT: usize = 10_000;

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
    /// The Server's name, for grouping its Databases; `None` for local Sources.
    server: Option<String>,
    /// The Database's own name, as the sidebar shows it.
    display_name: String,
}

impl Source {
    /// The name the Source column shows: the Database name, with the Server
    /// in brackets for a Server's Database.
    fn column_name(&self) -> String {
        match &self.server {
            Some(server) => format!("{} ({server})", self.display_name),
            None => self.display_name.clone(),
        }
    }
}

/// Where a Source is searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// A local Database, searched by Local search.
    Local,
    /// A Database on a Server, searched by Server search (or by Local search of
    /// its Synced index while the Server is unreachable).
    Server,
}

impl Source {
    /// A local Database Source with the given id.
    pub fn local(id: impl Into<String>) -> Source {
        let id = SourceId::new(id);
        Source {
            kind: SourceKind::Local,
            server: None,
            display_name: id.as_str().to_string(),
            id,
        }
    }

    /// A Database on a Server, searched by Server search.
    pub fn server(
        id: impl Into<String>,
        server: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Source {
        Source {
            id: SourceId::new(id),
            kind: SourceKind::Server,
            server: Some(server.into()),
            display_name: display_name.into(),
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
    /// A Server search failed: the Source could not be reached.
    ServerSearchFailed {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Server Source.
        source: SourceId,
    },
    /// A Source's reachability was learned outside a search. The host probes
    /// unreachable Sources; going from `Unreachable` to `Reachable` re-runs the
    /// search for that Source.
    SourceHealthChanged {
        /// The Source.
        source: SourceId,
        /// Its health.
        health: SourceHealth,
    },
    /// The sidebar was collapsed or expanded (Ctrl+B).
    SidebarToggled,
    /// How long ago a Source's Synced index was last synced; `None` if it has none.
    LastSyncedChanged {
        /// The Source.
        source: SourceId,
        /// Age in seconds.
        age_secs: Option<u64>,
    },
    /// An Update of a Source's Database made progress; `None` when it is not updating.
    UpdateProgressChanged {
        /// The Source.
        source: SourceId,
        /// Progress, 0 to 100.
        percent: Option<u8>,
    },
    /// "Index updated" arrived for a Source's Database: refresh its Hits.
    IndexUpdated {
        /// The Source.
        source: SourceId,
    },
    /// A local search finished.
    LocalHitsReceived {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The Source that was searched.
        source: SourceId,
        /// Its Hits, in any order, at most [`LOCAL_HIT_LIMIT`].
        hits: Vec<Hit>,
        /// Whether more than [`LOCAL_HIT_LIMIT`] Hits matched and the rest were dropped.
        capped: bool,
    },
    /// How long a Source's search took, as measured by the host.
    SearchTimed {
        /// Search counter of the request that started the search (not an Index version).
        generation: u64,
        /// The searched Source.
        source: SourceId,
        /// Milliseconds the Source's search itself took, from the host starting
        /// it to its last answer. Excludes the typing debounce and Server pause.
        elapsed_ms: u64,
    },
}

/// A side effect the host should perform.
// RunLocalSearch carries the parsed Query; commands are short-lived.
#[allow(clippy::large_enum_variant)]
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
        /// The same Query, parsed once by the model.
        parsed: Query,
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
    /// The Source's readable name for the Source column, e.g. `media (srv.test)`.
    pub source_name: Arc<str>,
}

/// Whether a Source can be reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceHealth {
    /// The Source answers.
    Reachable,
    /// The Source failed to answer.
    Unreachable,
}

/// One sidebar row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRow {
    /// The Source.
    pub source: SourceId,
    /// Whether it is a local Database or a Server's.
    pub kind: SourceKind,
    /// Whether its Hits are included.
    pub checked: bool,
    /// Whether it can be reached.
    pub health: SourceHealth,
    /// "Last synced" (`age`, `age_unit`), if it has a Synced index.
    pub last_synced: Option<Message>,
    /// The Server's name, for grouping; `None` for local Sources.
    pub server: Option<String>,
    /// The Database's name as the sidebar shows it.
    pub display_name: String,
    /// Update progress, 0 to 100, while its Database is updating.
    pub update_progress: Option<u8>,
}

/// The Sources sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sidebar {
    /// Whether the sidebar is collapsed.
    pub collapsed: bool,
    /// One row per Source, in the order the Sources were given.
    pub rows: Vec<SourceRow>,
    /// The same rows grouped for display: local Databases first, then one
    /// group per Server in the order its first Source was given.
    pub groups: Vec<SidebarGroup>,
}

/// A group of sidebar rows under one heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarGroup {
    /// The Server's name; `None` for the local Databases.
    pub server: Option<String>,
    /// The group's rows.
    pub rows: Vec<SourceRow>,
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
    /// The Sources sidebar.
    pub sidebar: Sidebar,
    /// Source-health warnings for the status bar, mirrored by the sidebar rows.
    pub warning: Option<Message>,
    /// Search time of the current search: the slowest Source's own search,
    /// excluding the typing debounce and Server pause. Once reported.
    pub elapsed_ms: Option<u64>,
    /// `true` once the current search has answered and its result is not
    /// capped; `false` while pending, in the Start panel, or when capped.
    pub complete: bool,
    /// Inline parse error of the typed Query; the previous Hits stay shown.
    pub query_error: Option<Message>,
    /// A message shown in place of the list: no Databases, no Source selected
    /// or no Hits.
    pub notice: Option<Message>,
}

/// One Source with everything the window holds for it.
struct SourceState {
    source: Source,
    checked: bool,
    /// Name for the Source column.
    column_name: Arc<str>,
    /// Hits received for the current search.
    hits: Vec<Hit>,
    /// Hits the Server reports in all; only meaningful for Server Sources.
    total: u64,
    /// The Server capped the current result.
    capped: bool,
    /// (search generation, milliseconds) of this Source's last reported search.
    elapsed: Option<(u64, u64)>,
    /// Generation of a Server search started and not yet finished.
    in_flight_generation: Option<u64>,
    /// A local search was started for the current Query and has not answered.
    local_in_flight: bool,
    health: SourceHealth,
    last_synced_age_secs: Option<u64>,
    update_progress: Option<u8>,
    /// "Index updated" arrived while a search of this Source was running.
    refresh_pending: bool,
}

impl SourceState {
    fn clear_result(&mut self) {
        self.hits.clear();
        self.total = 0;
        self.capped = false;
    }

    fn is_searching(&self) -> bool {
        self.in_flight_generation.is_some() || self.local_in_flight
    }

    /// Whether searches go to its Synced index because the Server is down.
    fn falls_back_to_synced(&self) -> bool {
        self.health == SourceHealth::Unreachable && self.last_synced_age_secs.is_some()
    }
}

/// The inline error for a Query that does not parse: a message id per kind,
/// with the position counted in characters.
fn query_error_message(text: &str, error: &crate::query::QueryError) -> Message {
    let mut cut = error.position.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let position = text[..cut].chars().count() as u64;
    let detail = || ("detail", MessageArg::Text(error.message.clone()));
    let (id, with_detail) = match error.kind {
        QueryErrorKind::UnclosedParen => ("query-error-unclosed-paren", false),
        QueryErrorKind::EmptyParens => ("query-error-empty-parens", false),
        QueryErrorKind::UnterminatedQuote => ("query-error-unterminated-quote", false),
        QueryErrorKind::InvalidSize => ("query-error-invalid-size", true),
        QueryErrorKind::InvalidDate => ("query-error-invalid-date", true),
        QueryErrorKind::InvalidRegex => ("query-error-invalid-regex", true),
        QueryErrorKind::Other => ("query-error", true),
    };
    let mut args = vec![("position", MessageArg::Number(position))];
    if with_detail {
        args.push(detail());
    }
    Message { id, args }
}

/// Splits an age into a whole number and a unit, for Fluent.
fn age_args(secs: u64) -> [(&'static str, MessageArg); 2] {
    let (age, unit) = match secs {
        0..3600 => (secs / 60, "minutes"),
        3600..86_400 => (secs / 3600, "hours"),
        _ => (secs / 86_400, "days"),
    };
    [
        ("age", MessageArg::Number(age)),
        ("age_unit", MessageArg::Text(unit.into())),
    ]
}

/// The search-window model.
pub struct SearchWindow {
    sources: Vec<SourceState>,
    /// The last Query that parsed: what searches run.
    query: String,
    /// `query`, parsed.
    parsed: Query,
    /// The text as typed, possibly malformed.
    typed: String,
    /// Parse error of `typed`, if any.
    query_error: Option<Message>,
    /// Per-search counter, bumped on every Query edit.
    generation: u64,
    /// Search counter the held Hits belong to.
    hits_generation: Option<u64>,
    commands: Vec<SearchWindowCommand>,
    local_started: bool,
    server_started: bool,
    sidebar_collapsed: bool,
    /// A Server-search pause timer is scheduled for the current Query.
    server_pause_scheduled: bool,
}

impl SearchWindow {
    /// A window over the given Sources, showing the Start panel.
    pub fn new(sources: Vec<Source>, _platform: Platform) -> SearchWindow {
        SearchWindow {
            sources: sources
                .into_iter()
                .map(|source| SourceState {
                    column_name: source.column_name().into(),
                    source,
                    checked: true,
                    hits: Vec::new(),
                    total: 0,
                    capped: false,
                    elapsed: None,
                    in_flight_generation: None,
                    local_in_flight: false,
                    health: SourceHealth::Reachable,
                    last_synced_age_secs: None,
                    update_progress: None,
                    refresh_pending: false,
                })
                .collect(),
            query: String::new(),
            parsed: Query::parse("").expect("the empty Query parses"),
            typed: String::new(),
            query_error: None,
            generation: 0,
            hits_generation: None,
            commands: Vec::new(),
            local_started: false,
            server_started: false,
            sidebar_collapsed: false,
            server_pause_scheduled: false,
        }
    }

    /// Feeds one event to the model.
    pub fn send(&mut self, event: SearchWindowEvent) {
        match event {
            SearchWindowEvent::QueryChanged(text) => {
                self.query_error = None;
                let parsed = if text.trim().is_empty() {
                    Query::parse("")
                } else {
                    Query::parse(&text)
                };
                let parsed = match parsed {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        // Keep the previous search, its Hits and its timers.
                        self.query_error = Some(query_error_message(&text, &error));
                        self.typed = text;
                        return;
                    }
                };
                self.parsed = parsed;
                self.generation += 1;
                self.local_started = false;
                self.server_started = false;
                self.server_pause_scheduled = false;
                self.typed = text.clone();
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
                        self.schedule_server_pause();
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
                state.health = SourceHealth::Reachable;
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
                    self.finish_in_flight(pos, generation);
                    self.rerun_if_refresh_pending(pos);
                }
            }
            SearchWindowEvent::SourceToggled { source, checked } => {
                if let Some(pos) = self.position_of(&source) {
                    let was_checked = self.sources[pos].checked;
                    self.sources[pos].checked = checked;
                    if !checked {
                        self.cancel_in_flight(pos);
                        self.sources[pos].local_in_flight = false;
                        self.sources[pos].clear_result();
                        self.sources[pos].refresh_pending = false;
                    } else if !was_checked {
                        self.search_source_if_started(pos);
                        let is_server = self.sources[pos].source.kind == SourceKind::Server;
                        if is_server && !self.is_start_panel() && !self.server_started {
                            self.schedule_server_pause();
                        }
                    }
                }
            }
            SearchWindowEvent::ServerSearchFailed { generation, source } => {
                if let Some(pos) = self.accept_result(generation, &source) {
                    self.finish_in_flight(pos, generation);
                    let state = &mut self.sources[pos];
                    state.refresh_pending = false;
                    state.health = SourceHealth::Unreachable;
                    if state.falls_back_to_synced() {
                        state.clear_result();
                        self.run_local(pos);
                    }
                }
            }
            SearchWindowEvent::SourceHealthChanged { source, health } => {
                if let Some(pos) = self.position_of(&source) {
                    let was = std::mem::replace(&mut self.sources[pos].health, health);
                    if was == SourceHealth::Unreachable
                        && health == SourceHealth::Reachable
                        && self.sources[pos].checked
                    {
                        if self.sources[pos].is_searching() {
                            self.sources[pos].refresh_pending = true;
                        } else {
                            self.search_source_if_started(pos);
                        }
                    }
                }
            }
            SearchWindowEvent::SidebarToggled => self.sidebar_collapsed = !self.sidebar_collapsed,
            SearchWindowEvent::LastSyncedChanged { source, age_secs } => {
                if let Some(pos) = self.position_of(&source) {
                    self.sources[pos].last_synced_age_secs = age_secs;
                }
            }
            SearchWindowEvent::UpdateProgressChanged { source, percent } => {
                if let Some(pos) = self.position_of(&source) {
                    self.sources[pos].update_progress = percent.map(|p| p.min(100));
                }
            }
            SearchWindowEvent::IndexUpdated { source } => {
                if let Some(pos) = self.position_of(&source)
                    && self.sources[pos].checked
                {
                    if self.sources[pos].is_searching() {
                        self.sources[pos].refresh_pending = true;
                    } else {
                        self.search_source_if_started(pos);
                    }
                }
            }
            SearchWindowEvent::LocalHitsReceived {
                generation,
                source,
                hits,
                capped,
            } => {
                if let Some(pos) = self.accept_result(generation, &source) {
                    let state = &mut self.sources[pos];
                    state.total = hits.len() as u64;
                    state.hits = hits;
                    state.capped = capped;
                    state.local_in_flight = false;
                    self.rerun_if_refresh_pending(pos);
                }
            }
            SearchWindowEvent::SearchTimed {
                generation,
                source,
                elapsed_ms,
            } => {
                // Not an answer: it must not discard the previous Hits.
                if self.is_current(generation)
                    && let Some(pos) = self.position_of(&source)
                {
                    self.sources[pos].elapsed = Some((generation, elapsed_ms));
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
                            source_name: state.column_name.clone(),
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
        // The largest cap among capped Sources: the local limit, or the Server's total.
        let cap = checked()
            .filter(|s| s.capped)
            .map(|s| match s.source.kind {
                SourceKind::Local => LOCAL_HIT_LIMIT as u64,
                SourceKind::Server => s.total,
            })
            .max();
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
                args: vec![match cap {
                    Some(cap) => ("cap", MessageArg::Number(cap)),
                    None => ("count", MessageArg::Number(count)),
                }],
            });
        let rows_empty = rows.is_empty();
        ViewState {
            query: self.typed.clone(),
            mode: if start {
                Mode::StartPanel
            } else {
                Mode::Results
            },
            show_source_column: checked().count() > 1,
            rows: rows.into_iter().map(|(_, r)| r).collect(),
            notice: self.notice(start, rows_empty, status.is_some()),
            complete: status.is_some() && !capped,
            elapsed_ms: if status.is_some() {
                checked()
                    .filter_map(|s| s.elapsed.filter(|(g, _)| *g == self.generation))
                    .map(|(_, ms)| ms)
                    .max()
            } else {
                None
            },
            query_error: self.query_error.clone(),
            status,
            warning: self.warning(),
            sidebar: self.sidebar(),
        }
    }

    /// The message that replaces the list, if any.
    fn notice(&self, start: bool, no_rows: bool, answered: bool) -> Option<Message> {
        if start {
            return None;
        }
        if self.sources.is_empty() {
            return Some(Message::plain("notice-no-databases"));
        }
        let names: Vec<&SourceState> = self.sources.iter().filter(|s| s.checked).collect();
        if names.is_empty() {
            return Some(Message::plain("notice-no-source-selected"));
        }
        // Sources that failed to answer are left out; one served from its
        // Synced index did answer.
        let answered_names: Vec<String> = names
            .iter()
            .filter(|s| s.health == SourceHealth::Reachable || s.last_synced_age_secs.is_some())
            .map(|s| s.column_name.to_string())
            .collect();
        (no_rows && answered).then(|| Message {
            id: "notice-no-hits",
            args: vec![("sources", MessageArg::List(answered_names))],
        })
    }

    fn sidebar(&self) -> Sidebar {
        let rows: Vec<SourceRow> = self
            .sources
            .iter()
            .map(|s| SourceRow {
                source: s.source.id.clone(),
                kind: s.source.kind,
                checked: s.checked,
                health: s.health,
                last_synced: s.last_synced_age_secs.map(|secs| Message {
                    id: "sidebar-last-synced",
                    args: age_args(secs).into(),
                }),
                server: s.source.server.clone(),
                display_name: s.source.display_name.clone(),
                update_progress: s.update_progress,
            })
            .collect();
        let mut groups: Vec<SidebarGroup> = vec![SidebarGroup {
            server: None,
            rows: Vec::new(),
        }];
        for row in &rows {
            let at = match groups.iter().position(|g| g.server == row.server) {
                Some(at) => at,
                None => {
                    groups.push(SidebarGroup {
                        server: row.server.clone(),
                        rows: Vec::new(),
                    });
                    groups.len() - 1
                }
            };
            groups[at].rows.push(row.clone());
        }
        if groups[0].rows.is_empty() {
            groups.remove(0);
        }
        Sidebar {
            collapsed: self.sidebar_collapsed,
            rows,
            groups,
        }
    }

    /// The warning for the checked Sources that are unreachable, if any.
    fn warning(&self) -> Option<Message> {
        let down: Vec<&SourceState> = self
            .sources
            .iter()
            .filter(|s| s.checked && s.health == SourceHealth::Unreachable)
            .collect();
        if down.is_empty() {
            return None;
        }
        let mut args = vec![("count", MessageArg::Number(down.len() as u64))];
        let ages: Option<Vec<u64>> = down.iter().map(|s| s.last_synced_age_secs).collect();
        Some(match ages.and_then(|ages| ages.into_iter().max()) {
            Some(age) => {
                args.extend(age_args(age));
                Message {
                    id: "warning-sources-unreachable-synced",
                    args,
                }
            }
            None => Message {
                id: "warning-sources-unreachable",
                args,
            },
        })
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
            self.run_local(pos);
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
            self.run_server(pos);
        }
    }

    fn run_local(&mut self, pos: usize) {
        self.sources[pos].local_in_flight = true;
        self.commands.push(SearchWindowCommand::RunLocalSearch {
            generation: self.generation,
            source: self.sources[pos].source.id.clone(),
            query: self.query.clone(),
            parsed: self.parsed.clone(),
        });
    }

    fn run_server(&mut self, pos: usize) {
        if self.sources[pos].falls_back_to_synced() {
            // Fall back to the Synced index while the Server stays unreachable.
            return self.run_local(pos);
        }
        self.sources[pos].in_flight_generation = Some(self.generation);
        self.commands.push(SearchWindowCommand::StartServerSearch {
            generation: self.generation,
            source: self.sources[pos].source.id.clone(),
            query: self.query.clone(),
        });
    }

    /// Searches one checked Source for the current Query, if searches of its
    /// kind have already started (otherwise the pending timer covers it) and
    /// it is not already being searched.
    fn search_source_if_started(&mut self, pos: usize) {
        if self.is_start_panel() {
            return;
        }
        let state = &self.sources[pos];
        if state.is_searching() {
            return;
        }
        match state.source.kind {
            SourceKind::Local if self.local_started => self.run_local(pos),
            SourceKind::Server if self.server_started => self.run_server(pos),
            _ => {}
        }
    }

    fn schedule_server_pause(&mut self) {
        if !self.server_pause_scheduled {
            self.server_pause_scheduled = true;
            self.commands
                .push(SearchWindowCommand::ScheduleServerPause {
                    generation: self.generation,
                    delay_ms: SERVER_PAUSE_MS,
                });
        }
    }

    /// Marks the Server search of `generation` as no longer running.
    fn finish_in_flight(&mut self, pos: usize, generation: u64) {
        let state = &mut self.sources[pos];
        if state.in_flight_generation == Some(generation) {
            state.in_flight_generation = None;
        }
    }

    fn rerun_if_refresh_pending(&mut self, pos: usize) {
        if std::mem::take(&mut self.sources[pos].refresh_pending) {
            self.search_source_if_started(pos);
        }
    }

    fn is_start_panel(&self) -> bool {
        self.query.trim().is_empty()
    }
}
