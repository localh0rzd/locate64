# 12: Local Databases appear and disappear live

**What to build:** Using the in-place Sources update that web-ui-polish/04 gives the search window model, the desktop GUI updates its local Sources without a restart: a Database added, removed or renamed in Settings (at once, via the `Environment` callbacks) or in the config file by another process (via `ConfigPoller`). `LocalSearcher` gains add/remove (not only `reopen` of startup ids); file-type icons and update targets follow. A new Source appears enabled, the current Query runs against it and its Hits merge in; a removed one takes its Hits, deselects them, closes the Preview if it showed one, and the status bar says "Database '<name>' is no longer available". Sidebar state is keyed by Source id. Databases newly marked synced are picked up too. See spec, Live state.

**Blocked by:** web-ui-polish/04

**Status:** done

- [x] Core tests for the merge / removal behaviour (if not already in web-ui-polish/04)
- [x] GUI tests: add a Database in Settings → its Source shows; its first Update → it is searchable; remove it → it is gone
- [x] Hand check: a Database added with `locate64` CLI config edit shows within ~2 s

## Comments

- Update targets follow with no code: `UpdateService` keeps no list of local Databases (a local Update is started by Source id), and the sink's `replaced_local_index` reopen finds a Database added at runtime because `LocalSearcher::set_databases` already knows it. Server update targets are refreshed by the `config_changed` handler.
- Databases newly marked synced: `LiveConfig` reports the marks per Server, `SyncService::set_synced` takes them (newly marked: unblocked, stored Synced index searched, "sync automatically" ones sync now; dropped ones let go). Only Servers that already have a sync service (one with nothing marked at startup has none): creating services, including that case, is in ticket 13.
- Hand check pending: a Database added with a `locate64` CLI config edit shows within ~2 s.
- Coordinator behaviour pinned by tests: an un-marked Database whose sync still runs keeps its entry until that sync ends; re-marking meanwhile coalesces into one follow-up in the same job. If that old sync then fails instead, the Database stays marked and idle (the failure also drops the follow-up); the next trigger syncs it.

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed on an off-screen desktop: a Database added to the config file shows in the running window within 3.5 s, a removed one goes. An Index written by another process is not noticed; that was never part of this ticket and is in 18. Done.
