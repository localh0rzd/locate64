# 06: HTTP sync client end to end, including Rule-set changes

**What to build:** HTTP implementations of the Chunk-list source and Chunk fetcher (shared by native clients; the wasm build reuses the same logic with `fetch`), and the end-to-end path against the in-process Server (stories 42–43). Access withdrawn (403/404 on the Chunk list) deletes the Synced index; a narrowed Rule set replaces it and drops unreferenced Chunks.

**Blocked by:** 04, 05

**Status:** done

- [x] Synced index Hits equal Server search Hits for the same User, Query and Index version
- [x] After an Update, a re-sync fetches only changed Chunks (counted via HTTP requests); unchanged gets a 304
- [x] Narrowing a User's rules then syncing removes the hidden Entries and their Chunks from the client store
- [x] Withdrawing access deletes the Synced index on the next sync attempt
- [x] A stopped Server leaves the Synced index searchable with its "last synced"

## Comments

- A Chunk 404 during a sync means the Server's Chunk list moved on or the Rule set changed (the Server answers 404 for a Chunk the caller's current Rule set cannot see, and after a restart before the list is rebuilt). Treat it as `VersionGone`: re-request the Chunk list without `If-None-Match` and continue; only a 404 on the Chunk list itself (`/export`) is `AccessWithdrawn`.
- Built. Seam: `locate64-core/src/chunk_http.rs` holds the pure, wasm-safe mapping (`export_path`, `chunk_path`, `read_list_reply`, `read_chunk_reply`, both by value) and `HttpExport<T: HttpGet>`, which implements `ChunkListSource` + `ChunkFetcher` over a blocking `HttpGet` transport (path + `If-None-Match` in, status/ETag/body out). `HttpGet` and `HttpExport` live in core (ADR-0001, shared with wasm); each client adapts its own transport, and ticket 10 follows the same pattern with `fetch`. The GUI adapter is `locate64_gui::sync_http::TransportGet` over the GUI's `Arc<dyn Transport>` (`BytesResponse` gained `etag`, `Request` a `max_body`; lists up to 64 MiB, Chunks 1 MiB). Ticket 08 adapts the CLI's `server_client::Client`, because pinning to the Server identity is exactly what sync needs.
- Status mapping: on `/export` 200 list, 304 not modified, 403/404 `AccessWithdrawn`, anything else `Network` (401 included). On a Chunk 200 bytes, 403 and 404 `VersionGone` (the list request decides whether access ended), anything else `Network`. `HttpExport` keeps the last list with its ETag (a 304 returns it) and forgets it after a Chunk 403/404, so the next list request is unconditional.
- `sync()` re-requests the Chunk list on `VersionGone` (at most 2 retries, then the error) and calls the new `SyncState::withdraw()` only on `AccessWithdrawn` from the Chunk list request. A network failure or a refused Chunk keeps the index and its `last_synced`.
- End-to-end tests: `crates/locate64-gui/tests/sync_http.rs` (existing GUI test binary, in-process Server; `sign_in_token` is in `tests/support.rs`). Hits are compared as ordered lists in Ranked and size-descending order. Requests are counted by a `Counting` transport wrapper. One test uses a restart with a replaced Index file; another drives a real Update (scan root in a temp dir, POST update, wait for the history entry, no restart) and asserts a new ETag (200, not 304) and at most 3 fetched Chunks for one added file.
- Notes for ticket 08: `withdraw()` clears only in-memory state, so 08 must also delete the persisted state file and the Chunks (`collect_garbage` with no live hashes). The ETag should be seeded from the per-(User, Database) state file, so a fresh process can send `If-None-Match`.
- Gap: no HTTP end-to-end test covers a Chunk 404 in the middle of a sync (the `VersionGone` retry is tested in core with fake sources, and the 404 mapping with a scripted transport).
- Done (2026-12-01): `chunk_http` in core maps the Server's answers (a 403/404 on the Chunk list withdraws access, a Chunk 403/404 re-requests the list) and `HttpExport` revalidates the list by ETag; the GUI adapts its own `Transport` (`TransportGet`). End-to-end tests against the in-process Server cover equal ordered Hits, a 304 resync, a real Update fetching at most 3 Chunks, narrowed rules, withdrawn access and a stopped Server. Core, GUI and wasm32 `export_sync::` tests pass.
