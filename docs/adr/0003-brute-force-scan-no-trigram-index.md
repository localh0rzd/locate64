# Search by scanning the name blob, not with a trigram index

Search is a multi-threaded SIMD substring scan over a contiguous name blob. At the 10M-Entry target this takes ~10–30 ms natively and ~100–300 ms in single-threaded WASM, and it adds no auxiliary index. A trigram index would make substring search faster on huge sets, but it would make the Index 2–3× bigger, which mostly hurts the browser download. Native clients may add an optional trigram file later; it would never be part of an Export.
