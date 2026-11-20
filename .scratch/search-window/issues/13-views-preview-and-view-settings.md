# 13: Views, Preview pane and remembered view settings

**What to build:** The view switcher (Details | List | Thumbnails, with a thumbnail size in Thumbnails view), the Preview pane (toggle, width, target = focused Hit, following the focus as it moves), and per-Database view settings (view, columns, sort, Preview state and width, thumbnail size) persisted through host commands and restored when that Database is the active scope.

**Blocked by:** 03, 11

**Status:** done

- [x] Switching views updates the view state; thumbnail size exists only in Thumbnails view
- [x] Preview toggles, follows the focused Hit, and keeps its width
- [x] View settings change emits a persist command keyed by Database
- [x] Reopening with stored settings restores view, columns, sort and Preview state

## Comments

Done in core (`search_window.rs`, tests in `tests/search_window_views.rs`). Events: `ViewSwitched(ViewMode)` (Ctrl+1/2/3), `ThumbnailSizeChanged(u32)`, `PreviewToggled` (Space), `PreviewWidthChanged(u32)` (hosts send the resize events at drag end, every change is persisted), `Opened`, `ViewSettingsLoaded { database, settings: Option<ViewSettings> }`. View state: `view_mode`, `thumbnail_size` (`Some` only in Thumbnails view), `preview_open`, `preview_width`, `preview_target` (the focused Row, following the focus). Sizes are clamped to `MIN/MAX_THUMBNAIL_SIZE` (48–320, default 128) and `MIN/MAX_PREVIEW_WIDTH` (200–900, default 360).

Persistence: `ViewSettings` (view, optional columns, sort, Preview open and width, thumbnail size) is scoped to a Database only while it is the single checked Source. `LoadViewSettings { database }` is emitted on `Opened` and whenever the active Database changes; `PersistViewSettings { database, settings }` when a setting changes, never for settings just restored. Restoring clamps sizes, drops default/duplicate columns and falls back to Ranked if the stored sort's column is not shown; a capped result re-searches once.

Edits while a load is pending: user changes are kept as net edits against the settings shown when the wait began and merged over the loaded settings (scalar values override; columns apply the net add/remove diff to the stored list; a user sort wins only if the merged columns can show it; the Ranked fallback from removing the sorted column is not a user sort). Edits that end where they started are dropped; a persist is emitted only if the merge differs from what was stored. Late or duplicate `ViewSettingsLoaded` answers are ignored. Edits made before `Opened` are kept.

Known, accepted: `SortReset` while already Ranked during a load is not an edit, so a stored non-Ranked sort is restored. GUI wiring (send `Opened`, answer Load/Persist) is search-window/16; the GUI currently has no-op arms marked `TODO(search-window/16)`, so nothing persists in the running app yet.
