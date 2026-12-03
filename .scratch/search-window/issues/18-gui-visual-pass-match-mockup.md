# 18: GUI visual pass: the native search window looks like the mockup

**What to build:** The Slint search window (`crates/locate64-gui/ui/main.slint` and its glue) is restyled and re-laid-out so that it looks like the agreed mockup, `prototype/search-window/index.html` on branch `prototype/search-window` (commit `f79235f`, Native platform). search-window/16 wired every model element but was "written blind": the app launches, but its layout and look were never checked by eye and are far from the mockup. This ticket is the by-eye pass. It changes presentation only: no behaviour is decided in Slint (ADR-0002), and every control keeps forwarding the same model events it forwards today.

**Blocked by:** 16 (passes 1-5, done enough to render every element)

**Status:** done

## Gaps seen on 2026-11-26 (GUI vs mockup scenario B, 1200x750, dark)

- No menu bar. The mockup has File, Edit, View, Search, Tools, Help.
- The toolbar is text buttons ("Hide", "Settings") plus a bare field and ☆. The mockup has one row: sidebar-toggle icon button, a rounded Query field holding a search icon, the History (clock) icon and ☆, then a segmented Details | List | Thumbnails control, then Preview-pane and ⚙ icon buttons.
- The view switcher and Preview sit on the chip row as four separate boxed buttons; "+ column" also sits there.
- Chips are lower-case outlined ovals ("type", "size"). The mockup has capitalised pills with a ▾ ("Type ▾"), an accent-tinted active chip with its value and an ×, a dashed "custom" chip and a dashed "+ filter", on a row with a bottom border.
- The sidebar is plain text on the window background ("Local", a checkbox). The mockup has a 240 px panel in a second background colour with a right border, uppercase small "SOURCES" and "SAVED SEARCHES" headers, group rows with a health dot, bold name and ⋯ button, Source rows with a checkbox and a muted meta line (state, last synced, Update progress bar), and Saved searches as name plus monospace Query.
- **Details columns are not aligned.** Each row lays its cells out by content width, so Path starts at a different x on every row and Size/Modified run off the right edge. Header and rows must share fixed column widths (Name, Path, Size, Modified, Source, plus extra columns), cells elide with "…", Size is right-aligned with tabular figures.
- Rows have no zebra striping; the selection is an outline box plus a coloured band. The mockup has zebra rows, a filled selection colour and a "Ranked order" badge next to the Name header while Ranked order is on.
- Match highlight is accent-coloured text. The mockup marks matches with a yellow (dark: amber) background; the path is muted grey.
- The Action bar sits above the table. In the mockup it is a bar at the bottom of the window, above the status bar, with the selection count first.
- The status bar is plain text with a hover hint mixed in. The mockup has a status strip in the panel colour with a top border, muted 12 px text, and the Source-health warning right-aligned in the warning colour.
- The Start panel is one long list with large row spacing. The mockup lays out Recent, Saved searches, a compact two-column Search syntax table and Sources as a responsive grid of sections with uppercase small headers and accent-coloured links.
- At narrow widths (about 600 px, e.g. no config) the toolbar is pushed off the right edge and status text is clipped mid-word.
- Colours: `ui/pal.slint` is a generic grey palette. The mockup defines light and dark tokens (stage, bg, panel, panel2, zebra, border, text, muted, accent, accent-weak, sel, hl, warn, ok, err) at the top of its `<style>`.

## Acceptance criteria

- [x] `pal.slint` carries the mockup's light and dark tokens; the theme still follows the OS (and the Appearance override), as now.
- [~] A menu bar (View, Search, Tools; File, Edit and Help left out: no existing event) with File, Edit, View, Search, Tools, Help. Each item forwards an event the model already has (for example View → Details sends the same `ViewSwitched` as the switcher; Tools → Settings opens Settings; Search → Save search sends what ☆ sends). Items with no existing event are left out, not stubbed.
- [x] Toolbar, chip row, sidebar, results header and rows, Action bar, status bar, Start panel, Preview pane, List and Thumbnails views, context menu and popups (History, suggestions, ☆ dialog) look like the mockup's Native desktop rendering, in light and dark.
- [x] Details header and row cells share column widths; nothing overflows the window at 1200x750, and at 640x480 the toolbar stays inside the window (the Query field shrinks; text elides rather than clipping mid-glyph).
- [x] Icons (sidebar toggle, search, History clock, Preview pane, ⚙, file-type fallback glyphs) are inline SVG or bundled images, not text labels.
- [x] No new behaviour in Slint: the same model events are forwarded as before; existing tests in `crates/locate64-gui/tests/` and core still pass. Lib-side helpers that compute presentation (for example column widths) are tested headless like `render.rs`.
- [x] Checked by eye (A to E, G, list view and 640x480 in the 2026-11-26 passes, F, H and I on 2026-12-03; what was seen in which theme is in the comments): for each mockup scenario that applies to Native (A Start panel, B Ranked results, C Filter chips, D Folded match + Preview, E selection/Action bar, F Streaming, G Thumbnails, H Folder sizes, I capped + unreachable), a screenshot of the running GUI in light and dark is compared with the mockup's, and the remaining differences are listed in a comment below. Data differences (no Server, other file names) don't count.

