# 16: Bring regex and modifier-heavy Queries under the 10M < 100 ms target

**What to build:** Ticket 13 met the ADR-0003 target for substring and glob, but regex and modifier-heavy Queries are still over it at 10M Entries (see `docs/benchmarks.md`). Regex was ≈132 ms plain and ≈193 ms on a Transform Index, the same as before ticket 13. Modifiers were ≈93 ms for a count and ≈108 ms for top 100 on the plain Index, and ≈120–138 ms on a Transform Index. Close the gap without an auxiliary index:
- Regex: extract required literals with `regex-syntax` (`hir::literal`), including case-insensitive variants, and feed them into ticket 13's name-blob `Prefilter` as candidate bitmaps. A regex with no usable literal stays a full scan.
- Modifier-heavy Queries: re-measure after ticket 15's cheap-first `AND` ordering. Then prefilter the remaining cost (for example `size:`/`type:` as column passes that produce bitmaps) only if it is still over 100 ms.
- Transform Index: check why the Folded-name pass costs ≈30 ms extra on every Query, and trim it where the Query has no foldable term.

Hits and their order stay identical (the parallel/sequential equivalence test and the prefilter brute-force test must keep passing).

**Blocked by:** 13, 15

**Status:** done

- [x] Regex and modifier benches over 10M Entries, plain and Transform, recorded against < 100 ms (best of 15, every regex and modifier row, including `size:>10M modified:>2018-01 type:file` on the Transform Index (top 100 65-78 ms), is under 100 ms; see `docs/benchmarks.md`)
- [x] Hits and order identical for all existing tests
