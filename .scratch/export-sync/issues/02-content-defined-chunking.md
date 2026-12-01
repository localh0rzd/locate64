# 02: Content-defined chunking, hashing and compression

**What to build:** Replace the skeleton chunker with the real one (stories 14–15, 21): a gear/FastCDC-style rolling hash with ~64 KiB target and fixed minimum and maximum sizes, Chunks addressed by the BLAKE3 hash of their uncompressed bytes and stored zstd-compressed. The Chunk list records `(hash, uncompressed length, compressed length)` and the Export size. Output must be deterministic across platforms and identical natively and in wasm32.

**Blocked by:** 01

**Status:** done

- [x] Chunking the same Export twice, or two identical Rule sets, yields the same Chunk list
- [x] Adding one file, renaming one deep folder, or touching one mtime changes a small bounded number of Chunks
- [x] Chunk sizes stay within the configured minimum and maximum
- [x] The Chunk list's Export size equals the sum of compressed lengths
- [x] The wasm32 build produces the same Chunk list as native for the same Export

## Comments

- Ticket 01 already built BLAKE3 addressing (hash of uncompressed bytes), zstd compression, the `Chunker` trait (`boundaries`), `ChunkList` and `MemoryChunkStore` in `crates/locate64-core/src/export.rs`, with `FixedChunker` as a placeholder. This ticket only supplies the content-defined `Chunker`; the Export records are already position-independent (depth + name length), so insertions change only nearby bytes.
- Implemented (uncommitted). `ContentDefinedChunker` in `export.rs`: gear hash (u64, `hash = (hash << 1) + GEAR[byte]`) with a compile-time splitmix64 gear table, FastCDC normalized chunking (strict mask until the target, loose after; high-bit masks), defaults min 16 KiB / target 64 KiB / max 256 KiB, `new(min, target, max)` for tests. All arithmetic is `u64`. It is the default: `Export::chunk(store)` uses it; `FixedChunker` stays as a stand-in (the older tests still use it with 512-byte Chunks). `ChunkList::export_size` is documented as the sum of compressed lengths.
- Tests in `crates/locate64-core/tests/export_sync.rs`: size bounds (min/max, mean near 64 KiB, flat data cut at max), short/empty input, determinism, insertion resilience on raw bytes, and bounded churn on a generated Export of ~4,100 Entries chunked at ~1 KiB (min 256 / target 1 KiB / max 4 KiB, giving ~170 Chunks): one added file, one touched mtime, one in-place folder rename each create 1 to 3 new Chunks; a deep folder moved elsewhere in path order creates 2 to 8 (bounds justified in the test comments). Export size equals both the listed compressed lengths and the stored bytes.
- wasm32 parity (revised after review): no test-only wasm export. `export_sync.rs` pins the BLAKE3 hex of the Chunk-list text (hash, length, compressed length per Chunk, Export size) and the Chunk count (8) for a generated 12k-Entry Export at the default chunker. That file runs under wasm32-wasip1 in CI; I ran it locally that way (`cargo test -p locate64-core --no-default-features --target wasm32-wasip1 --test integration export_sync::`, 24 passed), so native and wasm32 agree on cut points, hashes and compressed lengths. That run also caught a 32-bit overflow in `ContentDefinedChunker::new` (clamp now in u64).
- Review fixes: `FixedChunker` left the public API (private helper in the test file; its stand-in-only test dropped); added a default-settings insertion check (8 MB noise, 37 bytes inserted, 1..=3 new Chunks), `new >= 1` on the small insertion test, an identical-Rule-sets check at the default chunker, `Export::chunk == chunk_into(default)` assertion, renamed the shadowing local, specific wording on the flat-data test, and `target` capped at 2^62.
- ruzstd determinism: the encoder is pure Rust with no threads or SIMD paths, and the parity test shows identical compressed lengths on wasm32 and x86_64. The Chunk hash is of uncompressed bytes, so a future ruzstd upgrade changing compressed bytes would change compressed lengths in the list but never a Chunk's identity; the pinned list would then need regenerating.
- Open: with only ~64 KiB Chunks, a small Export (a few thousand Entries) is 2 to 3 Chunks, so churn there is bounded by Export size anyway; the bounded-churn tests use a smaller target to exercise many Chunks.
- Done (2026-12-01): reviewed; fixes applied (parity pin moved into core so CI checks it under wasm32-wasip1, `FixedChunker` made a test helper, default-size churn test). Core and wasm tests, web vitest, fmt and clippy pass.