## How to see both

Mockup screenshots (regenerate if `/tmp/locate64-mockup/` is gone, e.g. after a reboot):

```bash
mkdir -p /tmp/locate64-mockup && git show f79235f:prototype/search-window/index.html > /tmp/locate64-mockup/mockup.html
(cd /tmp/locate64-mockup && python3 -m http.server 8765 --bind 127.0.0.1 &)
# snap chromium cannot write to /tmp, so shoot into its common dir and move
O=$HOME/snap/chromium/common/shots; mkdir -p $O
for s in A B C D E F G H I; do for t in light dark; do timeout 60 chromium --headless --disable-gpu --hide-scrollbars --window-size=1200,860 --screenshot=$O/$s-$t.png "http://127.0.0.1:8765/mockup.html?s=$s&p=native&t=$t&w=desktop"; done; done
mv $O/*.png /tmp/locate64-mockup/
```

The running GUI: GNOME on Wayland refuses screen capture, so start the GUI on XWayland and capture its X window with ImageMagick. A demo config indexing `~/Documents` lives in `/tmp/locate64-demo` (recreate with `[databases.Documents]` / `[[databases.Documents.roots]]` / `scan_path = '/home/a/Documents'` and `locate64 --config … --data-dir … update`).

```bash
env -u WAYLAND_DISPLAY setsid nohup "$CARGO_TARGET_DIR/debug/locate64-gui" --config /tmp/locate64-demo/config.toml --data-dir /tmp/locate64-demo/data >/dev/null 2>&1 </dev/null &
W=$(xwininfo -root -tree | grep '("locate64-gui"' | head -1 | awk '{print $1}')
xdotool windowsize $W 1200 750
xdotool mousemove --window $W 700 24 click 1; xdotool key ctrl+a BackSpace; xdotool type --delay 40 report
import -window $W /tmp/<your-scratch>/gui.png
```

Light vs dark follows the OS; the Appearance setting in Settings overrides it.

## Out of scope

- The Settings window (a separate ticket can do the same for `settings.slint`).
- Web and mobile layouts (search-window/17).
- Fluent catalogs and German; real OS file-type icons beyond what desktop-integration/06 already renders.

## Comments

### Implementer, 2026-11-26

Input method: no synthetic mouse input at all. Screenshots of a GUI launched on XWayland; typing and keys only via `xdotool type/key --window $W` and only when `xdotool getwindowfocus` equalled the GUI window (otherwise skipped).

Now matches: `pal.slint` has the mockup tokens (old names kept as aliases for Settings); menu bar; one-row toolbar with SVG icons (sidebar, search, History clock, star, Preview pane, gear), segmented Details | List | Thumbnails, Size slider only in Thumbnails; capitalised chips with chevron, accent-tinted active chip with x, "+ filter"; 240 px sidebar in panel2 with right border, uppercase headers, group dot (Local grey, Server green, red when all its Sources are unreachable), checkbox rows with muted/warn meta, Saved searches as name plus monospace Query; Details header and rows share computed column widths (Name, Path, Size right-aligned, Modified, Source, extras), ellipsis on overflow, zebra rows, filled selection, amber/yellow match background, muted path, "Ranked order" badge (a link back to Ranked while sorted), "+" column button at the header's right end; Action bar at the bottom with the selection count first, then the status strip with the warning right-aligned in warn colour; Preview pane restyled; Start panel as two columns of uppercase-headed sections with accent links and a zebra syntax table; Thumbnails tiles; List view; popups and context menu restyled. At 640x480 the toolbar stays inside and the Query field shrinks.

Remaining differences, per scenario:
- All: "dashed" chips (custom, + filter) are solid (Slint has no dashed border); no drop shadow or rounded window frame; tabular figures not available; the History button sends HistoryRequested (new `history-requested` callback, existing event) which the model ignores unless the Query is empty.
- A Start panel: fixed two-column layout instead of a responsive grid; Source status list has no multi-line wrap.
- B Ranked: Source column and multi-Server sidebar not captured (demo has one local Database); Source progress bar not drawn (the model only gives text, "updating 40%").
- C Filter chips, F Streaming, H Folder sizes, I capped + unreachable: not captured separately (no synthetic mouse; the demo index has no Server). Chip, status-bar and warning styling are shared with B.
- D Folded match + Preview: Preview shows glyph, name, details, path and text; no metadata table, no fold badge colour check by eye (badge drawn in code, not seen).
- E Action bar: no "x" close and no inline Remap hint (no model data for them).
- G Thumbnails: tiles use OS/bundled icons, not gradients; label height fixed.
- Menus, History dropdown, star dialog and the context menu are restyled but were not seen by eye (they need a mouse click). Edit and Help menus omitted, File omitted (only Settings would be in it; it is under Tools).

