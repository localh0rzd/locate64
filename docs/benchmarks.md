# Benchmarks

Benchmarks are Criterion 0.8.2 except `build_load`, which times individual
steps. Regular tests skip them; `cargo test --all-targets` uses smoke-sized
inputs.

```
cargo bench -p locate64-core --bench search       # LOCATE64_BENCH_ENTRIES (default 10_000_000)
cargo bench -p locate64-core --bench update       # LOCATE64_BENCH_FILES   (default 200_000)
cargo bench -p locate64-core --bench build_load   # LOCATE64_BENCH_ENTRIES (default 1_000_000), LOCATE64_BENCH_TRANSFORM=1
cargo bench -p locate64-core --bench folder_size  # LOCATE64_BENCH_ENTRIES (default 10_000_000); the wasm run is below
cargo bench -p locate64-core --bench export_sync  # LOCATE64_BENCH_ENTRIES (default 1_000_000), _STEP=delta, _TRANSFORM=1; see "Export and sync" below
```

Add `-- --quick` for a fast, rougher pass (used for the numbers below).

## Search over 10M Entries (ADR-0003 target: < 100 ms natively)

Measured 2026-11-19 on an Intel Core Ultra 5 235U (14 threads, 30 GB RAM),
release build and `--quick`. The machine was busy (load 6–15); timings vary
about ±20%. The deterministic 10M synthetic tree has about 1 directory per 40
Entries, depth up to 9, names of 8–30 bytes and some non-ASCII names. Count
uses `count_with`; top 100 is Ranked `search_with_options(limit=100)`. The
initial build/load took 105 s plain and 1,700 s with a Transform.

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

Name and extension literals now prefilter the name blob with `memmem` and a
candidate bitmap, with a second pass for Folded names when applicable. Globs
use their longest literal. Full matching still verifies each candidate.
Regex and path costs improved further in the next two sections.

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

Path-dependent terms now run after cheaper name and column checks. Paths are
built lazily, iteratively and in one pre-sized buffer. Results are unchanged.
Native plain Index, `--quick`, same machine (±20%); baseline HEAD 340cd85.

Single thread (`RAYON_NUM_THREADS=1`, 1M Entries), the per-Entry cost the ticket names:

| Query | step | before | after | speedup |
|---|---|---|---|---|
| `path:Photos` (path built for every Entry) | count | 1.76 s (1.76 us/Entry) | 129 ms (0.13 us/Entry) | 13.6x |
| `path:Photos` | top 100 | 1.78 s | 173 ms | 10x |
| `/Photos /projects draft` | count | 152 ms | 20.8 ms | 7.3x |
| `/Photos /projects draft` | top 100 | 124 ms | 31 ms | 4.0x |
| `path:Photos draft` | count | 137 ms | 23.4 ms | 5.8x |
| `path:Photos draft` | top 100 | 155 ms | 24.7 ms | 6.3x |

`path:Photos` builds every Entry’s path and isolates the path-building cost.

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

Regex required literals are extracted with `regex-syntax`, case-folded and
trimmed to avoid NFC boundary false negatives. The prefilter applies to
positive ANDed name regexes with at most eight required alternatives.
Cheap column operands run first, then names, then paths. Folded-name columns
are loaded only when a term needs them. Candidate mapping uses galloping
search and `find_iter`. Equivalence tests verify matching and ordering.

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

Additional column bitmaps slowed matching (10M plain modifier count 29–36 ms
versus 44–45 ms; top 100 39–43 versus 54–56 ms) and were removed.
Bounded top-N selection retains the best candidates per scan range; queries
without ranking terms also skip per-Hit rank calculation.

Reproduce the following best-of-15 results (10M Entries, 14 threads):

```sh
LOCATE64_BENCH_ENTRIES=10000000 LOCATE64_BENCH_REPS=15 \
  cargo run --release -p locate64-core --example best_of -- '<Query>;<Query>'
```

Set `LOCATE64_BENCH_TRANSFORM=1` for the Transform Index. The machine was
loaded (23–26); the earlier Criterion values are means, these are minima.

Final, 10M Entries, best of 15, two runs each (ms):

| Index | Query | count | top 100 | Target < 100 ms |
|---|---|---|---|---|
| plain | regex `^(IMG\|Screenshot)[_-]\d{4}` | 27 / 27 | 30 / 29 | met |
| plain | modifiers `ext:jpg,png size:>10M modified:>2018-01 -backup type:file` | 31 / 34 | 38 / 43 | met |
| plain | `size:>10M modified:>2018-01 type:file` (7.2M Hits, no name probe) | 59 / 59 | 69 / 72 | met |
| Transform | regex | 28 / 27 | 33 / 32 | met |
| Transform | modifiers | 46 / 42 | 62 / 51 | met |
| Transform | `size:>10M modified:>2018-01 type:file` | 60 / 58 | 78 / 65 | met |

Before skipping the rank walk, the last query’s top 100 took 107–112 ms.
All rows now meet the target in this best-of run; the higher earlier Criterion
results were obtained under varying load and are not directly comparable.

## Update throughput

200,000 empty files in directories of 100, nested 4 deep, written to a temp directory (page cache warm, tmpfs-backed `/tmp` on this machine), one Root, no Transform:

| | time | throughput |
|---|---|---|
| `update()` on 200k files, `--quick` | about 2.1-2.3 s | about 87,000 Entries/s |

