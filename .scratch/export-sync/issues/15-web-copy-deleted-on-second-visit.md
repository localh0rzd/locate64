# 15: Web: a local copy is deleted on the second visit

**What to build:** A Database searched locally in the browser survives any number of reloads. Found in the hand check of web-ui-polish/11 (2026-12-14): sync a Database, reload (still there), reload again: the copy is gone and the app says "the browser deleted its stored index", though locate64 deleted it itself.

Cause: when the Server answers "not modified", `touchState` (`web/src/lib/local/service.ts`) rewrites the saved state through `JSON.parse` / `JSON.stringify` to renew `last_synced`. `index_version` is a 64-bit number and is rounded (`3145560900900142112` becomes `3145560900900142000`). The next visit's restore finds that state and Chunks do not match and deletes the copy as damaged.

**Blocked by:** none

**Status:** done

- [x] A refresh that finds nothing new changes only `last_synced` in the saved state; every other byte of it, `index_version` above 2^53 included, stays
- [x] Every other place where the web app's JavaScript parses and passes on JSON with a 64-bit number (the result stream, the Databases list, events, the model's view and commands) is checked; what is wrong is fixed, what is harmless is listed under Comments
- [x] The test data of the sync tests uses an `index_version` above 2^53, so the tests would have caught it; a test syncs, restores, refreshes and restores again
- [x] The app does not say the browser deleted an index that locate64 found damaged and deleted
- [x] Hand check: sync, then three reloads, the copy is still there and is searched

## Comments

### Audit: 64-bit numbers parsed in the web app's JavaScript

The only one that was parsed, rounded and written back was `index_version` in the saved state (fixed). Checked and harmless:

- `host.ts` (Databases list), `server-events.ts` (`index_updated`), `admin-api.ts` (Status): pick named fields; `index_version` is never passed on.
- `search.ts` / `ndjson.ts`: the stream header's `index_versions` is ignored; result ids are strings. A Hit's `size` and `mtime` go back to the model, so a value above 2^53 (9 PB) would be rounded; nothing is saved.
- `local/service.ts`: the Chunk list and the new state cross JavaScript as text. Without an ETag `versionOf` compares a parsed list, rounded the same way on both sides.
- `model-runner.ts`, `settings-host.ts`, messages to the Worker: counters and database row ids, all small.

- 2026-12-14, orchestrator: two rounds, the first reviewed, the second read by the orchestrator and tested. Hand check passed in a browser: a copy the old build had damaged is deleted with the new message ("its stored index was damaged and locate64 deleted it"); a new copy is still there after four reloads (state.5, index_version exact) and a search of the Database finds its files.