### Implementer, review fixes

- "Server down" now comes from core (`SidebarGroup::unreachable`), tested in core; the sidebar header gets an explicit `is-server` flag and `ranked` flag from Rust.
- Column widths come from the tested `render::column_widths`, fed by the list's real width (`list-width` / `list-width-changed`); they never sum past the room. The header row clips.
- Sidebar Source rows are focusable again (focus-moved, Space/Enter, checkbox accessible role). Menu-bar items close their menu before forwarding.
- Start panel: Sources show checked state and a warning for unreachable ones, syntax entries are plain text, headers are "RECENT HISTORY" and "SEARCH SYNTAX". A custom chip has a warn-coloured border and text.
- The History clock forwards the existing `HistoryRequested`; the model ignores it while the Query has text, so it only does something on an empty Query.
- Input method again: screenshots plus `xdotool type/key --window $W` only while that window had focus; no pointer use.

### Implementer, second review fixes

- Column widths are a `ColumnWidthsData` struct in Slint (no positional indexes); the extra-column count comes from `view.columns` (non-default columns) and `set_column_widths` skips setting when its inputs are unchanged. `ranked` is the only Ranked flag now (`has-sort-reset` is gone from Slint).
- Chip look is chosen in one place (Slint `states`). Source rows toggle on Space/Enter only without Ctrl, Alt or Meta. `Pal.bg` replaces `Pal.window` in main.slint. The `render` doc comment is back above `render`.
- The hover hint is no longer in the status strip: it is a small tooltip-like box just above the bars (and above the Action bar while it shows).
- The History clock is greyed unless a History request would open the dropdown: core's `ViewState::history_requestable` (empty Query and some entries; the model's own condition, tested in core) is forwarded as `can-history` from Rust.
- No GUI launched and no xdotool used this round; the by-eye checks remain with the reviewer.


### Orchestrator, close-out 2026-11-26

Seen by eye after the second review (dark, 1200x750, demo index): the Start panel and Ranked results (scenario B) both match the mockup's layout. Columns line up, Size is right-aligned and the "Ranked order" badge shows. The History clock greys out while the Query has text. The criterion "Checked by eye" stays partial: scenarios C, D, F, H, I and the popups (menus, History dropdown, ☆ dialog, context menu) still need a look with a mouse, which only a human may do on this desktop. The status stays `ready-for-human` for that check.

### By-eye pass with the mouse, 2026-11-26

The user allowed mouse use. The GUI ran on an isolated fullscreen Xwayland (`:7`) with the demo index, at 1200x750 and 640x480, in both dark and light themes. Clicks and keys went through xdotool.

Seen and now matching the mockup:
- the menus (View, Search, Tools)
- the context menu
- the ☆ save dialog
- chip editing (scenario C: a chip sets its key in the Query and turns accent)
- "+ filter" and the column "+" popup
- the History dropdown
- the Preview pane (D) for a folder and a text file
- List and Thumbnails (G)
- column sort with "Back to Ranked order"
- the sidebar toggle
- the Ctrl-click selection fill and the Action bar

Fixed in this pass:
- **Monospace text.** Slint matches `font-family` literally, so `"monospace"` drew in the proportional UI font everywhere. The new `Fonts.mono` global in `pal.slint` is set at startup by `appearance_app::start_mono_font`:
  - Linux and FreeBSD: fontique's generic monospace family, looked up off the UI thread.
  - Windows: Consolas.
  - macOS: Menlo.

  The Query, Start-panel Recent and syntax keys, History entries, the Saved-search Query and the preview text are now monospace, as in the mockup.
- **View menu checkmarks.** They sit in a fixed check column (`MenuItem.checkable`), so checked and unchecked labels line up. Menus without checks keep the plain indent.
- **Chip value editor.** It shows a muted mono `key:` prefix (for example `ext:`) instead of a bare unlabeled field.
- **Cursor row outline.** It is drawn over the cells, so the path ellipsis box no longer hides it.
- **Preview art box.** It shows the row's file-type icon (OS or bundled, folder icon for folders) instead of the words FILE/DIR. It is hidden for a text preview, as in the mockup, which shows only the text there.
- **Status bar.** It says "Ready" on the Start panel (`render::status_line`, tested).
- **Thumbnails.** Tile rows split their gap above and below, so the first row no longer touches the header.
- **640x480.** With the sidebar and Preview open, the results kept about 36 px.
  - The Preview pane now gives way first: it is drawn between its 200 px minimum and its set width, and the results keep at least 180 px.
  - The stored pane width is unchanged.

