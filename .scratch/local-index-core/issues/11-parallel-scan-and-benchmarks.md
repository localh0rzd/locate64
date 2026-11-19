# 11: Multi-threaded name-blob scan and native benchmarks

**What to build:** Make name matching meet the ADR-0003 target: a multi-threaded (SIMD where available) scan of the name blob and Folded-name column, with structural filters on columns, and no auxiliary index. Add benchmarks (not pass/fail tests) for search over 10M synthetic Entries (target < 100 ms natively) and for Update throughput on a large synthetic tree. Behaviour must not change: every existing test still passes.

**Blocked by:** 04, 07

**Status:** done

- [x] Benchmarks for substring, glob, regex and modifier-heavy Queries over 10M Entries
- [x] Results recorded against the < 100 ms native target
- [x] Update throughput benchmark on a large synthetic tree
- [x] Hits and their order are identical to the single-threaded path for all existing tests

## Comments

2026-11-19: Closed with the ADR-0003 < 100 ms target still **missed** (≈115–150 ms substring/regex/modifiers, ≈400 ms glob at 10M on a loaded 14-thread laptop; see `docs/benchmarks.md`). The parallel path is verified to give identical Hits and order. Remaining work: `13-search-target-blob-scan.md` (search target) and `14-update-and-load-cost.md` (build/load cost).
