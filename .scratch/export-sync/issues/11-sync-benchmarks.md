# 11: Export and sync benchmarks

**What to build:** Benchmarks (not pass/fail) for Export build + chunking of 10M synthetic Entries, sync of a 1% change, and wasm assembly + load of a 10M-Entry Synced index from an in-memory store, recording peak memory. Use the results to set the default Export cache cap (design.md §8) and note the browser memory budget in the spec.

**Blocked by:** 06, 10

**Status:** ready-for-agent

- [ ] Benchmarks recorded for the three scenarios, natively and in wasm where applicable
- [ ] Default Export cache cap chosen and documented from the results
- [ ] Browser peak memory for assembling 10M Entries recorded
