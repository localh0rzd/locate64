# 02: Core `ErrorListModel`: grouped, filtered, windowed rows

**What to build:** A new core module `error_list` with `ErrorListModel::new(ErrorList)`, no I/O. It groups errors by message (largest first), then into a folder tree of counts, where single-child chains collapse into one row and a folder with at most 3 errors lists its paths. Events: open/close a row, set filter text (case-insensitive substring of path or message, rebuilding the grouping), rows `[start, end)` of the visible flattened list, total visible row count, and "Copy all" text (`path: message` lines of the filtered errors). Groups start closed unless there is a single message group. Memory stays near the list's own size; rows are computed per request. See spec "Grouping model".

**Blocked by:** 01

**Status:** done

- [x] Table tests: message split; chain collapse; order by count then name; the ≤3 cutoff; single message group starts open
- [x] Filter rebuilds the grouping; an empty result reports zero rows
- [x] Row windows at the start, middle and end; open/close changes the row count and later rows shift
- [x] Copy all returns the filtered errors in a stable order
- [x] A synthetic 200k-error list builds and serves a 50-row window within a generous bound (debug-build smoke test)

## Comments

- 2026-12-24, orchestrator: landed after two review rounds.
  - An error on a folder that also has errors below it is the first path inside that folder, before the count order. There is no `/` row; a drive root is labelled `C:`.
  - A filter change regroups and resets which rows are open; ids from before it toggle nothing.
  - At 200,000 errors (optimised, native) a filter keystroke takes at most 13 ms and `ErrorListModel::new` 100 to 380 ms, so hosts build the model off the UI thread and may filter on it. Not timed in wasm.
  - "Copy all" and `locate64 errors` share `Display for PathError`: a newline in a path is written as `\n`.
