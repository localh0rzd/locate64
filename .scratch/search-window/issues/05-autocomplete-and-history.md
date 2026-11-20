# 05: Modifier autocomplete and History

**What to build:** While typing, the view state offers modifier autocomplete suggestions. ↓ or Ctrl+H in an empty Query field opens recent History. A Query is appended to History (as a host command) only when it was actually used (Enter, opening a Hit, or a pause that produced results), not for every typed prefix. Choosing a History item runs it.

**Blocked by:** 01

**Status:** done

- [x] Typing a partial modifier (e.g. `si`) suggests `size:`; accepting inserts it
- [x] ↓ / Ctrl+H on an empty field shows recent History
- [x] Half-typed prefixes are not added to History; used Queries are
- [x] Selecting a History item sets the Query and runs the search

## Comments

**Implementation:** core model only (`crates/locate64-core/src/search_window.rs`, tests in `tests/search_window_history.rs`); GUI work is described in the Pass 4 note of search-window/16. New events `SuggestionAccepted`, `HistoryLoaded`, `HistoryRequested`, `HistoryDismissed`, `HistoryItemChosen`; new command `AppendHistory { query }`; view state `suggestions` and `history`. Decisions where the spec is silent: History holds at most `HISTORY_LIMIT` = 100 Queries, deduped by exact text (a reused Query moves to the front, and no command is emitted if it is already the front); the host persists it in a local file (suggested layout in the 16 note). A Query is recorded at most once per search. "A pause that produced results": when the current search first returns Hits the model emits `ScheduleHistoryPause { generation, delay_ms: 2000 }`; the host answers `HistoryPauseElapsed { generation }`, and the Query is recorded only if that search is still current, the typed text is the searched Query without a parse error, and the result still has Hits. So half-typed prefixes are not recorded. Enter, clicking a Hit, Open / Open folder / Open with and choosing a History item record at once. History stays closed while empty. Suggestions complete only the word ending at the cursor, only when it has no `:` yet and is a prefix of a modifier name (any case), not inside an open `"` quote; a leading `-` is skipped.

