# 03: Column sort, reset to Ranked order, Details columns

**What to build:** Clicking a column header switches from Ranked order to a stable plain sort on that column; clicking again reverses it; a sort reset returns to Ranked order. Size sorting uses Folder size for directories, so folders and files mix. The view state lists Details columns: Name, Path, Size, Modified by default, with optional Created, Ext, Type, Flags. The same comparator is exposed for later reuse by Streaming insertion and narrowing.

**Blocked by:** 01; `.scratch/folder-size/issues/03` (sorting by Size mixes folders and files)

**Status:** ready-for-agent

- [ ] Column click sorts ascending, second click descending, reset returns to Ranked order
- [ ] Sort is stable across equal keys
- [ ] Size sort interleaves folders (Folder size) and files (size)
- [ ] Optional columns can be added and removed; the column set is part of the view state
