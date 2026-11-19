# 13: Folder size pass misses the native 20-50 ms target

**What to build:** At 10M Entries the Folder size pass takes about 90 ms natively (criterion, full config; see docs/benchmarks.md "Folder size pass at 10M Entries"), against a 20-50 ms target, while the same pass takes about 30 ms under wasm. Find out why and, if there is a cheap fix, bring the native pass inside the target. Hypothesis to prove or disprove: the native `vec![FolderTotals::default(); n]` page-faults 160 MB of fresh memory on every run (check with e.g. `perf stat` page-fault counts, or by timing the pass with a pre-faulted buffer). Options if confirmed: allocate the totals with `alloc_zeroed` (so the OS supplies zero pages lazily), reuse a buffer, or shrink the per-Entry totals. Results are re-measured with the same bench and recorded in docs/benchmarks.md.

**Blocked by:** 07 (Folder size benchmark at 10M Entries, native and WASM)

**Status:** needs-triage

- [ ] The cause of the native-versus-wasm gap is established with a measurement, not a guess
- [ ] The native pass at 10M Entries is re-measured and recorded against the 20-50 ms target (met, or the remaining gap explained)
- [ ] Hits, Folder size and Entry count are unchanged (the existing Folder size tests still pass natively and under wasm32-wasip1)
