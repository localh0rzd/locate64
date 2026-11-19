# 12: wasm32 build of the reader, parser, engine and Transform

**What to build:** `locate64-core`'s Index reader (from a byte buffer), Query parser, search engine and Transform compile to wasm32 (ADR-0001); scanner, locking and mmap are native-only and feature-gated. The engine runs single-threaded there. Add a CI build for wasm32, a test that loads an Index from bytes and runs a Query under a wasm runtime, and a benchmark for 10M Entries (target 100–300 ms).

**Blocked by:** 07, 11

**Status:** done

- [x] The core builds for wasm32 with native-only parts gated off
- [x] An Index written natively, loaded from bytes in wasm, returns the same Hits for the same Queries
- [x] Benchmark recorded against the 100–300 ms single-threaded target, noting browser SIMD support

## Comments

2026-11-19: Closed with the 100–300 ms wasm target still **missed** (≈1.0–1.8 s at 10M Entries; see `docs/benchmarks.md`). Remaining work is tracked in `13-search-target-blob-scan.md` and `15-path-matching-cost.md`.
