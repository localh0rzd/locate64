# 12: wasm32 build of the reader, parser, engine and Transform

**What to build:** `locate64-core`'s Index reader (from a byte buffer), Query parser, search engine and Transform compile to wasm32 (ADR-0001); scanner, locking and mmap are native-only and feature-gated. The engine runs single-threaded there. Add a CI build for wasm32, a test that loads an Index from bytes and runs a Query under a wasm runtime, and a benchmark for 10M Entries (target 100–300 ms).

**Blocked by:** 07, 11

**Status:** ready-for-agent

- [ ] The core builds for wasm32 with native-only parts gated off
- [ ] An Index written natively, loaded from bytes in wasm, returns the same Hits for the same Queries
- [ ] Benchmark recorded against the 100–300 ms single-threaded target, noting browser SIMD support
