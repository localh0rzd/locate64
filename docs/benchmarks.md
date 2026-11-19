# Benchmarks

Not pass/fail. `cargo test` never runs the heavy runs: both benches are `test = false`, and when `cargo test --all-targets` still invokes them (criterion's test mode, no `--bench` flag) they fall back to a tiny smoke size. Criterion, pinned `=0.8.2`.

```
cargo bench -p locate64-core --bench search   # LOCATE64_BENCH_ENTRIES (default 10_000_000)
cargo bench -p locate64-core --bench update   # LOCATE64_BENCH_FILES   (default 200_000)
```

Add `-- --quick` for a fast, rougher pass (used for the numbers below).

## Search over 10M Entries (ADR-0003 target: < 100 ms natively)

- Date: 2026-11-19
- CPU: Intel Core Ultra 5 235U, 14 hardware threads (`nproc` = 14), 30 GB RAM
- Build: `--release`, rayon default thread count (14), `--quick`
- Load: the machine was **not idle** (load average about 6-9 from a browser, an editor and a conferencing app), so treat every number as pessimistic and noisy (about +-20%).
- Index: 10,000,000 synthetic Entries, deterministic (fixed-seed xorshift), about 1 in 40 a directory, up to 9 levels deep, names of 8-30 bytes, mixed case and a few non-ASCII stems. Built in memory with `IndexBuilder` and loaded with `Index::load`.
- Build + load took 250 s. That time is `IndexBuilder::build` and `Index::load`, which are the product's Update and open path, not the bench's own generator. Peak memory was not re-measured at 10M; a review measured about 435 bytes per Entry at 3M (so roughly 4 GB at 10M, to be confirmed). Use `LOCATE64_BENCH_ENTRIES=2000000` on a smaller machine.
- "count" is `count_with`; "top100" is `search_with_options` with `limit(100)` in Ranked order.

| Query | count | top 100 | Target < 100 ms |
|---|---|---|---|
| substring `report` | 117 ms | 125 ms | missed |
| substring `holiday_Éclair` (no Hits) | 115 ms | 113 ms | missed |
| glob `IMG*.jpg` | 397 ms | 418 ms | missed |
| regex `^(IMG\|Screenshot)[_-]\d{4}` | 131 ms | 138 ms | missed |
| modifiers `ext:jpg\|png size:>10M modified:>2018-01 -backup type:file` | 142 ms | 149 ms | missed |
| path terms `Photos projects/ draft` | 135 ms | 126 ms | missed |
| substring `report`, size descending, top 100 | | 129 ms | missed |

For reference, the first run of this ticket (before the review fixes) measured 165 / 186 / 584 / 960 / 255 / 181 ms for count on the same Queries; the regex and modifier gains come mostly from per-chunk regex clones, avoiding `last_segment` on non-Root names and no longer re-running the search for rank.

## Reading the result

The scan is parallel (rayon chunks of 32768 Entries) and literal substrings use `memchr::memmem` with searchers built once per search. The 10M target is **not met** on this machine; plain substring, regex and modifier Queries are now about 115-150 ms, glob about 400 ms.

Where the per-Entry time went (measured):

- `last_segment` on every name: about 35 ns per Entry (now only for Roots).
- Fixed overhead of one `memmem` call on a short name: about 31 ns per Entry.
- Glob matching builds a `Vec<char>` per Entry: about 400 ns per Entry. This is the glob row above.
- One `Regex` shared across threads contended on its cache pool (now cloned per chunk).
- `Candidate` setup is only about 20 ns.

Follow-up tickets cover reaching the < 100 ms target (a whole-blob `memmem` prefilter, Folded-name `memmem`, a glob literal prefilter) and the build/load cost of `IndexBuilder::build` / `Index::load`.

## Update throughput

200,000 empty files in directories of 100, nested 4 deep, written to a temp directory (page cache warm, tmpfs-backed `/tmp` on this machine), one Root, no Transform:

| | time | throughput |
|---|---|---|
| `update()` on 200k files, `--quick` | about 2.1-2.3 s | about 87,000 Entries/s |