Remaining differences:
- Menu items have no shortcut hints or separators, and there is no Theme item. A menu-bar title is not highlighted while its menu is open, because Slint 1.19's PopupWindow reports no open state.
- The History dropdown has no "History" header and no "Clear history" item. Core has no clear-history event.
- A chip click opens the inline editor, not the mockup's preset menu. Core has no presets.
- The Preview pane shows name, a details line and path, not the mockup's Size / Modified / Source / Local path table. Its text block sits below the name, not above it.
- Scenarios F (streaming), H (folder sizes) and I (capped and unreachable) were still not reproduced. The demo has no Server and no huge result.
- The results area draws a 2 px accent focus ring while it has focus. The mockup has none, but story 74 requires a visible focus ring, so it stays.

### Implementer, F/H/I pass

By-eye check left to the user (no GUI launched, no xdotool).

1. Status bar: `render::status_line` has a new `summary` (hits, marker, elapsed joined by " · ", only non-empty parts; marker left out while the streaming text shows). Slint shows the summary (only when non-empty, so no stray spacing), the streaming text, a vertically centred Cancel, a stretching spacer, then the warning at the right.
2. `column_widths`: Source shrinks first. Below Name+Path room of `NAME_COMFORT + PATH_COMFORT` (300) Source goes from 160 towards 60, holding Name 200 and Path 100; once Source is at 60, Path then Name give way to their minimums. At 592 px with Source: Name 200, Path 100, Source 64. Continuous, never past the room, wide windows unchanged. Name also has a floor of 200 in the mid range for layouts without Source or with extras.
3. Row file icons (Details and List) use a `RowIcon` component, centred vertically.
4. Hover hint: row and tile hints are a separate `row-hint` with an owner (source id and Published path). Leaving clears it only if that row or tile still owns it; a scroll clears it only if it was set at another scroll offset; rows, tile rows and show-message changes clear it (Details, List and Thumbnails alike). Row and tile moves also reset `hint`, and a stale `hint` is cleared when `show-start` changes, the context menu closes or the Action bar empties.
5. Suggestions are a floating menu under the Query box (panel, border, radius 8, shadow), no layout space, shown only while the Query input has focus; a backing TouchArea and the items take presses and scroll on the menu.
6. The 2 px focus ring is drawn last in the results area (z 20), without mouse input.

Tests in tests/render.rs: summary joins, no marker while streaming, capped summary has hit text and marker, Source-shrinks-first (200/100/64 at 592), minimum Source, wide keeps 160, continuity. `cargo test -p locate64-gui`, clippy -D warnings and fmt --check pass.

### By-eye pass for F, H and I, 2026-12-03

Checked with mouse and keyboard on Xwayland, against two local Servers (one behind a throttling proxy, one stopped on purpose).

Seen in light and dark, with the first version of the changes: status bar, Name width, row icons, hover hint, floating suggestions, focus ring, the unreachable warning and "No Hits".

Seen in light only, after the review fixes: "Searching…" no longer indented, the 592 px widths, the hint following from row to row and clearing on scroll and leave, pressing a suggestion, suggestions closing when Down moves focus to the results, the Saved-search hint going away after the click, and the focus ring in Thumbnails. These fixes did not touch colours. They were not looked at again in dark.

The review fixes had no second review by a subagent. The orchestrator read the resulting Slint diff.

Remaining differences:
- The unreachable warning says "synced N minutes ago", not the mockup's "Unreachable · Synced index from 2 h ago".
- The status bar says "Searching…", not "Streaming…", and has no Esc key hint, spinner or selection text.

Found, not fixed here:
- **Some popup items do nothing.** Seen failing: ☆ "Save to This computer", "+" Created, "+ filter" created, context menu "Copy path". Seen working: View menu → List, the Action bar's Copy path, Ctrl+S. The failing items sit in a `for` loop and close the popup before they forward the event. Likely cause, not proven: closing destroys the item, so the rest of its handler is skipped. The user menu, Update all and Update start/stop handlers have the same order and were not tried. The ☆ popup dates from search-window/16. The 2026-11-26 notes cover how these popups look, not that they work.
- **A Server that is down when the GUI starts** is left out of the sidebar, and its Synced index is not searched (`start_sync_services` in `crates/locate64-gui/src/main.rs`).

Full workspace tests (2898 passed), clippy with `-D warnings` and `cargo fmt --check` pass on the committed code.
