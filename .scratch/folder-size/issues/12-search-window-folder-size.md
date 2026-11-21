# 12: Search window shows Folder size (GUI and web)

**What to build:** The shared search window (design.md §6) shows Folder size wherever size appears. The GUI and the web app only render what core and the Server return.

**Blocked by:** 03 (Sorting by Size mixes folders and files); external prerequisite: the search window (Details view, Preview pane, status bar, mobile layout) must exist

**Status:** ready-for-agent

- [ ] The Size column shows Folder size for folders, with an "indexed size" tooltip
- [ ] Sorting by the Size column mixes folders and files; keyboard sorting and Preview work for folders as for files
- [ ] The Preview pane for a folder shows "Folder · N Entries · Folder size"
- [ ] The status-bar selection total counts each selected Hit at its own size (folders at their Folder size, even when a file inside is also selected)
- [ ] The mobile web two-line row shows Folder size in "path · size · date"
- [ ] The screen reader announces a folder's Size cell with its value (best effort)
- [ ] With multiple Sources, each folder's Folder size comes from its own Source, and same-named folders aren't merged

## Comments

Implemented for core and the Slint GUI (search-window/16); the Svelte web UI (search-window/17) does not exist yet.

Done and covered by tests:
- Size column: `Row`'s `display_size()` is the Folder size for folders (already in core); the GUI Size cell now has an "indexed size" tooltip for folders (`RowView::size_tooltip`, shown in the hint line on hover) and an accessible label "Size: 3.0 MiB indexed size" (`RowView::size_label`, `accessible-role: text` and `accessible-label` on the Size cell in `main.slint`).
- Sorting by Size mixes folders and files, local (`size_sort_interleaves_folders_at_folder_size_with_files`), the shared comparator used for Server order/streaming, and a Server source.
- Preview "Folder · N Entries · Folder size": already in `views.rs` (tests in `crates/locate64-gui/tests/views.rs`).
- Selection total: each Hit at its own size, folder plus a file inside it both counted; multiple Sources keep per-Source Folder sizes and same-named folders are not merged.

Keyboard criterion: no column has keyboard sorting yet (headers are pointer-only), so folders behave as files there. Preview by keyboard (arrow focus then Space) works for folders as for files; covered by `a_folder_becomes_the_preview_target_by_keyboard_like_a_file` in `search_window_keyboard.rs`.

Remains for search-window/17 (web UI; rendering only, no logic):
- The "indexed size" hint: shown when `hit.folder_size()` is Some (not by entry kind), so a folder without a Folder size gets no hint. The web must apply the same rule. Also a screen-reader label on the web Size cell.
- The mobile two-line row "path · size · date" must show the Folder size for folders: use `row.hit.display_size()` (on `Hit`).
- The wasm boundary (there is no `locate64-wasm` crate yet) must expose `folder_size` and `entry_count` for Hits so the web UI can render them.
