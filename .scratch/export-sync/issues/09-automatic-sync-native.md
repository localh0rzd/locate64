# 09: Automatic sync on start-up and "Index updated" (native)

**What to build:** A sync coordinator used by the GUI host (stories 10–13): sync marked Databases with "sync automatically" at start-up when the Server is reachable, on SSE "Index updated" for those Databases, and on demand. One sync per Database at a time; progress events go to the search-window model's Source rows.

**Blocked by:** 08; external prerequisite: `.scratch/server/issues/09` (SSE) and `.scratch/search-window/issues/09` (Sources sidebar)

**Status:** done

- [x] An "Index updated" event for a marked Database triggers exactly one sync; for an unmarked one, none
- [x] Overlapping triggers coalesce into one running sync plus at most one follow-up
- [x] Progress and "last synced" reach the model as events
- [x] Searches use the previous Synced index until the swap

## Comments

- Decisions in `locate64_core::SyncCoordinator` (sans-IO) and `SyncProgress`; the disk side is the new `locate64_core::sync_stored`, which `locate64 remote sync` now uses too, so the GUI and CLI share Synced indexes. GUI glue: `locate64_gui::sync_host::SyncService` (one per Server with marked Databases), wired in `main.rs`.
- `update_host` now announces `index_updated` (`Announcement::IndexUpdated`): it starts the sync and sends the model's `IndexUpdated` (its Hits refresh), which the GUI did not send before.
- "Searches keep using the previous Synced index until the swap": the Index file is written atomically before the state; tested by opening the stored index mid-sync.
- A failed sync drops triggers that arrived during it (as the model does); the next trigger retries.
- Fallback: the GUI now searches the stored Synced index of a Server Source when the model falls back to it (`LocalSearcher::set_synced`, kept current by `SyncService` at the swap, none after withdrawn access). "Last synced" ages are re-sent every 60 s by a Slint timer.
- Follow-ups:
  - (a) the sidebar "..." "Sync now" needs a native model event and a menu item; `SyncService::request` is ready (see issue 12).
  - (b) triggers during a failing sync are dropped, so a failed start-up sync waits for the next "Index updated" or a restart.
- Done (2026-12-01): one review round. The GUI syncs marked automatic Databases at start-up and on "Index updated", coalesces triggers, sends progress and last-synced to the model, and falls back to the stored Synced index when the Server is unreachable. "Sync now" is ticket 12. Full workspace suite, fmt and clippy pass; an `sso::` test failed once under full-suite load in the implementer's runs but not in 4 later runs.
