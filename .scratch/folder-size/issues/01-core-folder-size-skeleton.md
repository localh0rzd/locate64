# 01: Folder size and Entry count on directory Hits

**What to build:** In `locate64-core`, on top of the core walking skeleton (`.scratch/local-index-core/issues/00`), directory Hits carry a Folder size and an Entry count, exposed the same way as the file `size` field. Folder size is derived when the Index is loaded with one backwards pass in path order (ADR-0010) and is never stored in the Index's Entry columns. Tests reuse the skeleton's fixture tree → Index → Query → Hits helpers.

**Blocked by:** None; external prerequisite: `.scratch/local-index-core/issues/00` (core walking skeleton)

**Status:** ready-for-agent

- [ ] Directory Hits expose Folder size and Entry count through the same public Hit view as file `size`; file and symlink Hits don't carry them
- [ ] Folder size includes all Entries at any depth beneath the folder
- [ ] A Root's top directory shows the total of the whole Root
- [ ] An empty directory has Folder size 0 and Entry count 0
- [ ] Symlinks count as 0 size and are not followed
- [ ] Hard links are counted once per link (each Entry adds its own size)
- [ ] Entry count includes files, directories and symlinks at any depth, excluding the folder itself
- [ ] Size is apparent file length (as recorded in the Entry)
- [ ] Tests go only through the core public API (Query in, Hits out) and don't inspect the derived column layout
