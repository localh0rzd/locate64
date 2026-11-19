# 10: Web Local search computes Folder size after sync

**What to build:** In the web app, after a Synced index is loaded from the OPFS Chunk store, the `locate64-wasm` worker runs the Folder size pass, so Local search in the browser shows the same Folder sizes as native, including while the Server is unreachable.

**Blocked by:** 05 (Folder size is rebuilt on every load and never stored in an Export), 07 (Folder size benchmark at 10M Entries, native and WASM); external prerequisite: web Synced index and Local search via `locate64-wasm` must exist

**Status:** ready-for-agent

- [ ] After each sync, Local search Hits for directories carry Folder size and Entry count
- [ ] Folder size works with the Server unreachable
- [ ] The pass doesn't visibly delay the first search after loading a Synced index
