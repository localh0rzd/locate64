# 12: Local Databases appear and disappear live

**What to build:** Using the in-place Sources update that web-ui-polish/04 gives the search window model, the desktop GUI updates its local Sources without a restart: a Database added, removed or renamed in Settings (at once, via the `Environment` callbacks) or in the config file by another process (via `ConfigPoller`). `LocalSearcher` gains add/remove (not only `reopen` of startup ids); file-type icons and update targets follow. A new Source appears enabled, the current Query runs against it and its Hits merge in; a removed one takes its Hits, deselects them, closes the Preview if it showed one, and the status bar says "Database '<name>' is no longer available". Sidebar state is keyed by Source id. Databases newly marked synced are picked up too. See spec, Live state.

**Blocked by:** web-ui-polish/04

**Status:** ready-for-agent

- [ ] Core tests for the merge / removal behaviour (if not already in web-ui-polish/04)
- [ ] GUI tests: add a Database in Settings → its Source shows; its first Update → it is searchable; remove it → it is gone
- [ ] Hand check: a Database added with `locate64` CLI config edit shows within ~2 s
