# Benchmarks

Not pass/fail. `cargo test` never runs the heavy runs: all benches are `test = false`, and when `cargo test --all-targets` still invokes them (criterion's test mode, no `--bench` flag) they fall back to a tiny smoke size. Criterion, pinned `=0.8.2` (except `build_load`, which times single runs itself).

```
cargo bench -p locate64-core --bench search       # LOCATE64_BENCH_ENTRIES (default 10_000_000)
cargo bench -p locate64-core --bench update       # LOCATE64_BENCH_FILES   (default 200_000)
cargo bench -p locate64-core --bench build_load   # LOCATE64_BENCH_ENTRIES (default 1_000_000), LOCATE64_BENCH_TRANSFORM=1
cargo bench -p locate64-core --bench folder_size  # LOCATE64_BENCH_ENTRIES (default 10_000_000); the wasm run is below
cargo bench -p locate64-core --bench export_sync  # LOCATE64_BENCH_ENTRIES (default 1_000_000), _STEP=delta, _TRANSFORM=1; see "Export and sync" below
```

Add `-- --quick` for a fast, rougher pass (used for the numbers below).

## Search over 10M Entries (ADR-0003 target: < 100 ms natively)

Current numbers (ticket local-index-core/13, name-blob scan). The numbers from before that ticket are kept below for comparison.

- Date: 2026-11-19
- CPU: Intel Core Ultra 5 235U, 14 hardware threads (`nproc` = 14), 30 GB RAM
- Build: `--release`, rayon default thread count (14), `--quick`
- Load: the machine was **not idle** (load average about 6-15 from a browser, an editor and a conferencing app), so treat every number as pessimistic and noisy (about +-20%).
- Index: 10,000,000 synthetic Entries, deterministic (fixed-seed xorshift), about 1 in 40 a directory, up to 9 levels deep, names of 8-30 bytes, mixed case and a few non-ASCII stems. Built in memory with `IndexBuilder` and loaded with `Index::load`. Build + load took about 105 s without a Transform and **about 1,700 s with one** (the ICU4X transliteration of every name at build, roughly 150 us per Entry; not a search cost).
- "count" is `count_with`; "top100" is `search_with_options` with `limit(100)` in Ranked order.

Plain Index (`cargo bench -p locate64-core --bench search`):

| Query | count | top 100 | Target < 100 ms |
|---|---|---|---|
| substring `report` | 17 ms | 29 ms | met |
| substring `holiday_Éclair` (no Hits) | 6.0 ms | 6.4 ms | met |
| glob `IMG*.jpg` | 33 ms | 37 ms | met |
| regex `^(IMG\|Screenshot)[_-]\d{4}` | 132 ms | 145 ms | **missed** |
| modifiers `ext:jpg,png size:>10M modified:>2018-01 -backup type:file` | 93 ms | 108 ms | count met, top 100 missed (borderline) |
| path terms `/Photos /projects draft` | 306 ms | 331 ms | **missed** |
| substring `report`, size descending, top 100 | | 34 ms | met |

Transform (accent-folded) Index, same 10M Entries, so every Entry has a Folded name (`LOCATE64_BENCH_TRANSFORM=1 cargo bench -p locate64-core --bench search`; this pass has three more Queries whose Hits come from Folded names):

| Query | count | top 100 | Target < 100 ms |
|---|---|---|---|
| substring `report` | 51 ms | 62 ms | met |
| substring `holiday_Éclair` (no Hits) | 11 ms | 12 ms | met |
| glob `IMG*.jpg` | 68 ms | 72 ms | met |
| regex `^(IMG\|Screenshot)[_-]\d{4}` | 193 ms | 203 ms | **missed** |
| modifiers (as above) | 120 ms | 138 ms | **missed** |
| path terms `/Photos /projects draft` | 333 ms | 348 ms | **missed** |
| folded substring `eclair` (matches Folded names only) | 50 ms | 62 ms | met |
| folded glob `eclair*.pdf` | 46 ms | 49 ms | met |
| `eclair draft` (Folded and plain terms) | 44 ms | 47 ms | met |
| substring `report`, size descending, top 100 | | 52 ms | met |

How it got there:

- Per scan range (32768 Entries), one `memchr::memmem` pass over the range's slice of the name blob (case-folded or exact, as the term needs) marks the Entries that hold the literal; a match is mapped back to an Entry through the offsets column, a match that spans two names is rejected (the search resumes one byte later, so a real match inside the next name is not hidden), and an extension (`ext:`) must end the name. The ANDed positive name terms, `case:` terms and `ext:` values become a candidate bitmap; only candidates get the full per-Entry match, which is unchanged, so Hits and their order are too. A Root's slot holds its whole Published path, so a Root can be a candidate without matching in its last segment; the full match rejects it.
- With a Transform the same pass runs over the Folded-name blob and the two bitmaps are ORed. The per-Entry Folded-name match no longer builds a `Vec<char>` (about 470 ns per Entry before): substring uses `memmem` on the `&str`, glob matches over bytes.
- A glob is prefiltered on its longest literal (`IMG*.jpg` looks for `.jpg`) and matched over `&str` bytes, not `Vec<char>`.
- The path Query got faster as a side effect (4.6 s to 0.3 s) because its plain term `draft` is now prefiltered; the path terms themselves still built every candidate's full path (fixed by ticket 15, below).

What is still over 100 ms, and why:

- Regex (fixed in ticket 16, see "Regex and modifier cost"): there was no literal prefilter. The Index was searched with the case-insensitive regex on the exact name, one `is_match` per Entry (about 65 ns single-threaded). A required-literal prefilter would need `regex-syntax` literal extraction and case variants; not done here.
- Modifiers on the Transform Index (120 ms) and top 100 on the plain one (108 ms): after the `ext:` bitmap the rest is per-Entry column checks on about 17% of Entries. The Transform Index is about 1.3x slower than the plain one on the same Query, which is mostly memory traffic (twice the name data) and a noisier moment (load average 15 during that pass).

Before this ticket (ticket 11 numbers, plain Index, 14 threads, `--quick`):

| Query | count | top 100 |
|---|---|---|
| substring `report` | 117 ms | 125 ms |
| substring `holiday_Éclair` (no Hits) | 115 ms | 113 ms |
| glob `IMG*.jpg` | 397 ms | 418 ms |
| regex `^(IMG\|Screenshot)[_-]\d{4}` | 131 ms | 138 ms |
| modifiers (corrected Query, see the wasm section) | 186 ms | 203 ms |
| path terms `/Photos /projects draft` | 4.57 s | 5.0 s |
| substring `report`, size descending, top 100 | | 129 ms |

The ticket 11 run was noisier on the last two Query rows; the original `ext:jpg|png` and `Photos projects/ draft` Queries matched nothing (see the wasm section), so those rows were re-measured with the corrected shared list.

## Path matching cost (ticket local-index-core/15)

`path:` and path terms used to build both the Published path and the case-folded path of every Entry that reached them (one `format!` per ancestor, recursively). Now: AND operands that need the path (path terms, `path:`, a regex that matches paths) are evaluated after the others, so name terms, `ext:`, `size:` and `type:` reject most Entries first; the path is built only in the form the Query compares in (two lazy cells, plus lazy char vectors for path globs); `join_path` is iterative and writes into one pre-sized buffer. Hits and their order are unchanged (the whole suite, including the parallel/sequential equivalence test, passes; `tests/path_matching.rs` adds operand-order and deep-path cases). Reusing the previous Entry's parent path within a chunk was not done: after the first two changes it is not the bottleneck.

Native, plain Index, `--quick`, same machine as above (not idle, about +-20%). The bench list gained `path:Photos draft` (`path_modifier`) and `path:Photos` (`path_only`: no cheap operand, so every Entry builds its path) next to `/Photos /projects draft` (`path`). Before = HEAD 340cd85 (the same bench run against a `git archive` copy of it); after = this ticket, measured after the review fixes (the AND order is computed once per search, `join_path` collects the ancestors once).

Single thread (`RAYON_NUM_THREADS=1`, 1M Entries), the per-Entry cost the ticket names:

| Query | step | before | after | speedup |
|---|---|---|---|---|
| `path:Photos` (path built for every Entry) | count | 1.76 s (1.76 us/Entry) | 129 ms (0.13 us/Entry) | 13.6x |
| `path:Photos` | top 100 | 1.78 s | 173 ms | 10x |
| `/Photos /projects draft` | count | 152 ms | 20.8 ms | 7.3x |
| `/Photos /projects draft` | top 100 | 124 ms | 31 ms | 4.0x |
| `path:Photos draft` | count | 137 ms | 23.4 ms | 5.8x |
| `path:Photos draft` | top 100 | 155 ms | 24.7 ms | 6.3x |

(The ticket's 2.7 us/Entry was measured under heavier load in ticket 12's review; this run's 1.76 us is the same code on a quieter moment. `path:Photos` over 1M Entries has no name term at all, so it is the pure path-building case.)

14 threads:

| Entries | Query | step | before | after | speedup |
|---|---|---|---|---|---|
| 1M | `/Photos /projects draft` | count | 43 ms | 5.3 ms | 8.2x |
| 1M | `/Photos /projects draft` | top 100 | 42 ms | 8.1 ms | 5.2x |
| 1M | `path:Photos draft` | count | 39 ms | 6.2 ms | 6.3x |
| 1M | `path:Photos draft` | top 100 | 41 ms | 7.7 ms | 5.3x |
| 10M | `/Photos /projects draft` | count | 376 ms | 70 ms | 5.4x |
| 10M | `/Photos /projects draft` | top 100 | 454 ms | 73 ms | 6.2x |
| 10M | `path:Photos draft` | count | 460 ms | 57 ms | 8.1x |
| 10M | `path:Photos draft` | top 100 | 402 ms | 64 ms | 6.3x |

Both path Queries with a cheap operand now meet the < 100 ms target at 10M. `path:Photos` alone (no cheap operand) takes about 460 ms at 10M on 14 threads after the ticket (not measured before at 10M; about 1.76 us x 10M / 14 threads would have been about 1.3 s): it still builds a path per Entry, now one allocation each. The wasm single-thread path numbers were not re-measured.

## Regex and modifier cost (ticket local-index-core/16)

What changed:

- **Regex prefilter.** At parse time a `regex:` pattern (one that does not match paths, i.e. has no `/`) gets its required literals from `regex-syntax` (`hir::literal::Extractor`, `src/regex_literals.rs`): prefix and suffix literals of the whole pattern and prefix literals of every tail of a top-level concatenation (`.*report\d+` is found through the tail that starts at `r`), parsed case-insensitively, so `IMG` is eight literals and `Screenshot` is 1,024 before they are case-folded, de-duplicated and cut (next point) to `im`, `screensho`. Literals are folded with the same `case_fold` as the name blob. Each literal is also cut to the part no neighbouring character can change: the name blob is NFC after folding, so a combining mark next to a literal can compose with its last starter (`J` + U+030C becomes U+01F0, and `regex:aj` must still find `aJ\u{30c}x`), or a starter before it with its first character. So the literal loses its last starter and what follows, and its leading non-starters and characters that compose backwards; a literal left under 2 bytes gives no prefilter (`regex:aj` is a full scan). Cut literals cost a little selectivity (`repor` for `report`). One probe of the case-folded blob covers both case modes (the case-sensitive regex matches a subset of what the insensitive one does; the Kelvin sign and long s fold to ASCII). More than 8 literals, or a pattern some branch of which has none (`.*`, `\d+`, `a|`) give no prefilter and stay a full scan. They are ANDed with the other required terms like an `ext:` list (any one of the literals), inside AND only (not under `OR` or `-`). A regex never matches Folded names, so only the name blob is probed. The unit test checks, for a pattern list and a list of nasty names, that every name the regex matches (both case modes) has a folded name holding one of the literals.
- **AND operands run cheapest first by cost class**: a column check (`type:`, `size:`, dates), then a name check (terms, `ext:`, name regex), then anything that builds the path. This generalizes ticket 15's path-last order; equal-cost operands keep their written order.
- **Transform Index, Folded-name pass.** The Candidate used to read the Folded name, its case-folded form and the "differs" flag of every Entry that reached the full match, even when the Query had no term to compare with it (a regex-only Query): which is why a regex-only Query took 123 ms on the Transform Index against 60 ms on the plain one at 1M Entries on one thread. They are now read on first use, and `term_matches_folded` checks "differs" (one `bool`) before it reads the Folded name at all, so an unchanged name and an unchanged term (the usual case) never touch the Folded columns. A Query with no foldable term (regex, `ext:`, `size:`) does no Folded-name work, per Entry or in the prefilter.
- `Prefilter::mark` gallops from the previous slot to find the Entry of a match (instead of a binary search over the rest of the range) and uses one `find_iter` per run of matches.
- Smaller: `ext:` and the name regex read the case-folded / exact name straight from the Index instead of building a `ComparableText` (two name lookups).

Hits and their order are unchanged: the prefilter brute-force test (count and Hits with the prefilter against matching every Entry, plain and Transform Index, chunk sizes 100 and whole) and the parallel/sequential equivalence test (all orders) gained regex Queries (alternations, a literal in the middle, `\p{Lu}`, `(?-i)`, `case:`, OR, `-regex:`, a path regex, no-literal ones), and `cargo test --all-targets` plus the `wasm32-wasip1` tests pass.

Same machine as above, `--release`, 14 threads, `--quick`, 10M Entries. **The machine was far from idle: load average 10-28 (browser, editor, conferencing app) during these runs, 30-38 for the last regex re-run (after the literals were cut, see above), whose 10M regex rows are therefore the pessimistic ones (the earlier 67 / 68 / 71 / 77 ms came from a quieter run with the uncut literals)**, so single numbers move by up to 2x between runs (the same 10M plain `substring` count read 12, 26 and 33 ms in this session). "Before" is HEAD 2b1f509 in the same session; "after" is this ticket. The after figures are from the final runs, the before ones from the first.

| Index | Query | step | before | after | Target < 100 ms |
|---|---|---|---|---|---|
| plain | regex `^(IMG\|Screenshot)[_-]\d{4}` | count | 148 ms | 86 ms | met |
| plain | regex | top 100 | 149 ms | 120 ms | **missed** under this load (68 ms in a quieter run; see the final numbers below) |
| plain | modifiers `ext:jpg,png size:>10M modified:>2018-01 -backup type:file` | count | 99 ms | 111 ms | **missed** (see the final numbers below) |
| plain | modifiers | top 100 | 115 ms | 137 ms | **missed** (see the final numbers below) |
| Transform | regex | count | 336 ms (load average 34) | 93 ms | met (barely; see the final numbers below) |
| Transform | regex | top 100 | 353 ms | 87 ms | met |
| Transform | modifiers | count | 192 ms (load average 34) | 124 ms | **missed** (see the final numbers below) |
| Transform | modifiers | top 100 | 193 ms | 131 ms | **missed** (see the final numbers below) |
| Transform | folded `eclair` / `eclair*.pdf` / `eclair draft` | count | 67 ms (`eclair`) | 72 / 85 / 59 ms | met |

Isolating the cost-ordered AND (ticket 15 had path-last only): single-threaded, 1M Entries, count, best of 30 runs per query, HEAD 2b1f509 (built from a git worktree) against this ticket's tree, run alternately, load average 11-13 (so the HEAD figures swing by up to 1.6x between runs):

| Index | Query | HEAD | this ticket |
|---|---|---|---|
| plain | modifiers | 64 / 40 ms | 39 / 36 ms |
| Transform | modifiers | 68 / 61 ms | 42 / 34 ms |
| plain | regex | 79 / 52 ms | 20 / 17 ms |
| Transform | regex | 110 / 117 ms | 13 / 14 ms |

The change is not slower on the modifiers Query (the 10M 14-thread rows above reading higher than before were load noise, not a regression), so the three-level cost order stays. This comparison covers the whole ticket, not the order alone.

The cleaner comparison is single-threaded, 1M Entries (`RAYON_NUM_THREADS=1`, `--quick`, count): regex 60 ms to about 17-20 ms on the plain Index, and 123 ms to about 13-14 ms on the Transform Index (the Transform Index was 2x the plain one on a regex-only Query before, not slower after).

### Column prefilter tried, bounded top-N kept (ticket 16, final step)

**Column prefilter: built, measured, removed.** `size:`, `type:`, `modified:` and `created:` were made `Required::Column` bitmap filters (one shared `column_matches` function for the per-Entry match and the filter, `dir_scope` tracked exactly as `expr_matches` does so `type:dir size:` used Folder sizes, `-type:` and `-size:` kept as negated columns), applied to the bits the name probes left, with brute-force and equivalence tests over them. It made the Query slower, so it was removed (the extra tests over modifier Queries stay, plain and Transform):

- 10M Entries, 14 threads, best of 10, plain, modifiers Query count: HEAD 29-36 ms, with the column filter 44-45 ms (and top 100 39-43 ms against 54-56 ms), in two alternating pairs. The filter tests the same columns that the full match then tests again for the survivors, so it only saves the Entries it rejects (165k to 112k per 1M) and adds a second pass over the sparse candidates; column-only Queries (`type:file`, `type:dir size:>1G`) were also 10-15% slower at 1M single-thread when the filter ran alone, so it was limited to Queries that have a name probe, which did not change the verdict.
- Transform runs were too noisy (load average 30) to separate the two.

**Bounded top-N: kept.** Per scan range, the matching Entries are kept in a buffer that is cut back to `limit` (the same `keep_best` selection the final cut uses) whenever it holds twice that, or 16 for a limit under 8, and an Entry no better than the worst one kept at the last cut is dropped on arrival, instead of collecting every matching Entry and selecting afterwards. The order is total (key, then Index position), so Hits and ties are identical; the equivalence test (all orders, limits 0, 1, 3, 10, 500, 2^63 and `usize::MAX`, parallel against sequential) covers it (the doubling saturates, so a huge `--limit` never overflows). Two more changes sit in the same step: a Query with no term or regex leaf (so every Hit has the default rank) skips the per-Hit `rank_of` walk, and the unused `Candidate.kind` field was removed (the kind is read from the Index where it is needed).

**How the best-of-N numbers below were produced:** `crates/locate64-core/examples/best_of.rs`, checked in. `cargo run --release -p locate64-core --example best_of -- '<Query>;<Query>'`, with `LOCATE64_BENCH_TRANSFORM=1` for the Transform Index, `LOCATE64_BENCH_REPS=15` (the fastest of 15 `count_with` and 15 ranked top 100 runs per Query), 10M Entries, 14 threads. Two runs per Index, load average 23-26 (a loaded machine). Earlier "HEAD against after" tables in this section came from a throwaway copy of this harness (best of 10, runs alternated between a HEAD worktree build and the working tree).

Final, 10M Entries, best of 15, two runs each (ms):

| Index | Query | count | top 100 | Target < 100 ms |
|---|---|---|---|---|
| plain | regex `^(IMG\|Screenshot)[_-]\d{4}` | 27 / 27 | 30 / 29 | met |
| plain | modifiers `ext:jpg,png size:>10M modified:>2018-01 -backup type:file` | 31 / 34 | 38 / 43 | met |
| plain | `size:>10M modified:>2018-01 type:file` (7.2M Hits, no name probe) | 59 / 59 | 69 / 72 | met |
| Transform | regex | 28 / 27 | 33 / 32 | met |
| Transform | modifiers | 46 / 42 | 62 / 51 | met |
| Transform | `size:>10M modified:>2018-01 type:file` | 60 / 58 | 78 / 65 | met |

Before the rank change (same harness, first run) the last Query's top 100 read 112 / 112 ms plain and 110 / 107 ms Transform, i.e. over 100 ms; with the bounded top-N alone it was still about 55 ms above its count, which is the cost of the per-Hit `rank_of` walk of its three modifiers. The criterion run before it (load average 26, mean not best): plain regex 22 / 27 ms, modifiers 45 / 59 ms, Transform regex 27 / 29 ms, modifiers 60 / 88 ms. The earlier criterion rows in the first table of this section (modifiers 111-137 ms plain, 124-131 ms Transform) are higher than every best-of-N reading, plain or Transform, here. **The cause of those readings is not known**: they were taken under load averages of 10-38, which would explain it, but no run isolated that, and criterion `--quick` reports a mean, not a best. All of the ticket's rows (regex and modifiers, plain and Transform) read under 100 ms best-of-N.

## Update throughput

200,000 empty files in directories of 100, nested 4 deep, written to a temp directory (page cache warm, tmpfs-backed `/tmp` on this machine), one Root, no Transform:

| | time | throughput |
|---|---|---|
| `update()` on 200k files, `--quick` | about 2.1-2.3 s | about 87,000 Entries/s |

## Build and load cost (ticket local-index-core/14)

`cargo bench -p locate64-core --bench build_load` (`benches/build_load.rs`): over the same synthetic tree as the search bench it times `IndexBuilder::add` (all Entries), `build`, and `Index::open` (memory map, then the copy-out `load`) in a **fresh process**, so the load's memory is not hidden by what the build freed. One run per step, no criterion: a step takes minutes at 10M. Peak memory is the resident-set high-water mark from `/proc` (Linux), reset before each step. "builder peak" is the high-water mark over `add` and `build` together, minus what the input Entries (`Vec<Entry>`, generated before the timing starts) already held.

- Date: 2026-11-19; Intel Core Ultra 5 235U, 14 threads, 30 GB RAM; `--release`.
- Before = HEAD 30bf38d (the same bench run against a `git archive` copy of it), after = this ticket. The machine was not idle (load average about 3-9, mostly the before runs overlapping other runs), so treat every number as +-20%; the order-of-magnitude differences are far outside that.
- The 10M Transform build before the ticket took **29 minutes** (1,757 s): measured in full, not extrapolated.
- The synthetic names are ASCII except for a few `Éclair` stems (about 7% of Entries); a Transform that touches only non-ASCII names is what accent folding is.

| Entries | Transform | step | before | after |
|---|---|---|---|---|
| 1M | none | `add` | 1.46 s | 0.07 s |
| 1M | none | `build` | 4.87 s | 0.66 s |
| 1M | none | `Index::open` | 0.87 s | 0.06 s |
| 1M | accent folding | `add` | 1.61 s | 0.05 s |
| 1M | accent folding | `build` | 172 s | 3.6 s |
| 1M | accent folding | `Index::open` | 1.96 s | 0.11 s |
| 10M | none | `add` | 20.1 s | 1.05 s |
| 10M | none | `build` | 71.5 s | 8.8 s |
| 10M | none | `Index::open` | 8.8 s | 0.54 s |
| 10M | accent folding | `add` | 22.6 s | 0.52 s |
| 10M | accent folding | `build` | 1,757 s | 41 s |
| 10M | accent folding | `Index::open` | 18.1 s | 0.97 s |

Memory (MB; "kept" is the resident set after `Index::open`, i.e. what a search holds):

| Entries | Transform | builder peak before | builder peak after | `Index::open` peak RSS before / after | kept before / after |
|---|---|---|---|---|---|
| 1M | none | 197 MB (207 B/Entry) | 92 MB (96 B/Entry) | 141 / 148 MB | 92 / 95 MB |
| 1M | accent folding | n/a | 92 MB | 206 / 212 MB | 135 / 139 MB |
| 10M | none | 1,924 MB (202 B/Entry) | 918 MB (96 B/Entry) | 1,420 / 1,484 MB | 913 / 938 MB |
| 10M | accent folding | n/a (the old run did not have this metric; `build` alone peaked +1,174 MB over the resident set after `add`, against +763 MB now) | 918 MB | 2,092 / 2,156 MB | 1,365 / 1,394 MB |

What changed:

- `add`: `nfc` of the whole path was a `text.nfc().collect()` on every Entry, plus a clone of the raw path. Now ASCII and `is_nfc_quick` paths are not normalized or copied, and the raw spelling is kept only for the rare path that NFC changed (`Option<Box<str>>`, two words).
- `build` sort: `split('/')` comparison replaced by a byte comparison with `/` mapped below every other byte (a unit test compares it with the segment-wise order over all strings of up to 5 chars of a nasty alphabet), run as a stable parallel sort on native. No per-Entry sort key is stored: finding the first differing byte of two paths is cheaper than building and holding a key per Entry.
- `build` memory: the `kept` Vec is gone (collisions are compacted in place), names are written straight into the output (no `names` copy), the output is allocated once at its final size and the paths are dropped before the Folded names are computed.
- Transform at build: names that are plain ASCII skip the Transform only for IDs on an allowlist of Transforms checked by hand to leave ASCII alone (`und-t-und-latn-d0-ascii`, accent folding, and `und-t-d0-hwidth`; a unit test checks the claim). A Transform cannot be probed for this: `und-pinyin-t-s0-npinyin` rewrites `ma3` and `es-419-fonipa-t-es-fonipa` rewrites `ss`, so any other ID is applied to every name (tests in `tests/transform.rs`). The names that do need the Transform are folded in parallel on native (each worker thread has its own Transform, they are not `Send`), and the Folded blob is written straight into the output. The 10M accent-folding build went from 29 min to 41 s; what is left is the roughly 7% non-ASCII names at about 150 us each across 14 threads.
- Load: case folding and the Transform fold share one chunked name mapper. It first plans (per name, the output length; only names whose output is not a plain copy, i.e. non-ASCII, go through a small side string), then writes every chunk into one buffer sized once, in parallel on native. ASCII names are lowercased in place with no allocation. Kind and flag columns no longer build an intermediate `Vec<Option<_>>`. The per-Entry `case_fold` allocation was most of the 8.8 s.

What was not done:

- Borrowing columns from the mmap. The format has no alignment guarantee (the header has a variable-length Transform ID and the columns are packed back to back), and `Index` owns its columns, so zero-copy needs an alignment-padded format (a format version bump) and an `Index<'a>`/owning-map redesign. `Index::load` still copies, but `Index::open` drops the map right after, so the resident set after the load ("kept") is the same as before. With the single sized buffer the Transform Index no longer keeps more than before (135 / 139 MB at 1M, 1,365 / 1,394 MB at 10M). The plain Index holds about 2-3% more after the load than before (913 / 938 MB at 10M): the side strings of the non-ASCII names, freed into the worker threads' allocation arenas rather than returned to the system.
- Peak `Index::open` memory is not lower (plain 1,420 / 1,484 MB at 10M): the map's pages and the columns are both resident at the peak, and the plan's side strings sit on top of that.

## Search under wasm, single-threaded (ticket local-index-core/12; target 100-300 ms at 10M)

- Date: 2026-11-19
- Runtime: Node v26.13.0 (V8) running the `wasm32-wasip1` build through its built-in WASI (`scripts/wasm-runner.mjs`), not a browser and not wasmtime. Same machine and caveats as above (Intel Core Ultra 5 235U, not idle, treat as about +-20%).
- Build: `--release --no-default-features`, so the engine scans sequentially (`ScanMode::Sequential`). The Index (532 MB, 10,000,000 synthetic Entries, same generator as the native bench) is written natively and loaded from bytes in wasm: `Index::load` took 29 s under wasm (23 s natively). 10M fits in the wasm32 4 GB address space.
- Harness: `crates/locate64-core/examples/wasm_bench.rs` (`gen` then `run`; see its header). Each Query is run once to warm up, then 3 timed `count_with` runs; the table gives the median.
- Native single thread is the same example built natively with `RAYON_NUM_THREADS=1`.

| Query | Hits | wasm | wasm + simd128 | native, 1 thread | Target 100-300 ms |
|---|---|---|---|---|---|
| substring `report` | 652,361 | 1.5 s | 1.0 s | 0.79 s | missed |
| substring `holiday_Éclair` (no Hits) | 0 | 1.0 s | 0.91 s | 0.78 s | missed |
| glob `IMG*.jpg` | 41,428 | 3.1 s | 2.7 s | 2.3 s | missed |
| regex `^(IMG\|Screenshot)[_-]\d{4}` | 496,453 | 1.8 s | 1.3 s | 1.3 s | missed |
| modifiers `ext:jpg size:>10M modified:>2018-01 -backup type:file` | 562,993 | 1.5 s | 1.4 s | 1.1 s | missed |
| modifier `path:Photos draft` | 286,319 | 38 s | 35 s | 30 s | missed |

After ticket local-index-core/13 (name-blob scan), same machine, harness, Index (regenerated, same generator) and Node; load average about 8-15. Median of 3 timed runs; this run used the shared Query list, so the last two rows are the shared list's text (`ext:jpg,png ...`, `/Photos /projects draft`), not the ones of the table above:

| Query | Hits | wasm | wasm + simd128 | Before (wasm / + simd128) | Target 100-300 ms |
|---|---|---|---|---|---|
| substring `report` | 652,361 | 279 ms | 118 ms | 1.5 s / 1.0 s | met (in range; simd128 at the low end) |
| substring `holiday_Éclair` (no Hits) | 0 | 44 ms | 24 ms | 1.0 s / 0.91 s | met |
| glob `IMG*.jpg` | 41,428 | 151 ms | 123 ms | 3.1 s / 2.7 s | met |
| regex `^(IMG\|Screenshot)[_-]\d{4}` | 496,453 | 628 ms | 612 ms | 1.8 s / 1.3 s | **missed** (no literal prefilter) |
| modifiers `ext:jpg,png size:>10M modified:>2018-01 -backup type:file` | 1,126,899 | 604 ms | 425 ms | 1.5 s / 1.4 s (with `ext:jpg`, 562,993 Hits) | **missed** |
| path `/Photos /projects draft` | 121,281 | 1.3 s | 1.4 s | 38 s / 35 s (with `path:Photos draft`) | **missed** (before ticket 15; see "Path matching cost") |

So the substring and glob Queries now sit inside the 100-300 ms wasm target on a single thread, as ADR-0003 estimated; regex, modifier-heavy and path Queries do not, and for those the remaining gap needs the regex prefilter, the path-matching work of ticket 15 (done natively, not re-measured under wasm) and/or Web Workers in the web client. `Index::load` took 12-13 s (it was 29 s on the first run; the machine was less loaded).

Reading the first table (before ticket 13):

- The target is **not met**: plain Queries take 1.0-1.8 s at 10M in wasm, about 3.3-6x over the 300 ms upper bound (10-18x over 100 ms). Wasm is about 1.2-1.9x slower than the same single thread natively, so the gap is mostly the single thread, not wasm: natively one thread takes 0.8-1.3 s too, and the 10M native figures above (115-150 ms) need 14 threads. 100-300 ms in the browser means the follow-up scan work (whole-blob `memmem` prefilter, Folded-name `memmem`, glob prefilter) and/or Web Workers over disjoint scan ranges, not a different wasm setup. Extrapolating linearly: 1M Entries is about 0.1-0.2 s in wasm (measured at 1M without simd128: substring 113 ms, regex 157 ms).
- Two Queries of the first table matched nothing, so those rows timed a scan with no Hits. `ext:jpg|png` was a query mistake: `ext:` takes commas (`ext:jpg,png`). `Photos projects/ draft` has two plain terms, which are name terms ANDed on the same name, and no name contains both. Both now live in one shared list (`benches/synthetic/mod.rs`) used by the native bench and the wasm example: `ext:jpg,png ...` and the path Query `/Photos /projects draft`. The wasm table above was measured with `ext:jpg` and `path:Photos draft`, so its last two rows are not the shared list's text.
- `path:` is a hot spot, not a wasm problem: about 3 us per Entry natively on one thread, 30 s at 10M. Whatever builds the full path for each Entry is far slower than the name scan. Fixed natively by ticket 15 (see "Path matching cost"); the wasm figure above is from before it.
- 4 GB is not a limit at this size: 532 MB of bytes plus the loaded Index fit.

### SIMD in the browser

- wasm `simd128` is supported by current Chrome, Firefox and Safari (from memory of the support tables, not re-checked here) and by Node/V8 (used for the numbers above). It is **not** on by default in rustc's wasm32 targets: it is enabled with `RUSTFLAGS="-C target-feature=+simd128"`. A binary built that way fails to validate in an engine without SIMD, so shipping it needs a feature-detected fallback (load the non-SIMD build if `WebAssembly.validate` on a SIMD probe module fails).
- `memchr` 2.8.3 has a `wasm32` `simd128` path (packed-pair `memmem` prefilter and `memchr`), compiled in only when `target_feature = "simd128"` is set at build time. There is no runtime detection on wasm. So the "wasm + simd128" column is the build where `memmem` is vectorized; the plain column uses memchr's scalar/SWAR fallback.
- Effect measured here: substring 1.5 s -> 1.0 s, regex 1.8 s -> 1.3 s, modifiers 7%, glob 13%. Regex and glob are mostly not `memmem`, which is why they gain less.

### wasm binary size of a minimal consumer

A `cdylib` for `wasm32-unknown-unknown` that depends on `locate64-core` with `default-features = false` and exports one function: load an Index from bytes, parse a Query, `count_with`. Profile: `--release`, `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`; no `wasm-opt`, no gzip.

| | size |
|---|---|
| with Transform (ICU4X transliterator, compiled data) | 3.23 MB (3,225,186 bytes) |
| without Transform (ICU4X removed, `transform_for_id` returns `None`) | 1.05 MB (1,053,110 bytes) |

So the Transform costs about 2.2 MB. The rest is `regex`, `globset`, Unicode tables and the engine. `icu_experimental`'s only data feature is `compiled_data`, which pulls all of its data (`default-features = false` cannot select just the transliterator rules the accent-folding Transform needs), so trimming it needs ICU4X's data-slicing (`icu4x-datagen` with a custom data crate), not a feature flag. The "without" figure was measured on a scratch copy of the core with the ICU dependencies removed; the repository has no feature for building without the Transform yet.

### Running the wasm tests and benchmark

```
rustup target add wasm32-wasip1        # needs Node 22+ on PATH; no wasmtime
cargo test -p locate64-core --no-default-features --target wasm32-wasip1
```

`.cargo/config.toml` makes `scripts/wasm-runner.mjs` (Node's WASI) the runner for that target. The runner preopens the crate directory (or `$LOCATE64_WASM_PREOPEN`) as `/` with read and write access for the guest; that is not a sandbox. Panics abort on wasip1, so the first failing test stops the crate's one integration test binary and later tests in it do not run. To regenerate the committed Index fixtures that the wasm test loads: `LOCATE64_REGENERATE_FIXTURES=1 cargo test -p locate64-core --test integration wasm_fixture::`.

## Folder size pass at 10M Entries (ticket folder-size/07; native target 20-50 ms)

The pass (`derive_folder_totals`, one backwards sweep over the parent, kind and size columns) runs on every `Index::load` and on every `Index::open` that misses the Folder size cache (ticket 06), and always under wasm. The benches time it alone: load the Index once, then re-run the pass over its columns through the `#[doc(hidden)] Index::folder_size_pass_for_bench` hook. The timed body is exactly `derive_folder_totals`, including its allocation of the totals (a 160 MB vector, 16 bytes per Entry, when this was first measured; since ticket folder-size/13 about 6 MB, for directories only), as a load does. The result is dropped outside the timed region (criterion `iter_with_large_drop`; the wasm example keeps each result until after the timing), because a load does not free it.

- Date: 2026-11-19
- CPU: Intel Core Ultra 5 235U, 14 hardware threads, 30 GB RAM. The pass is single-threaded in every build (no rayon), so thread count does not matter. Load average 2-4 from other apps: noisy, about +-20%.
- Index: the same 10,000,000 synthetic Entries as the search benches (about 1 in 40 a directory, up to 9 levels deep).
- Native: `--release`, criterion's **full configuration** (20 samples, 10 s; not `-- --quick`).
- Wasm: `wasm32-wasip1`, `--release --no-default-features`, Node v26.13.0 (V8) via `scripts/wasm-runner.mjs`; best and median of 5 runs after `Index::load`. Not a browser.

| Build (before ticket folder-size/13, quiet machine) | Pass at 10M Entries | Against the native target of 20-50 ms |
|---|---|---|
| native | 90 ms (criterion 88-93 ms; the example built natively, one thread: min 86 ms, median 92 ms) | **missed**, about 2-4.5x over |
| wasm | median 30.6 ms (min 29.6 ms) | measured against the native target: inside it |
| wasm + simd128 | median 30.7 ms (min 30.3 ms) | measured against the native target: inside it |

The 20-50 ms target is for native only; the wasm figures are given against it for reference. Ticket 06's cache avoids the pass natively for a local Index, so the miss matters for the first open after an Update and for Synced and Export loads.

### Why native was slower than wasm, and the fix (ticket folder-size/13, measured 2026-11-21)

`perf` is not installed here, so the cause was measured by timing the pass in one process (10M Entries, release, load average about 7, so everything is slower than the quiet-machine numbers above):

| Variant | Time |
|---|---|
| fresh `vec![FolderTotals::default(); n]` + pass (the old pass, 3 runs) | 172-174 ms |
| `vec![default; n]` alone (160 MB: allocate, write, page-fault) | 124 ms |
| the sweep alone over a buffer already faulted in and re-zeroed | 58-59 ms |
| `alloc_zeroed` + sweep | 217 ms (worse: the OS maps zero pages lazily, so the sweep takes the page faults) |

So about 70% of the old native pass was the 160 MB of fresh memory, not the sweep; that confirms the hypothesis. `alloc_zeroed` does not help, as the sweep touches every page anyway. Wasm linear memory is already mapped after the first run, which is why it was fast.

The fix shrinks the totals instead: totals are kept for directories only (about 1 Entry in 40; a file's totals are always zero), 4 MB at 10M Entries, with a rank index (one bit per Entry plus a count per 64 Entries, 1.9 MB) from an Entry position to its directory's slot. The sweep also sums each run of Entries that share a parent (siblings are adjacent in path order) in registers and adds it to the parent once. `Index::load` now rejects an Index whose parent is not a directory (the builder never produces one). The Folder size cache format is unchanged (one row per directory); a cache whose row count does not match is a miss.

Measured the same way (criterion, full configuration, 10M Entries, same noisy machine, load average 8-10):

| Step | Native pass |
|---|---|
| before (old pass, same session) | 195 ms (criterion 187-204 ms) |
| totals for directories only | 93-99 ms |
| plus batching runs of siblings and a byte-wise rank build | **42.6 ms (criterion 41.2-44.0 ms)**: inside the 20-50 ms target |

Wasm (`wasm_bench run`, best and median of 5, same session and load, average 6-7): old pass min 63.4 ms, median 64.3 ms (second run 64.2 / 73.8 ms); new pass min 59.0-62.0 ms, median 59.7-63.0 ms. No regression. Both are about twice the 30 ms recorded above on a quiet machine; that is today's load, not the change.

(An earlier run of this section timed a second sweep over the totals and the drop of the vector as well: native 110 ms, wasm 48-50 ms. Those numbers are superseded.)

How to run:

```
# Native
cargo bench -p locate64-core --bench folder_size          # add -- --quick for a rough pass

# Wasm (needs the wasm32-wasip1 target and Node 22+; see "Running the wasm tests and benchmark")
cargo run --release -p locate64-core --example wasm_bench -- gen 10000000 /tmp/ten-million.l64
LOCATE64_WASM_PREOPEN=/tmp cargo run --release -p locate64-core --example wasm_bench \
    --target wasm32-wasip1 --no-default-features -- run /ten-million.l64
# the `folder_size_pass` line comes first, before the search Queries
# add RUSTFLAGS="-C target-feature=+simd128" for the simd128 build
```

The pass is built and exercised for wasm32 by every `Index::load` in the existing wasm32-wasip1 test suite.

## Export and sync at 10M Entries (ticket export-sync/11)

Three scenarios over the same synthetic tree as the other benches (10,000,000 Entries, about 47 bytes of Export record per Entry): (a) the Server's cost of an Export, `Index::export` and `Export::chunk`; (b) a client's sync after a 1% change; (c) assembling and loading a Synced index from an in-memory Chunk store (`SyncedIndex::assemble`), natively, in wasm under Node and in a real headless Chromium. They also set the default Export cache cap (below) and the browser memory budget (below).

How to run (every command keeps its data in `/tmp`; the 10M run needs about 4-6 GB of RAM, see the peaks below):

```
# (a) Export build + chunking, natively. LOCATE64_BENCH_TRANSFORM=1 adds the Folded-name stream.
#     LOCATE64_BENCH_INDEX keeps the Index in a file (the first run writes it and stops, later runs
#     open it through a memory map, so the resident set at the start is the Index like the Server's).
#     LOCATE64_BENCH_PACK writes the Chunk list and Chunks to one file for (c).
LOCATE64_BENCH_ENTRIES=10000000 LOCATE64_BENCH_INDEX=/tmp/x/ten-million.l64 \
    LOCATE64_BENCH_PACK=/tmp/x/ten-million.pack cargo bench -p locate64-core --bench export_sync   # twice
# (b) sync after a 1% change (three kinds, see below), against an in-memory Server
LOCATE64_BENCH_STEP=delta LOCATE64_BENCH_ENTRIES=10000000 cargo bench -p locate64-core --bench export_sync
# (c) native, in a fresh process from the pack
cargo run --release -p locate64-core --example sync_bench -- /tmp/x/ten-million.pack
# (c) wasm32-wasip1 under Node (Node 22+; the runner prints Node's peak RSS and the wasm linear memory)
LOCATE64_WASM_PREOPEN=/tmp/x LOCATE64_WASM_REPORT_RSS=1 cargo run --release -p locate64-core \
    --example sync_bench --target wasm32-wasip1 --no-default-features -- /ten-million.pack
# (c) the browser: the app's wasm build (wasm32-unknown-unknown) in a Web Worker of headless Chrome/Chromium
sh scripts/build-wasm.sh && node web/tests/browser/sync-bench.mjs /tmp/x/ten-million.pack
```

With no `--bench` flag (`cargo test --all-targets`) the bench runs a 2,000-Entry smoke size; none of this runs in the normal test suite (`test = false`, and the example and script are only run by hand).

- Date: 2026-12-03; Intel Core Ultra 5 235U, 14 threads, 30 GB RAM; `--release`. The machine was **not idle** (load average 4.6-5.5 from a browser and an editor): +-20% noise on times.
- Peak memory: natively the resident-set high-water mark from `/proc/self/status` (`VmHWM`, reset before each step; "+N MB" is what a step adds over the resident set at its start, which understates a step that reuses memory the step before freed, so use the "peak RSS" lines). Under wasm, the wasm **linear memory** size at the end (it only grows, so it is the peak; freed memory stays in it) and, under Node, the Node process' `maxRSS`. In Chromium: the linear memory, and the renderer process' `VmHWM` read from `/proc` after the run (the renderer that held the 3-4 GB; the other processes are the browser itself and idle renderers of about 100 MB).
- **Node is not a browser.** The Node numbers (V8 under WASI, `wasm32-wasip1`) are kept for comparison with the other wasm benchmarks. The browser numbers come from Chrome/Chromium 159 (headless, a throwaway profile, driven through the DevTools protocol by `web/tests/browser/sync-bench.mjs`), running the same `locate64-wasm` module the web app ships, in a dedicated Worker like the app's. Other browsers (Firefox, Safari, mobile) were **not measured**.
- Run at 1M first (24 MB stored, 293 MiB of wasm memory) and extrapolated linearly before running 10M.

### (a) Export build + chunking, natively, 10M Entries

Fresh process, the Index opened from a file through a memory map (like the Server); the Rule set is the Admin's (everything). Two runs agree within 10%; one shown.

| Step | Time | Notes |
|---|---|---|
| `Index::export` | 1.6-1.8 s | 472.3 MB main stream (47.2 B/Entry); +900 MB resident (the body and its copy with the header) |
| cutting the main stream (gear hash) | 0.2 s | 6,317 Chunks, 73 KiB on average (target 64 KiB, min 16, max 256) |
| BLAKE3 of the Chunks | 0.15 s | pure Rust, no SIMD |
| zstd of the Chunks (`ruzstd`, Fastest) | 5.1 s | the cost of a build: 85% |
| `Export::chunk` (all of the three above plus `put`) | 5.8-6.2 s | **241.0 MB stored**, 51% of the plain size |
| Export + chunking | **about 8 s** | peak RSS **1,690 MB**, of which the Index is 790 MB |

With a Transform (accent folding; `LOCATE64_BENCH_TRANSFORM=1`): the Folded-name stream is 23.6 MB, the Export 6,618 Chunks and **248.7 MB stored**; export 2.4 s, chunking 6.4 s, peak RSS 2,180 MB (the Index itself 1,236 MB resident).

At 1M Entries: Export 0.25 s, chunking 0.6 s, 626 Chunks, 24.0 MB stored (24 bytes per Entry).

### (b) Sync after a 1% change, 10M Entries

An in-memory Server and client; the client has version 1 and syncs to version 2 through `sync()` (8 requests in flight, the real verify + store + assemble + load). "Fetched" is Chunks, stored bytes and plain bytes against the totals of version 2. Time is the whole `sync()`: no network is involved, so it is the client's CPU time, nearly all of it assembling and loading the 10M-Entry Index (the first sync from nothing takes 8.2 s).

| 1% change (100,000 Entries) | Chunks fetched | Stored bytes fetched | Plain bytes fetched | Time |
|---|---|---|---|---|
| `touch-runs`: mtime of 100 runs of 1,000 neighbouring Entries (a rescanned folder) | 251 of 6,317 (4.0%) | 9.8 of 241.0 MB (4.1%) | 19.2 of 472.3 MB | 6.3 s |
| `replace-runs`: in 100 runs, 49,600 files replaced by new names (and 49,600 removed) | 322 of 6,319 (5.1%) | 12.4 of 240.8 MB (5.1%) | 24.4 of 472.1 MB | 6.6 s |
| `touch-scattered`: the mtime of every 100th Entry | **6,318 of 6,318 (100%)** | **241.0 of 241.0 MB** | 472.3 MB | 8.2 s |

- The changed records themselves are 100,000 x 47 B = 4.7 MB plain. A clustered change costs about 4x that in plain bytes (each run touches one or two 73 KiB Chunks), 2x when compressed.
- **A change spread evenly over the path order defeats delta sync.** A Chunk holds about 1,500 records, so a touched Entry in every hundredth makes every Chunk new: the 1% costs a full download. Real Updates change files in clusters (a few folders), as the first two rows; but an Update that touches one Entry in every hundred (a script that rewrites a file in every directory, a timestamp that moves everywhere) is a full re-download. Nothing in the engine can help: the Chunks are cut by content, and every one of them changed.
- Version 2 is 6,317-6,319 Chunks in all three cases, so an unchanged Chunk is found by hash alone: the plan (`SyncPlan::new` + `missing`) takes under 10 ms.
- At 1M and 3M Entries the same rows give 18% / 8% (`touch-runs`), 22% / 11% (`replace-runs`) and 99.8% / 100% (`touch-scattered`) of the Chunks: the share of the Export a clustered change touches falls as the Export grows, because 100 runs of 1% of Entries touch about the same number of Chunks each.

### (c) Assembly + load of a 10M-Entry Synced index from an in-memory Chunk store

`SyncedIndex::assemble` over a `MemoryChunkStore` holding the Chunks (the pack read Chunk by Chunk, no second copy of the file), including decompressing and hash-verifying every Chunk. Plain Index and with a Transform (the Folded-name stream included).

| Where | Plain Index: time | memory | With a Transform: time | memory |
|---|---|---|---|---|
| native, fresh process | 5.3 s | peak RSS 3,022 MB | 6.4 s | peak RSS 3,256 MB |
| wasm32-wasip1 under **Node** v26.13.0 | 9.0 s | wasm memory **3,657 MiB**; Node peak RSS 3,307 MB | 13.4 s | wasm memory **3,995 MiB**; Node peak RSS 3,965 MB |
| **Chrome/Chromium 159, headless**, Web Worker, the app's wasm build, Chunks in a JS `Map` | 11.0 s | wasm memory **3,698 MiB**; renderer peak RSS **3,369 MiB** | 12.9 s | wasm memory **3,951 MiB**; renderer peak RSS **3,954 MiB** |

- **10M Entries fits the 4 GiB (4,096 MiB) wasm limit, but only just**: 90% of it for a plain Index, **96.5% with a Transform**. The cost is about 390 bytes per Entry (plain) and 415 (Transform) of wasm memory at the peak, so the limit is reached at about **11M Entries (plain) or 10.3M (with a Transform)**. That is an extrapolation: nothing above 10M was run.
- The memory is the peak during assembly: the 241-249 MB of stored Chunks, the decompressed 472 MB main stream, one pending record per Entry in the builder that turns the stream into an Index (the largest part), the Index file bytes (532-764 MB) and the loaded Index. Freed memory is not returned to the wasm linear memory, so the peak is also what the tab keeps for as long as it lives. The kept Index is much smaller (about 0.9-1.4 GB natively).
- The Chunk store in the Chromium run is a JS `Map` over one fetched `ArrayBuffer` (231-238 MiB), the engine's synchronous `Backend`; the real OPFS store reads each Chunk from disk instead and keeps no copy of the Chunks in memory, so the real browser peak is at most this one plus the OPFS handles' buffers.
- The wasm run was single-threaded and without SIMD (`simd128` was not enabled); times are 1.7-2x the native ones.
- Not measured: Firefox and Safari, mobile browsers (which fail well before 4 GiB), a wasm build with `simd128`, a 10M run through the real OPFS store.

### Finding: assembling a Synced index with Folded names was quadratic

The first run of (c) with a Transform did not finish: 200,000 Entries took **90.7 s** to assemble, against 0.14 s without a Transform. `IndexBuilder::build` revalidated the whole name blob as UTF-8 (`utf8(&out[..])`) once per Entry when Folded names were supplied. The call is hoisted out of the loop in this ticket (`index.rs`, two lines; 200,000 Entries now take 0.14 s, 10M 6.4 s, as above). No test pins it (a timing test would be flaky): the 10M Transform run above is the check.

### Default Export cache cap: 2 GiB (was 256 MiB)

`export_cache_bytes` counts the stored Chunk bytes of the retained Exports summed over Rule sets and over each Rule set's retained versions (default 3), a Chunk two versions share counting twice (`exports.rs`). One Rule set's Export of a 10M-Entry Database is 241-249 MB stored, so counted over three versions about **0.75 GB**; of a 1M-Entry Database 24 MB, **72 MB**. The old 256 MiB cap was below one 10M Database's retained Exports: every build of another Rule set would have evicted all the others and each request would have rebuilt (8 s of CPU and 1.7 GB of memory for a 10M Export). The default is now **2 GiB**: it keeps the Exports of about 2-3 Rule sets of a 10M-Entry Database (a restricted Rule set's Export is smaller, as it holds a subset), or about 28 Rule sets of a 1M-Entry one, and it bounds the disk at a figure a NAS has (the thumbnail cache's default is 1 GB). The real disk use is lower than the counted figure: versions share their unchanged Chunks (95% of them after a clustered 1% change). A deployment with many restricted Rule sets over big Databases raises it with `LOCATE64_EXPORT_CACHE_BYTES`; the metrics show the counted bytes and the evictions (`export_cache`). One Export larger than the cap still stays. A build of a 10M-Entry Export holds about 1 GB more than the Index while it runs (see (a)); builds of different Rule sets run concurrently.

### Not done

- No per-step wasm timings of the parts of the assembly (stream read, builder, load): the numbers are the whole `assemble`.
- Scenario (b), the 1% delta sync, was measured natively only, not in wasm: its time is dominated by assembly, which (c) measures in wasm.
- The 1% change of (b) is synthetic. The three kinds bracket what a real Update does, and the clustered ones sit near what it would look like for edited folders, but no real nightly Update of a real file tree was measured.
- Server HTTP, OPFS and network time are not in these numbers: the Server and the store are in memory.
