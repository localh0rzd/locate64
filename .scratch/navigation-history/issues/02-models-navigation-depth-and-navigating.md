# 02: Models: navigation depth and navigating to an entry

**What to build:** In the search-window model (`crates/locate64-core/src/search_window.rs`), the wasm boundary and `web/src/lib/types.ts`:
- View field `navigation_depth: u32`: 0 on the Start panel, +1 with a Query, +1 with the Viewer open, +1 with a phone sheet open. Editing a non-empty Query, focusing, Sources and view settings do not change it.
- Event `WindowStateNavigated { state: String }` for a window that is already open (a Back or Forward):
  - the view settings in `state` are ignored; no `PersistViewSettings`;
  - same Query and same checked Sources as shown: no search; only the focused Hit, the Viewer and the sheet change to match;
  - otherwise the Sources are set and the Query runs as `WindowStateRestored` runs it (no History entry; the Hit is awaited and settled the same way, through the awaited Hit);
  - an empty Query returns to the Start panel; the Viewer and sheet close when the entry has none.
- Share the parsing and Source/Query/Hit steps with `restore_window_state` rather than copying them.

See spec stories 1–9 and "Navigation depth", "Navigating to an entry".

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Model: `navigation_depth` for Start panel, Query, Viewer, sheet and combinations; unchanged by Query edits, focus, Sources and view settings
- [ ] Model: navigating with the same Query and Sources runs no search, keeps the Hits and closes/opens the Viewer and sheet
- [ ] Model: navigating to another Query runs it without a History entry and settles the Hit; to an empty Query shows the Start panel
- [ ] Model: navigating never changes view settings or emits `PersistViewSettings`
- [ ] wasm boundary test for the event and field

## Comments
