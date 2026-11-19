# Benchmarks

Not pass/fail. `cargo test` never runs the heavy runs: both benches are `test = false`, and when `cargo test --all-targets` still invokes them (criterion's test mode, no `--bench` flag) they fall back to a tiny smoke size. Criterion, pinned `=0.8.2`.

```
cargo bench -p locate64-core --bench search   # LOCATE64_BENCH_ENTRIES (default 10_000_000)
cargo bench -p locate64-core --bench update   # LOCATE64_BENCH_FILES   (default 200_000)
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
- The path Query got faster as a side effect (4.6 s to 0.3 s) because its plain term `draft` is now prefiltered; the path terms themselves still build every candidate's full path. Ticket 15.

What is still over 100 ms, and why:

- Regex: no literal prefilter. The Index is searched with the case-insensitive regex on the exact name, one `is_match` per Entry (about 65 ns single-threaded). A required-literal prefilter would need `regex-syntax` literal extraction and case variants; not done here.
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

## Update throughput

200,000 empty files in directories of 100, nested 4 deep, written to a temp directory (page cache warm, tmpfs-backed `/tmp` on this machine), one Root, no Transform:

| | time | throughput |
|---|---|---|
| `update()` on 200k files, `--quick` | about 2.1-2.3 s | about 87,000 Entries/s |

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
| path `/Photos /projects draft` | 121,281 | 1.3 s | 1.4 s | 38 s / 35 s (with `path:Photos draft`) | **missed** (path matching, ticket 15) |

So the substring and glob Queries now sit inside the 100-300 ms wasm target on a single thread, as ADR-0003 estimated; regex, modifier-heavy and path Queries do not, and for those the remaining gap needs the regex prefilter, the path ticket and/or Web Workers in the web client. `Index::load` took 12-13 s (it was 29 s on the first run; the machine was less loaded).

Reading the first table (before ticket 13):

- The target is **not met**: plain Queries take 1.0-1.8 s at 10M in wasm, about 3.3-6x over the 300 ms upper bound (10-18x over 100 ms). Wasm is about 1.2-1.9x slower than the same single thread natively, so the gap is mostly the single thread, not wasm: natively one thread takes 0.8-1.3 s too, and the 10M native figures above (115-150 ms) need 14 threads. 100-300 ms in the browser means the follow-up scan work (whole-blob `memmem` prefilter, Folded-name `memmem`, glob prefilter) and/or Web Workers over disjoint scan ranges, not a different wasm setup. Extrapolating linearly: 1M Entries is about 0.1-0.2 s in wasm (measured at 1M without simd128: substring 113 ms, regex 157 ms).
- Two Queries of the first table matched nothing, so those rows timed a scan with no Hits. `ext:jpg|png` was a query mistake: `ext:` takes commas (`ext:jpg,png`). `Photos projects/ draft` has two plain terms, which are name terms ANDed on the same name, and no name contains both. Both now live in one shared list (`benches/synthetic/mod.rs`) used by the native bench and the wasm example: `ext:jpg,png ...` and the path Query `/Photos /projects draft`. The wasm table above was measured with `ext:jpg` and `path:Photos draft`, so its last two rows are not the shared list's text.
- `path:` is a hot spot, not a wasm problem: about 3 us per Entry natively on one thread, 30 s at 10M. Whatever builds the full path for each Entry is far slower than the name scan. Follow-up needed.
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

`.cargo/config.toml` makes `scripts/wasm-runner.mjs` (Node's WASI) the runner for that target. The runner preopens the crate directory (or `$LOCATE64_WASM_PREOPEN`) as `/` with read and write access for the guest; that is not a sandbox. Panics abort on wasip1, so the first failing test stops that test binary and later tests in it do not run. To regenerate the committed Index fixtures that the wasm test loads: `LOCATE64_REGENERATE_FIXTURES=1 cargo test -p locate64-core --test wasm_fixture`.
