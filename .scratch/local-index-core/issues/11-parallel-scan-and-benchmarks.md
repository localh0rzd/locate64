# 11: Multi-threaded name-blob scan and native benchmarks

**What to build:** Make name matching meet the ADR-0003 target: a multi-threaded (SIMD where available) scan of the name blob and Folded-name column, with structural filters on columns, and no auxiliary index. Add benchmarks (not pass/fail tests) for search over 10M synthetic Entries (target < 100 ms natively) and for Update throughput on a large synthetic tree. Behaviour must not change: every existing test still passes.

**Blocked by:** 04, 07

**Status:** ready-for-agent

- [ ] Benchmarks for substring, glob, regex and modifier-heavy Queries over 10M Entries
- [ ] Results recorded against the < 100 ms native target
- [ ] Update throughput benchmark on a large synthetic tree
- [ ] Hits and their order are identical to the single-threaded path for all existing tests
