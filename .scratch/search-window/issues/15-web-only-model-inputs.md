# 15: Web-only behaviour: search locally, metered connections, header

**What to build:** For the web platform input, the model exposes a header (Server name, User menu with API tokens, account Saved searches, sign out, and a language picker) and a per-Database "search locally" toggle. Turning it on first shows the Export size and asks for confirmation before emitting a sync command. With a metered-connection input, sync is never started automatically. Once a Database is synced, it switches to as-you-type local search like native.

**Blocked by:** 09

**Status:** done

- [x] "Search locally" shows Export size and only emits a sync command after confirmation
- [x] A metered connection never produces an automatic sync command
- [x] After sync, that Database uses the ~150 ms local debounce path
- [x] Header items are present for web and absent for native (where they live in each Server's ⋯ menu)

## Comments

Done in `search_window/web.rs` (tests in `tests/search_window_web.rs`, 58 tests). `Platform` gains `metered_connection`, `server_name` and `language: Language { En, De }` (parse codes with `Language::from_code` at the host boundary). Web: `ViewState.header` (Server name, User menu `UserMenuItem::ALL`, language choices); native: each Server `SidebarGroup.user_menu`. "Search locally": `SearchLocallyToggled` → `LookUpExportSize` (answered from the Server's Databases list) → confirmation (`export_bytes`, `stored_bytes`, `metered`, `lookup_failed`; toggling on again retries a failed lookup) → `SearchLocallyConfirmed` emits `SyncSource { trigger: Manual }`; `Declined` changes nothing. Toggle off emits `CancelSync` (if running) and `DiscardSyncedIndex`. Sync lifecycle: `SyncRequested`, `SyncProgressChanged`, `SyncFinished` (only event that ends a sync), `SyncFailed`; `LastSyncedChanged` is age only and ignored while the toggle is off. `SearchLocallyRestored { source, age_secs }` restores at startup without an ordering rule. Automatic syncs after "Index updated" never start on a metered connection; `MeteredConnectionChanged(bool)` updates the flag (becoming unmetered does not start syncs). A synced Database uses the 150 ms local path. Local and Server answers are now accepted only while the model has that search in flight (several existing tests gained their start events).
