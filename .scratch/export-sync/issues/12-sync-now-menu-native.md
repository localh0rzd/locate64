# 12: "Sync now" in the sidebar menu (native)

**What to build:** A native "Sync now" item in a Server Database row's "..." menu. It needs a native search-window model event (today `SyncRequested` is web-only) that the GUI host turns into `SyncService::request(database)`. Progress and "last synced" already reach the row (issue 09).

**Blocked by:** 09

**Status:** done

- [x] The row's menu offers "Sync now" for a Database marked for syncing, and not for others
- [x] Choosing it starts a sync unless one runs; a running sync is not doubled (it coalesces into one follow-up)
- [x] The row shows its progress and the new "last synced"

## Comments

Implemented 2026-12-03 (reviewed twice, second review approved).

- **Core model.** `Source::marked_for_sync()` (set by the host from the config; never effective for a guest Server, a local Source or `Platform.web`). `SourceRow` gained `can_sync_now` and `sync_line` (`sidebar-syncing`, arg `percent`, from `SyncProgressChanged`). New event `SearchWindowEvent::SyncNowRequested { source }` emits new command `SearchWindowCommand::SyncNow { source }` only for a row that offers it; the model does not suppress it while a sync runs (the host coalesces). The web's `SyncRequested` / `SyncSource` and their `local_search` gating are untouched. The web never shows `sync_line`, so no German text; `web/src/lib/types.ts` lists the two new row fields and the command.
- **Host.** `ServerSearcher::sources()` marks the Databases in `ServerDef::synced` (not for a guest Server; a Server without a token yields no Sources, as for automatic sync). `sync_host::sync_now(services, source)` -> `SyncService::request_source` -> `request(database)`; `main.rs` keeps the services in a thread-local and handles `SyncNow`.
- **UI.** The row's "..." menu has "Sync now" after Update now / Stop (clicks forward, then close, as search-window/22). A synced row of a non-Admin has a menu with only "Sync now" (`has_update_items` hides the Update items). Detail line: "syncing N%", then "synced N minutes ago".
- **Tests.** core `search_window.rs` (6), gui `server.rs` (marks, guest), `views.rs` (menu, event, detail), `sync_http.rs` (`sync_now_from_the_row...`: a burst while running = one follow-up, none for foreign Sources), `popups.rs::sync_now` (across renders).
- **Hand check** (nested Xwayland, as Admin, before review round 1): the "..." menu shows Update now, Stop and Sync now; choosing Sync now created the Synced index and the row said "synced 0 minutes ago". Not checked by hand: the "sync failed" line (added afterwards), a non-Admin's menu, an unmarked row, a burst of clicks.

**Review round 1 (2026-12-03).**
- A failed sync now shows: `SourceRow::sync_line` is `sidebar-syncing` while progress is Some, else `sidebar-sync-failed` ("sync failed") on native after `SyncFailed`, until the next sync runs or `SyncFinished`; `last_synced` stays beside it; health is untouched. It is `None` on the web (gated on `!platform.web`), so `types.ts` is true. Red seen as assertion failures before the code (`a_failed_sync_says_so_on_the_row...`, `the_web_row_has_no_sync_line...`).
- `has_update_menu` renamed `has_row_menu`. When no service serves the Source (e.g. no Synced storage dir), `SyncNow` dispatches `SyncFailed` via `sync_host::sync_now_or_failed` (tested in `sync_http.rs`; the `main.rs` dispatch itself is untested glue).
- Tests: the popup `sync_now` test now picks the second marked row and asserts its index; new popup test for a sync-only menu (first item, no update-start/stop); the web no-emit test covers `local_search` true and false; comments in `main.rs`, `host.rs`, `server.rs` and the `marked_for_sync` doc corrected.
- **Known limit** (older than this ticket): `SyncFailed` is sent just before the coordinator records the failure, so a click in between is dropped; the row still says "sync failed" and a second click works.
