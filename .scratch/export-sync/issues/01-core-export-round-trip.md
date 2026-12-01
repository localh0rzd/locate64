# 01: Core Export round trip (fixture tree → Export → Chunks → Synced index → Hits)

**What to build:** The walking skeleton of `../spec.md` in `locate64-core`. From a fixture tree and a Rule set, the Export writer produces the main stream (Entries in stable path order, positional parents, sizes, timestamps, type, flags, name blob, header with Export format version, Index version, Transform ID and Entry count; never Folder size). A first chunker splits it, a Chunk list describes it, an in-memory Chunk store holds the Chunks, and an assemble step rebuilds the stream and loads it through the existing Index reader as a Synced-index Source. This sets the test pattern for the whole spec: fixture tree + Rule set → Export → Chunks → Synced index → Query → Hits.

**Blocked by:** None; external prerequisite: `.scratch/local-index-core/` issues 01 and 04 and core Rule-set filtering (`.scratch/folder-size/issues/04`)

**Status:** done

- [x] Hits on the Synced index equal Hits on the Rule-set filtered view for the same Queries (Ranked order and column sorts)
- [x] Folder size and Entry counts are derived on load and match the filtered view; they are not in the Export bytes
- [x] For a restricted Rule set, no hidden name or ancestor appears in any Chunk's bytes
- [x] A Synced index is searchable through the same engine as a local Database, with its own Source identity

## Comments

- Code: `crates/locate64-core/src/export.rs` (wasm-compatible); tests in `tests/export_sync.rs`.
- **Own Export format**, independent of the local Index format (`L64X` magic, Export format version). The stream header holds magic, format version, Index version, Transform ID and Entry count; the Chunk list repeats them. `ChunkList::check_supported` refuses a wrong format version before any Chunk is read, and the reader refuses a stream header that differs from the list. The reader builds an in-memory `Index` (through `IndexBuilder` + `Index::load`); the reader refuses names that are empty, `.`, `..` or contain `/`, so search, Ranked order, sorting and Hits are the existing ones. A local Index `FORMAT_VERSION` bump does not touch sync.
- **Stable under chunking:** one record per Entry in path order: depth (the parent is the nearest preceding Entry one level up), kind, flags, name length, size, mtime, btime (fixed 8-byte little-endian), name. No absolute positions or cumulative offsets, so inserting a file changes only its own record (tested). No Folder size and no Folded names; the reader re-derives both (Folded names from the Transform ID), so ticket 03 only has to add the optional stream.
- Chunks: BLAKE3 over uncompressed bytes, zstd via pure-Rust `ruzstd` (default features off, `content` turns `hash` back on for archives). `Chunker` trait; `FixedChunker` is a placeholder for ticket 02. `ChunkStore` trait with `MemoryChunkStore`.
- **Bounded decompression:** `decompress_chunk(stored, max_len)` reads through `take(max_len + 1)` and rejects longer output; the assembled buffer is reserved with `try_reserve` from a checked sum.
- **Source identity:** Hits keep the plain Database name (`db:home` matches the Synced index like the Server Database). The typed `SyncedSource` (normal Server URL, Database) and its `SourceId` (`database@server`, from `server_source_id`, now in core with `normal_url`; the GUI re-exports them) are carried by the `SyncedIndex` and attached to its Index (`Index::with_source`), which `Databases` holds. `source:` now selects a Synced index by id (case-insensitive); `source:local` selects only local Databases; an id that no loaded Index has still warns `SourceUnavailable`. Deviation from "beside the Index in `Databases`": the identity sits on the Index because `source:` is evaluated per Index inside the engine.
- **Decompression window:** besides the `take(max_len + 1)` bound, the zstd window a frame may declare is capped at `max(max_len, 1 MiB)` (`new_with_max_window_size`), so a forged frame cannot make the decoder allocate gigabytes.
- **Engine change (deviation from "the engine needs no changes"):** `Subject` gained `source()` and `Index` gained `with_source`/`source` (carried over by `Index::filtered`), because `source:` can sit inside OR/NOT and is evaluated per Index. `Index::export_for` was renamed `filtered_index_bytes` so that "Export" means only the `L64X` stream.
- **Built early, for ticket 02:** BLAKE3 Chunk addressing, zstd compression, the `Chunker` trait, `ChunkList` and `MemoryChunkStore` already exist here; ticket 02 only has to replace `FixedChunker` with the content-defined chunker and add the bounded-churn tests.
- Not done here (later tickets): Folded-name stream, sync engine and fetchers, directory/OPFS stores, GC, content-defined chunking.
- Done (2026-12-01): reviewed twice; core, GUI and server tests, the wasm build and web vitest (191) pass, fmt clean. Remaining clippy warnings (`run_registered` args, `updates.rs` collapsible if) predate this ticket.
