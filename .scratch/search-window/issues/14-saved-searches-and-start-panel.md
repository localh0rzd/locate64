# 14: Saved searches and Start panel contents

**What to build:** ☆ / Ctrl+S saves the current Query with its view settings as a Saved search, locally or in the User's Server account (host commands). Saved searches appear below the Sources in the sidebar. Running one restores its Query, chips, sort, view and Preview state, and its view settings are keyed per Saved search. The Start panel shows recent History, Saved searches, a syntax cheat sheet and Source status; clicking an item runs it.

**Blocked by:** 05, 09, 13

**Status:** done

- [x] Saving emits a save command with Query and view settings, to local or account storage
- [x] Saved searches are listed in the sidebar
- [x] Running a Saved search restores Query, chips, sort, view and Preview state
- [x] Start panel lists History, Saved searches, cheat sheet and Source status; items are runnable

## Comments

Done in core: types and store/rollback logic in `search_window/saved.rs` (re-exported from `search_window`), tests in `tests/search_window_saved.rs` (42).

- Types: `SavedSearchStore` (`Local` | `Account { server }`), `SavedSearch { name, store, query, settings: ViewSettings, id: Option<i64> }`, `SavedSearchKey`, `CheatSheetEntry` (`cheat-*` message ids), `StartPanel { history, saved_searches, cheat_sheet, sources }`, `START_PANEL_HISTORY` (10), `MAX_SAVED_SEARCH_NAME_CHARS` (200, as the Server's `checked_name`).
- Events: `SaveSearchRequested { name, store }` (☆ dialog chooses store and name; Ctrl+S saves locally under the Query text), `SavedSearchesLoaded { store, searches }`, `SavedSearchChosen(key)`, `SaveSearchStored { key, id }`, `SaveSearchFailed { key }`. Command: `SaveSearch { search }` = create when `id` is `None`, update when `Some` (Server: `POST` / `PUT /api/v1/saved-searches[/{id}]`; local: upsert by name). Hosts must answer every `SaveSearch` with Stored or Failed; at most one is unanswered per Saved search, later changes are held and sent as one update after the answer.
- View state: `sidebar.saved_searches` (local first, then accounts), `active_saved_search`, `save_targets` (Local plus each Server with a reachable Source), `start_panel` (exactly in Start-panel mode), `saved_search_notice` (`saved-search-save-failed`, `saved-search-skipped` arg `count`, `saved-search-unavailable`).
- Identity: account entries by Server id once known (names are not unique on the Server), otherwise store + name.
- Running a Saved search applies its settings, sets the Query and runs it (recorded in History). While it is in use, view-setting changes update it (`SaveSearch`) and the Database's settings are parked; a Database load answer arriving meanwhile is merged and parked (search-window/13 rules). Leaving it (Query edited, reload without it, failed create) restores the Database's settings without persisting. A scope change ends it and the new Database's load applies its own settings.
- Saves are optimistic; a failure rolls back to the last confirmed version (a reload refreshes that version). Entries with a blank or unparsable Query are skipped on load.

Not done: delete/rename of Saved searches (not in the ticket), runnable cheat-sheet examples (spec #45 does not require it), Fluent catalog entries (no catalogs yet). Host storage and rendering are search-window/16 (GUI) and /17 (web).
