# 01: Search-window model walking skeleton (type → debounce → local Hits)

**What to build:** The first slice of the search-window model in `locate64-core` (see `../spec.md`). A test builds the model over one fixture local Database, sends "Query text changed" and gets a debounce-timer request back, sends "debounce elapsed" and gets a local-search command, then feeds the result back and reads Hits in Ranked order from the view state. With an empty Query the view state is in Start-panel mode. Every search carries a generation id, and results from an older generation are dropped. The model does no I/O: it only emits host commands and consumes events. This sets the test pattern for every later issue: fixture Sources → model → events → view state + commands.

**Blocked by:** None; external prerequisite: the core Index and Query from `.scratch/local-index-core/issues/00` (fixture tree → Index → Query → Hits) must exist

**Status:** ready-for-agent

- [ ] The model has a small public API: construct with Sources and platform inputs, send events, read view state, drain host commands
- [ ] Typing emits a ~150 ms debounce request for local Sources; "debounce elapsed" emits a local-search command
- [ ] Hits come back in Ranked order (exact, prefix, substring, ties by path) as visible rows
- [ ] An empty Query puts the view state in Start-panel mode; clearing the Query returns to it
- [ ] Results tagged with a stale generation id are ignored
- [ ] User-facing text in the view state is Fluent message ids + arguments, not rendered strings
- [ ] Tests drive time only through events; no real sleeps