## Build and load cost (ticket local-index-core/14)

`build_load` times `IndexBuilder::add`, `build` and `Index::open` in a fresh
process. Peak memory is Linux RSS high-water mark minus the input allocation.
2026-11-19, same machine, release; baseline HEAD 30bf38d (±20% timing noise).
About 7% of names need a Transform.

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

ASCII and already-NFC paths avoid unnecessary copies; stable parallel byte
sorting, in-place compaction and direct output writes reduce build cost.
Accent folding and the allowlisted half-width Transform skip unchanged ASCII
names; other Transforms run for every name. Transform and case-folded name
columns are generated into pre-sized buffers in parallel on native.

`Index::open` still copies packed columns from the mmap, which is dropped
after loading. Peak RSS remains comparable; zero-copy would require a new
aligned format and an owning-map redesign.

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

Name-blob prefiltering met the substring and glob WASM targets. Regex,
modifier and path queries were still slower; subsequent native regex/path
optimizations were not re-measured here. WASM `Index::load` improved from
29 s to 12–13 s. The last two historical query texts and Hit counts differ,
so compare them with care; the shared list now uses the corrected forms.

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

`derive_folder_totals` runs when loading an Index or missing its native cache.
The benchmark times that single backwards sweep and its allocation, excluding
result deallocation.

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

Freshly allocated 160 MB accounted for about 70% of the old native pass.
The new pass stores directory-only totals (~4 MB at 10M Entries), a rank
index (~1.9 MB), and batches adjacent siblings. The cache format is unchanged.

Measured the same way (criterion, full configuration, 10M Entries, same noisy machine, load average 8-10):

| Step | Native pass |
|---|---|
| before (old pass, same session) | 195 ms (criterion 187-204 ms) |
| totals for directories only | 93-99 ms |
| plus batching runs of siblings and a byte-wise rank build | **42.6 ms (criterion 41.2-44.0 ms)**: inside the 20-50 ms target |

WASM on the same loaded machine improved from a median 64–74 ms to 60–63 ms.
The quieter earlier run was around 30 ms.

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

10M Entries (~47 bytes per Export record): native Export/chunking, 1% delta
sync, and assembling/loading in native, Node WASI and Chrome WASM. The run
requires about 4–6 GB of RAM. Use files under `/tmp`:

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

Measured 2026-12-03, same machine, release (load 4.6–5.5, ±20%). Native peak
RSS is Linux `VmHWM`; WASM reports linear memory high-water mark and Node
or Chromium renderer peak RSS. Browser test: Chromium 159, Web Worker,
app WASM build, in-memory Chunk store; other browsers were not measured.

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

A clustered 1% change fetches roughly 4–5% of stored data. A scattered
change touches every Chunk and forces a complete download. The hash-based
sync plan takes under 10 ms. At 1M/3M Entries, clustered changes touch 18%/8%
(`touch-runs`) or 22%/11% (`replace-runs`) of chunks; scattered changes
touch essentially all.

### (c) Assembly + load of a 10M-Entry Synced index from an in-memory Chunk store

`SyncedIndex::assemble` over a `MemoryChunkStore` holding the Chunks (the pack read Chunk by Chunk, no second copy of the file), including decompressing and hash-verifying every Chunk. Plain Index and with a Transform (the Folded-name stream included).

| Where | Plain Index: time | memory | With a Transform: time | memory |
|---|---|---|---|---|
| native, fresh process | 5.3 s | peak RSS 3,022 MB | 6.4 s | peak RSS 3,256 MB |
| wasm32-wasip1 under **Node** v26.13.0 | 9.0 s | wasm memory **3,657 MiB**; Node peak RSS 3,307 MB | 13.4 s | wasm memory **3,995 MiB**; Node peak RSS 3,965 MB |
| **Chrome/Chromium 159, headless**, Web Worker, the app's wasm build, Chunks in a JS `Map` | 11.0 s | wasm memory **3,698 MiB**; renderer peak RSS **3,369 MiB** | 12.9 s | wasm memory **3,951 MiB**; renderer peak RSS **3,954 MiB** |

10M Entries fits the 4 GiB WASM limit narrowly: 90% plain and 96.5% with a
Transform. Extrapolated limits are 11M and 10.3M respectively. Memory stays
allocated for the tab’s lifetime; the retained Index itself is about 0.9–1.4 GB
natively. Real OPFS avoids keeping the in-memory Chunk store. WASM was
single-threaded, without `simd128`.

### Finding: assembling a Synced index with Folded names was quadratic

Repeated UTF-8 validation made Folded-name assembly quadratic (90.7 s for
200k Entries). Validating once reduced it to 0.14 s; the 10M measurement
above verifies the fix.

### Default Export cache cap: 2 GiB (was 256 MiB)

`LOCATE64_EXPORT_CACHE_BYTES` defaults to 2 GiB and counts stored Chunk bytes
across Rule sets and retained versions (default 3). One 10M-Entry Rule set
counts ~0.75 GB and a 1M-Entry set ~72 MB. Unchanged Chunks are shared on
disk. Raise the cap for many Rule sets; `export_cache` metrics expose counted
bytes and evictions. One oversized Export remains cached.

### Not done

The delta tests use synthetic changes and native in-memory sync. Per-step
WASM assembly, HTTP/network, OPFS, mobile browsers, Firefox and Safari were
not measured.
