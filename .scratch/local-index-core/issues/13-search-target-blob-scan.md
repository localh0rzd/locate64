# 13: Meet the 10M < 100 ms search target with a name-blob scan

**What to build:** Ticket 11 parallelised the per-Entry match loop but missed the ADR-0003 target (≈165 ms substring, ≈580 ms glob, ≈960 ms regex over 10M Entries; see `docs/benchmarks.md`). Close the gap without an auxiliary index:
- One `memmem` `find_iter` over the whole case-folded name blob per chunk (chunks split at Entry boundaries), mapped back to Entries through the offsets column, rejecting matches that cross an Entry boundary and re-checking Roots against their last segment. Use it as a candidate bitmap for ANDed positive substring terms. Reviewer measured 3.7–6.6 ns/Entry single-thread.
- The same for the Folded-name column (today `term_matches_folded` allocates a `Vec<char>` per Entry, ≈470 ns/Entry).
- Glob: match over `&str`/bytes, and prefilter on the pattern's literal parts.
- Add a Transform (accent-folded) Index to the search benches.

Hits and their order stay identical (the ticket 11 equivalence test must keep passing).

**Blocked by:** 11, 12

**Status:** ready-for-agent

- [ ] Substring, glob, regex and modifier-heavy benches over 10M Entries recorded against < 100 ms
- [ ] Folded-name matching is a blob scan, benchmarked on a Transform Index
- [ ] Hits and order identical to before for all existing tests
- [ ] (Non-gating) Re-run `examples/wasm_bench` and record against the 100–300 ms wasm target from ticket 12 (1.0–1.8 s at 10M before this ticket); the remaining wasm gap likely needs Web Workers in the web client
