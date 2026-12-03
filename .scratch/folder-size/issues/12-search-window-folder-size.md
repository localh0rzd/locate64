# 12: Search window shows Folder size (GUI and web)

**What to build:** The shared search window (design.md §6) shows Folder size wherever size appears. The GUI and the web app only render what core and the Server return.

**Blocked by:** 03 (Sorting by Size mixes folders and files); external prerequisite: the search window (Details view, Preview pane, status bar, mobile layout) must exist

**Status:** done

- [x] The Size column shows Folder size for folders, with an "indexed size" tooltip
- [x] Sorting by the Size column mixes folders and files; keyboard sorting and Preview work for folders as for files
- [x] The Preview pane for a folder shows "Folder · N Entries · Folder size"
- [x] The status-bar selection total counts each selected Hit at its own size (folders at their Folder size, even when a file inside is also selected)
- [x] The mobile web two-line row shows Folder size in "path · size · date"
- [x] The screen reader announces a folder's Size cell with its value (best effort)
- [x] With multiple Sources, each folder's Folder size comes from its own Source, and same-named folders aren't merged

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

Web part (Svelte app, rendering only; decisions stay in core):
- Already held: Size cell and mobile two-line "path · size · date" use `row.display.size` (wasm `row_display` = `Hit::display_size()`), so folders show their Folder size locally and from a Server; selection total and Size-sort/per-Source behaviour come from the core model (covered by core tests); Server Preview "Folder · N Entries · Folder size" (en/de) already rendered.
- Added: the Size cell has title "indexed size" exactly when `hit.folder_size !== null` (not by kind; `ui-indexed-size` in en/de), and screen-reader-only words in `.sr-only` around the visible value ("Size: " before, " indexed size" after). The Preview pane shows the folder line from the Hit's own `folder_size`/`entry_count`, for local and Server Hits alike, because the Server may be unreachable and the Hit already carries the figures of the viewer's own view.
- What changes: Server folders no longer fetch the Preview descriptor. The figures come from the Hit and refresh with it; a metadata-only viewer sees them (the Hit already carried them); there is no content.preview audit record and no Guest budget use for a folder.
- Tests: `web/tests/render.test.ts` (hint and sr-only words by Folder size incl. a folder without one, selection of a folder plus a 1 MiB file inside it = 4.0 MiB, phone second line), `web/tests/preview.test.ts` (folder from the Hit with no fetch, folder replaced by a file at the same path, German line), and a 375 px wide second-line check in `web/tests/browser/smoke.mjs` (run by `web_preview.rs`). Not checked by eye: no screenshot of the phone layout; not verified with a real screen reader.

Closed 2026-12-03. Reviewed with no blocker; all findings fixed. Full suite (with Chrome), clippy, fmt, vitest (440) and svelte-check are green. Not checked by hand: a real screen reader (that box is best effort), and no one looked at the phone layout by eye (only the scripted 375 px Chrome check).
