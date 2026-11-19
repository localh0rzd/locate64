# 05: Folder size is rebuilt on every load and never stored in an Export

**What to build:** Folder size is derived every time an Index or Export is loaded and is never part of the serialized Export (and so never in the Chunk stream or Chunk list). Reloading gives identical results, and a new Index version is reflected immediately in every ancestor's total. This keeps a single file change from dirtying ancestor Chunks (ADR-0004, ADR-0010).

**Blocked by:** 01 (Folder size and Entry count on directory Hits)

**Status:** done

- [ ] Loading the same Export twice (as a sync would) gives identical Folder sizes and Entry counts
- [ ] A new Index version with one changed file size updates the totals of all its ancestors and nothing else
- [ ] The serialized Export contains no Folder size or Entry count data; changing one file's size changes only the bytes around that Entry, not those of its ancestors
- [ ] Tested through the core API

## Comments

- 2026-11-19: No production change needed — tickets 01/04 already derive Folder size in `Index::load` and never serialize it. Regression tests in `crates/locate64-core/tests/folder_size_derived.rs`. Absence of serialized Entry counts is verified by code inspection only (`IndexBuilder::build_report` writes no totals column); a byte-level test would couple to the path-column layout.
