# 08: Scheduler, manual Updates and Update history

**What to build:** The Update runner (stories 42–48). Per-Database schedules (cron-like or interval) run core Updates; the Admin can trigger one now. At most one Update per Database runs at a time (a trigger during one is reported, not queued twice), with a global concurrency limit. Each Update's result (time, Entries, errors, duration) is recorded and readable. Searches keep using the previous Index version until the new one is swapped in; a missing Root fails that Update and keeps the previous version. Schedules are driven by the injectable clock in tests.

**Blocked by:** 05

**Status:** done

- [x] A schedule fires an Update at the expected (clock-driven) time
- [x] Manual trigger works for the Admin and is forbidden for others
- [x] Triggering during a running Update reports "already running"
- [x] The global concurrency limit is respected across Databases
- [x] Update history shows time, Entries, errors and duration
- [x] Searches during an Update return the old Index version's Hits; afterwards, the new
- [x] A missing Root fails the Update and the previous Index version keeps serving

## Comments

- From server/02: seeding schedules (story 3) belongs here; extend the seed reconcile and its `LOCATE64_*` variables to cover them.
- From server/05: `GET /api/v1/databases` derives `update_state` (`idle`/`never_updated`/`unreadable`) and `last_updated` (Index file mtime) from the Index file as a stopgap. Switch both to Update history here and add `running`/`failed` states (additive under v1). The `transform` shown is the definition's, which can differ from the one the current Index was built with after a PUT; consider reporting the built-with Transform. Schedules are stored per Database (only `every <n>m|h|d` accepted) but nothing consumes them yet.
- From server/05: paged results (ResultStore) aren't invalidated when a Database is deleted or its Index version changes; non-Admins lose them via the visibility re-check, but the Admin keeps reading pages until TTL. Index-version invalidation belongs here.
- From server/05: Roots are addressed by position (`roots/{index}`), so two concurrent Admin edits can hit the wrong Root; `change_roots` runs several `Config::parse` probes under the global store mutex. Both acceptable for now; revisit if multi-Admin editing matters.
- From server/05: schedules accept only `every <n>m|h|d` (n capped); story 42 asks for "cron-like or interval", so add cron parsing here. Also `api.rs` has grown large (auth, users, search, Database admin); consider moving Database/Remap handlers into their own module when adding Update endpoints.
- Done: cron schedules are UTC-only (5-field) alongside `every <n>m|h|d`; the Databases list still reports the definition's Transform, not the built-with one (left as is); seeding with no `schedule` leaves the stored one alone rather than clearing it. A running Update is recorded only when it finishes, so a crash mid-run leaves no history row.
