# ICU Transforms are applied at Update time into a Folded-name column

Matching across accents or scripts (`cafe` → `café`, `moskva` → `Москва`) uses an optional per-Database ICU Transform. It is applied once per Update into a separate Folded-name column, which a query term matches alongside the original name by default. Running the Transform at query time would mean transforming every name in a full scan, which breaks the 100 ms target. The cost: ~30–60% more Index data (in a separate, optional Chunk stream), and any change to the Transform requires a full Update.

## Consequences

ICU4X is the only ICU implementation that also builds for WASM. Its transliterator is still in `icu_experimental` (0.7.0 as of 2026-11-18) with an unstable API, and it selects transforms by BCP-47 T-extension locale (e.g. `und-t-und-latn-d0-ascii`) rather than legacy IDs like `Latin-ASCII`. It sits behind a core `Transform` trait with a pinned version. `Any-Latin`-style coverage and WASM data size must be verified before the transliteration preset ships.
