# 02: Content-defined chunking, hashing and compression

**What to build:** Replace the skeleton chunker with the real one (stories 14–15, 21): a gear/FastCDC-style rolling hash with ~64 KiB target and fixed minimum and maximum sizes, Chunks addressed by the BLAKE3 hash of their uncompressed bytes and stored zstd-compressed. The Chunk list records `(hash, uncompressed length, compressed length)` and the Export size. Output must be deterministic across platforms and identical natively and in wasm32.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Chunking the same Export twice, or two identical Rule sets, yields the same Chunk list
- [ ] Adding one file, renaming one deep folder, or touching one mtime changes a small bounded number of Chunks
- [ ] Chunk sizes stay within the configured minimum and maximum
- [ ] The Chunk list's Export size equals the sum of compressed lengths
- [ ] The wasm32 build produces the same Chunk list as native for the same Export

## Comments

- Ticket 01 already built BLAKE3 addressing (hash of uncompressed bytes), zstd compression, the `Chunker` trait (`boundaries`), `ChunkList` and `MemoryChunkStore` in `crates/locate64-core/src/export.rs`, with `FixedChunker` as a placeholder. This ticket only supplies the content-defined `Chunker`; the Export records are already position-independent (depth + name length), so insertions change only nearby bytes.
