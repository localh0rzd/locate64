# 10: Web Local search computes Folder size after sync

**What to build:** In the web app, after a Synced index is loaded from the OPFS Chunk store, the `locate64-wasm` worker runs the Folder size pass, so Local search in the browser shows the same Folder sizes as native, including while the Server is unreachable.

**Blocked by:** 05 (Folder size is rebuilt on every load and never stored in an Export), 07 (Folder size benchmark at 10M Entries, native and WASM); external prerequisite: web Synced index and Local search via `locate64-wasm` must exist

**Status:** done

- [x] After each sync, Local search Hits for directories carry Folder size and Entry count
- [x] Folder size works with the Server unreachable
- [x] The pass doesn't visibly delay the first search after loading a Synced index

## Comments

Implementation note: no production code was needed. The Synced index is assembled with `Index::load` (via `SyncPlan::finish`, used by both a sync and a restore), which runs the Folder size pass, and `Engine::search` serializes Hits with `Hit::json_view`, which already carries `folder_size` and `entry_count`. The gap was tests only. Added to `crates/locate64-wasm/tests/sync.rs` (native, over a memory Chunk store, the same functions the wasm wrappers call):
- `a_synced_index_gives_directory_hits_their_folder_size_and_entry_count` (nested tree, empty dir = 0/0, file Hits null);
- `a_restored_index_has_folder_sizes_without_the_network` (fresh Engine, Server dropped, only stored Chunks);
- `a_second_sync_recomputes_folder_sizes_for_the_new_index`.
They passed on first run (nothing to make red). The web client only passes the Hit JSON through; rendering the Size column is folder-size/12.

"Doesn't visibly delay the first search", measured 2026-12-03 with `wasm_bench` (wasm32-wasip1, release, Node v26.13.0, not a browser, load average ~13, so noisy): at 1,000,000 Entries `Index::load` of in-memory bytes took 178.6 ms and the Folder size pass alone 5.3 ms median, about 3% of that load. The 26 ms substring figure is a warmed-up `count_with`, not a first search. A real sync or restore also decompresses Chunks and reassembles the Index before the load, so the pass's share of it is smaller than 3%. The 12-29 s figures for `Index::load` at 10M in docs/benchmarks.md predate local-index-core/14 (340cd85) and are not comparable; a linear extrapolation of 178.6 ms to 10M (about 1.8 s load, pass about 50-60 ms) is not measured. The pass runs once at load inside the Worker, not per search. Not measured in a real browser.

Review fixes: the fixtures moved to `crates/locate64-wasm/tests/common/mod.rs` (with `server_of(builder)`), and `boundary.rs` gained `local_hits_of_a_synced_index_reach_the_rows_with_folder_size_and_entry_count` (`Engine::search` output fed to the Model as `LocalHitsReceived`, asserting the row's `folder_size` and `entry_count`).

- 2026-12-03, close-out: reviewed, all findings fixed. The third box is met by the wasm measurement (Node), not timed in a browser. Only tests changed, so only the `locate64-wasm` tests, clippy and fmt were run.
