# 10: Web: Details columns resizable by dragging

**What to build:** In the web UI's Details view, every column (Source and the optional columns included) has a grip at the right edge of its header: dragging it sets the column's width, a double-click gives the column back its automatic width. Same rules as the desktop app (commit 6f164bb; `fitted_widths` and `dragged_width` in `crates/locate64-gui/src/render.rs`): dragged columns keep their width; Name and Path, unless dragged, share what is left; a drag never goes below the column's minimum nor takes the other columns' room; when the window gets too narrow every column shrinks in proportion. With nothing dragged the layout is exactly today's `gridColumns`. The widths are remembered in this browser (`LocalState`, `web/src/lib/storage.ts`), keyed by column, per base path like the rest of it.

**Blocked by:** none

**Status:** done

- [x] The width rules are a pure function in `web/src/lib/`, with tests (nothing dragged, one dragged, Name/Path dragged, too narrow, minimums, Source and optional columns)
- [x] Component tests: a drag changes the header and the rows alike; double-click resets; a drag or a click on the grip never sorts; widths survive a reload; broken stored data is ignored
- [x] Works with mouse, pen and touch (`touch-action: none` on the grip, pointer capture, `pointercancel` ends the drag)
- [x] `npm run check` and `npm test` pass
- [x] Browser check: drag, double-click, reload, narrow window, light and dark

## Comments

- 2026-12-13: asked for by the user, after the desktop got it. No core model change (and no wasm rebuild): widths are the host's presentation, as on the desktop.
- 2026-12-13 (implementer): done except the browser check. Rules in `web/src/lib/column-widths.ts` (`fittedWidths`, `draggedWidth`, `cleanWidths`); once any shown column is dragged every track is px (header and rows share `gridColumns`), non-dragged Size/dates/extras/Source use nominal widths (88 / 176 or 120 under 900 px / 90 / 140), so they may shift a little at the first drag; the dragged column starts from its real DOM width. Grip is a `role=separator` span beside the sorting button inside a `.header-cell` wrapper (which now carries `role=columnheader`). Pointer only, no keyboard resize. `pointercancel` keeps the width reached and stores it. Search/Results take an optional `local` prop (App passes its `LocalState`).
- 2026-12-13 (implementer, after review and browser measurements): automatic widths are now computed as the grid resolves the tracks, from one per-column table that also produces the CSS string (`trackCss`, `automaticWidths`), so the first drag shifts nothing else; a drag ends (and saves) when its grip goes (view mode, column removed, destroy) or a move arrives with no button down; the scroller reserves its scrollbar (`scrollbar-gutter: stable` in Details) and the header's padding and `.header-tools` add that gutter so header and rows share tracks; grips are `aria-hidden` (title kept), `user-select: none`, mousedown prevented, wider on coarse pointers; `aria-sort` on sorted headers.
- 2026-12-13, orchestrator: checked in headless Chrome against a real Server (drag, click on a grip, double-click, reload, 760 to 1400 px, all optional columns, List mid-drag, light and dark): header and rows line up, a 1 px drag moves no other column noticeably. Touch is not tried on a device. Known, as on the desktop: in a row already shrunk to fit, a new drag snaps the widths at its first pixel.
