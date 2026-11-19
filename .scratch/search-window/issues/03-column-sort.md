# 03: Column sort, reset to Ranked order, Details columns

**What to build:** Clicking a column header switches from Ranked order to a stable plain sort on that column; clicking again reverses it; a sort reset returns to Ranked order. Size sorting uses Folder size for directories, so folders and files mix. The view state lists Details columns: Name, Path, Size, Modified by default, with optional Created, Ext, Type, Flags. The same comparator is exposed for later reuse by Streaming insertion and narrowing.

**Blocked by:** 01; `.scratch/folder-size/issues/03` (sorting by Size mixes folders and files)

**Status:** done

- [x] Column click sorts ascending, second click descending, reset returns to Ranked order
- [x] Sort is stable across equal keys
- [x] Size sort interleaves folders (Folder size) and files (size)
- [x] Optional columns can be added and removed; the column set is part of the view state

## Comments

- Done at model level. `ViewState` has `sort` (core `Order`) and `columns`; events `ColumnClicked`, `SortReset`, `ColumnAdded`, `ColumnRemoved`; `compare_hits_by(order, a, b)` is the exposed comparator (builds fold keys per call: for single insertions; `view()` caches keys).
- A sort change on a capped result re-issues the searches under a new generation (cancelling those in flight) with the new `order` on `RunLocalSearch` / `StartServerSearch`; the previous rows stay until the answer. An uncapped result is re-sorted on the client. The GUI host passes the order to `SearchOptions::order` and to `POST /api/v1/search` as `sort` (`ranked`, `name`, `path`, `size`, `modified`, `created`) and `direction` (`asc`, `desc`).
- Ext, Type and Flags are not sortable: neither core `SortKey` nor the Server API's `sort` supports them, so clicking them does nothing (`Column::sort_key()` is `None`; `Column::is_default()` marks the columns that cannot be removed). A click on a column that is not shown is ignored. Removing the sorted optional column returns to Ranked order.
- A sort change that re-queries (capped result, or a search still running) starts its searches straight away, like Enter: no debounce, no Server pause.
- Rendering (header clicks, column chooser) lands in search-window/16 pass 3. Persisting sort/columns per Database is issue 13.
