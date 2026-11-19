# 14: Cut Update and Index load cost

**What to build:** Reviewing ticket 11 showed that building and opening a large Index costs far more than searching it (1M Entries: `IndexBuilder::add` 3.7 s, `build` 10.3 s, `Index::load` 1.85 s; a Transform adds ≈360 µs/Entry to the build, ≈1 h at 10M). Every CLI search re-loads the Index, so the load time is user-facing. Fix the hot spots:
- `nfc` of the full path on every `add` (index.rs ~190): add an `is_nfc_quick` fast path.
- The build sort compares via `split('/')`: use a precomputed byte-mapped sort key; drop the per-Entry `raw.clone()`.
- `case_fold` per name at load (index.rs ~492, ~571): add an ASCII fast path; consider a parallel load on native.
- The Transform per name during build: cache or fast-path ASCII names that the Transform leaves unchanged.
- Builder peak memory (≈190 B/Entry, duplicated `kept` Vec, `out` with no capacity hint); `Index::load` copies columns while the bytes are alive. Borrow from the mmap where possible.

Add load-time and build-time benches alongside `benches/update.rs`. The Index format and the Hits stay unchanged.

**Blocked by:** 11

**Status:** done

- [x] Build and load benches at 1M and 10M Entries, with and without a Transform, recorded in `docs/benchmarks.md`
- [x] NFC, case-fold and Transform fast paths for ASCII names
- [x] Peak build memory reduced, measured (207 → 96 B/Entry); load copies only partly reduced: zero-copy borrowing from the mmap needs a format change (see `docs/benchmarks.md`)
- [x] All existing tests pass unchanged
