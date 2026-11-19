# 06: Optional native cache, keyed to Index version

**What to build:** A native local Database can keep the derived Folder size and Entry count next to its local Index file, so they don't need recomputing on every open. The cache is keyed to the Index version: on a mismatch it is recomputed, and a stale total is never shown. Synced indexes and Exports never carry it.

**Blocked by:** 01 (Folder size and Entry count on directory Hits)

**Status:** done

- [x] Opening a local Index with a valid cache returns the same Hits as computing from scratch
- [x] A cached Index whose Index version doesn't match recomputes instead of returning old totals
- [x] Exports and Synced indexes never include the cache
- [x] Tested through the core API without inspecting the cache format
