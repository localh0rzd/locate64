# 10: Web: sync engine and OPFS Chunk store in a Web Worker

**What to build:** `locate64-wasm` exposes the sync engine, an OPFS Chunk store (synchronous access handles inside the Worker) and search over Synced indexes (stories 28–36). The Worker executes the search-window model's sync and local-search commands. Storage is keyed by Server origin and User id; sign-out deletes that User's data; `navigator.storage.persist()` is requested and refusal or eviction becomes a Source-health warning. Re-enabling reports how much is already stored. Automatic re-sync on "Index updated" is skipped on metered connections in favour of a "sync available" hint.

**Blocked by:** 06; external prerequisite: `.scratch/local-index-core/issues/12` (wasm build) and `.scratch/search-window/issues/15`

**Status:** ready-for-agent

- [ ] A browser smoke test syncs a fixture Database into OPFS and runs a Query in the Worker
- [ ] Turning "search locally" off deletes its Chunks; sign-out deletes all of that User's data
- [ ] A metered connection never starts a sync automatically; a manual start works after the warning
- [ ] Storage refusal or eviction produces a Source-health warning
