# 20: Web app "Search locally": OPFS sync and Local search in the browser

**What to build:** The local-search half of the web search window, split out of 17 on 2026-11-30 so that the first web release (the Server + web app MVP in `.scratch/roadmap.md`) searches the Server only. The web host turns on `Platform.local_search`, and from then on runs everything 17 left out: each web Source row's `search_locally` toggle and `sync_progress`, the confirmation (Export size, stored bytes, metered warning, lookup failure), and the commands `LookUpExportSize` (answer `ExportSizeReceived { export_bytes, stored_bytes }` / `ExportSizeFailed` from the Server's Databases list), `SyncSource { trigger }` (OPFS sync in the Web Worker from export-sync/10; report `SyncProgressChanged`, then `SyncFinished` or `SyncFailed`, and `LastSyncedChanged`), `CancelSync`, `DiscardSyncedIndex`, Local search over Synced indexes, and `SearchLocallyRestored { source, age_secs }` at startup. The events forwarded are `SearchLocallyToggled`, `SearchLocallyConfirmed/Declined` and `SyncRequested`.

**Blocked by:** 17. External prerequisites: `.scratch/export-sync/issues/10` (web sync engine and OPFS Chunk store). Check the wasm search cost in `docs/benchmarks.md` first: local-index-core/12 closed at ≈1.0–1.8 s per search at 10M Entries against a 100–300 ms target, before the follow-ups in 13 and 15.

**Status:** ready-for-agent

- [ ] With `Platform.local_search` on, each web Source row shows the toggle and sync progress, and the confirmation shows Export size, stored bytes and the metered warning
- [ ] Turning a Source on syncs it into OPFS, and Hits for that Source then come from Local search; turning it off discards the Synced index
- [ ] A reload restores the Sources that were searched locally and their age
- [ ] No sync is started automatically on a metered connection

## Comments

- 2026-11-30, from search-window/17 pass A: the wasm model (`locate64-wasm`) carries `RunLocalSearch` without its parsed `Query`, and `Model::new` rejects Sources without `server` (local Databases are native-only; `local_search` on the web only unlocks Synced indexes of Server Databases). Synced-index search on the web must run inside wasm (the search engine over the OPFS Chunks, called from the wasm side), not as a JS-executed `RunLocalSearch` command. Turning `local_search` on also means revisiting how `locate64-wasm` answers that command.
