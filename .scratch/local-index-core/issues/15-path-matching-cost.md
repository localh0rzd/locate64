# 15: Make `path:` and path terms cheap

**What to build:** Path matching costs ≈2.7 µs/Entry single-threaded (≈30 s at 10M on one thread, measured in ticket 12's review), because `Candidate::path()` (search.rs ~545) eagerly builds both the Published path and the case-folded path, and `join_path` (index.rs ~687) recurses with one `format!` per ancestor. Fix without changing Hits or order:
- Evaluate cheap `AND` operands (name terms, `ext:`, `size:`, `type:`) before path-needing ones (path terms, `path:`, regex with `/`). Measured ≈8x on `path:Photos draft`.
- Build only the path form the Query needs (two lazy cells).
- Make `join_path` iterative into one pre-sized `String`; optionally reuse the previous Entry's parent path within a chunk (Entries are in path order).
- Add a path-heavy row to the shared bench Query list.

**Blocked by:** 12

**Status:** ready-for-agent

- [ ] `path:` and path-term Queries benchmarked before/after at 1M and 10M
- [ ] Hits and order identical for all existing tests and the parallel/sequential equivalence test
