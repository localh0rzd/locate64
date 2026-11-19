# 07: Folder size benchmark at 10M Entries, native and WASM

**What to build:** A benchmark (not a pass/fail test) of the Folder size pass on a 10M-Entry Index, run natively and as WASM, tracked against the 20–50 ms native target. This is also the first build of the pass for wasm32, which surfaces the WASM performance risk early (design.md §8).

**Blocked by:** 01 (Folder size and Entry count on directory Hits)

**Status:** ready-for-agent

- [ ] Native benchmark for the pass at 10M Entries, with results recorded against the 20–50 ms target
- [ ] The pass builds for wasm32, and a WASM benchmark at 10M Entries runs and records its result
- [ ] How to run both benchmarks is documented
