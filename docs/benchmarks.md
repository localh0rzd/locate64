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
| modifiers `ext:jpg,png size:>10M modified:>2018-01 -backup type:file` (re-run, see below) | 186 ms | 203 ms | missed |
| path terms `/Photos /projects draft` (re-run, see below) | 4.57 s | 5.0 s | missed |
| substring `report`, size descending, top 100 | | 129 ms | missed |

Re-run of the two corrected rows (10M Entries, `--quick`, 14 threads, later the same day): the original `ext:jpg|png` and `Photos projects/ draft` Queries matched nothing (see the wasm section for why), so their old numbers (142/149 ms and 135/126 ms) timed an empty scan and are replaced. The modifier row now has Hits and the path row now runs real path matching, which takes about 4.6 s at 10M: path Queries are far slower than name Queries (follow-up). That re-run was noisier than the rest (load average up to about 12, and criterion reported +26-38% on the modifier row against the previous run, which had no Hits), so read it as rough.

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

Reading it:

- The target is **not met**: plain Queries take 1.0-1.8 s at 10M in wasm, about 3.3-6x over the 300 ms upper bound (10-18x over 100 ms). Wasm is about 1.2-1.9x slower than the same single thread natively, so the gap is mostly the single thread, not wasm: natively one thread takes 0.8-1.3 s too, and the 10M native figures above (115-150 ms) need 14 threads. 100-300 ms in the browser means the follow-up scan work (whole-blob `memmem` prefilter, Folded-name `memmem`, glob prefilter) and/or Web Workers over disjoint chunks, not a different wasm setup. Extrapolating linearly: 1M Entries is about 0.1-0.2 s in wasm (measured at 1M without simd128: substring 113 ms, regex 157 ms).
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
