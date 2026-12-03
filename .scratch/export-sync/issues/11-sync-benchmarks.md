# 11: Export and sync benchmarks

**What to build:** Benchmarks (not pass/fail) for Export build + chunking of 10M synthetic Entries, sync of a 1% change, and wasm assembly + load of a 10M-Entry Synced index from an in-memory store, recording peak memory. Use the results to set the default Export cache cap (design.md §8) and note the browser memory budget in the spec.

**Blocked by:** 06, 10

**Status:** done

- [x] Benchmarks recorded for the three scenarios, natively and in wasm where applicable
- [x] Default Export cache cap chosen and documented from the results
- [x] Browser peak memory for assembling 10M Entries recorded

## Comments

- 2026-12-03, implementer:
  Results are in `docs/benchmarks.md`, "Export and sync at 10M Entries", with the commands. Run 2026-12-03 on a busy machine (+-20% on times).

  - (a) Native, 10M Entries: Export 1.6-1.8 s, 472 MB main stream, 6,317 Chunks, 241 MB stored (51%), chunking 5.8-6.2 s (zstd is 85% of it), peak RSS 1.69 GB (2.18 GB with a Transform).
  - (b) 1% change (100k Entries): clustered changes fetch 4.0-5.1% of the Chunks (9.8-12.4 MB stored of 241), 6.3-6.6 s client time. **A change spread over the path order (every 100th Entry) fetches 100% of the Chunks.**
  - (c) Assembly at 10M: native 5.3 s / 3.0 GB peak; wasm under Node 9.0 s / 3,657 MiB wasm memory; real headless Chromium 159, in a Worker: 11.0 s / 3,698 MiB wasm memory, renderer peak RSS 3,369 MiB. With a Transform: 3,951 MiB (96.5% of the 4 GiB limit). 10M fits but only just; the limit is at about 11M (10.3M with a Transform), extrapolated. Node is not a browser; Firefox, Safari and mobile are not measured.
  - Finding fixed on the way: assembling with Folded names was quadratic (200k Entries 90.7 s -> 0.14 s), two lines in `index.rs`, outside the strict scope of this ticket.
  - Default Export cache cap raised from 256 MiB to 2 GiB (test-first in `audit.rs`; `lib.rs`, `seed.rs`; design.md §8, deployment.md, spec).
