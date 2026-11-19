# 04: Sync engine: missing Chunks, verification, resume and atomic swap

**What to build:** The core sync engine (stories 13, 16–21) over traits for the Chunk-list source, Chunk fetcher and Chunk store (in-memory implementation for tests; directory store for native). It computes missing hashes, fetches with bounded concurrency, verifies each hash, persists before assembly, assembles, loads, swaps the Synced index atomically, records Index version and "last synced", garbage-collects unreferenced Chunks in the store, and reports progress events (needed, fetched, reused, bytes). An unsupported Export format version is refused with a structured error and the previous Synced index kept.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] A second sync with an unchanged Chunk list fetches nothing; after a small change it fetches only the new Chunks
- [ ] A corrupted Chunk is rejected and refetched; a sync interrupted halfway resumes without refetching stored Chunks
- [ ] A failure at any step leaves the previous Synced index searchable; readers holding it are undisturbed by a swap
- [ ] Chunks no Synced index references are removed from the store after a successful sync
- [ ] Concurrency never exceeds the configured bound; progress events add up
- [ ] An unknown Export format version fails with a Fluent-coded error
