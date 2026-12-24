# 02: Standard menu bar with shortcuts

**What to build:** First check by hand that Slint 1.19's Slint-rendered `MenuBar` on Linux switches menus when the pointer moves to another title while one is open, and that the highlight follows the pointer. If it does not, stop, record what you saw under Comments and set `Status: needs-info`. Otherwise replace `MenuTitle` / `MenuItem` / `MenuPanel` in the menu bar with `MenuBar` (View, Search, Tools; same items, checkable items stay checkable). Add the shortcuts Ctrl+, Ctrl+1/2/3, Ctrl+S, Esc (cancel streaming) and F10/Alt to open the menu bar, shown next to their items; toolbar buttons with a shortcut name it in their tooltip. Check each against the keys the search window claims in `key-input`; report a clash under Comments instead of picking a winner. See spec, Menus and shortcuts.

**Blocked by:** none

**Status:** done

- [x] Hover switching and pointer-following highlight verified on Linux before the swap (recorded under Comments)
- [x] Every shortcut works and is visible in its menu item; toolbar tooltips name theirs
- [x] Keyboard: F10 opens the bar, arrows move, Esc closes
- [x] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping

## Comments

Hand check (private headless gnome-shell + Xwayland, before and after the swap; Slint 1.19 `MenuBar` on Linux, Fluent style):
- Hover switching works: with View open, moving the pointer over Search / Tools opens that menu at once. The item highlight follows the pointer. Arrow Up/Down move inside an open menu; Esc closes it. Result: the swap went ahead.
- Slint's Linux `MenuBar` has no key that opens it and no Left/Right between menus (Left only closes). F10 is therefore done by the host: `Keyboard::route` returns `open_menu_bar` for plain F10 and `main.rs` clicks the first title (a synthesized pointer click at 20,14 in the next event-loop turn). A lone Alt opens it on Linux too (see below); on Windows the native bar (muda) handles Alt itself (ticket 16).
- Menu items' `checked` is rewritten by Slint on activation, which breaks a binding; each is two-way bound to a plain property that `sync-checks` sets from the model.
- The bar is drawn inside the window (44 px), so `tests/popups.rs` shifts its pointer coordinates by `MENU_BAR_HEIGHT`.
- The hand-built `MenuItem` was renamed `PopupItem` (the name is taken by the built-in); the context/filter/column menus stay on it until ticket 03.

Key clashes with `key-input` (the model's `key_action`): one, for the user to decide (below). Ctrl+, Ctrl+1/2/3 Ctrl+B and Esc are already the model's; the menu items only show them (the model sees the key first and accepts it, so the item's own binding does not also fire: Settings opened once on Ctrl+,). Notes, not clashes:
- Esc is the model's "Cancel" with several meanings (context menu, sheet, History, streaming, clear Query); the menu item shows Esc but only the streaming meaning applies to it.
- Plain F10 used to be swallowed by the model with Results focused (`ContextMenu { plain_f10 }`, a no-op); the host now takes it before the model.
- CLASH, user to decide: Ctrl+S vs the "Save search..." item. The item opens the name/target form; Ctrl+S (the model sees it first) saves at once to Local, named after the Query. The menu shows Ctrl+S next to an item that does something else. No winner picked.
- UNMET, user to decide: Left/Right moving between open menus. Slint 1.19's drawn MenuBar has no such key handling (Left closes the menu); hover switching works.
- F10 and a lone Alt (press and release with no other key) open the first menu where Slint draws the bar (Linux); `Keyboard::with_drawn_menu_bar`. Native bars (Windows, macOS) open themselves. It works by a synthetic click on the first title (`input::open_menu_bar`, `FIRST_MENU_TITLE`), then PointerExited so the title is not left highlighted; an open popup menu is closed first. Unchecked by hand after the review changes (no off-screen run). Alt is cleared by any other key and by a focus move; on X11 the synthetic Alt release of an Alt+Tab arrives before the focus loss, so the Alt path skips the open unless the window still has the keyboard (`window-focused()`). UNMET: a pointer press between Alt press and release is not detected (Slint has no hook).
- Toolbar tooltips (hint line): Sources sidebar (Ctrl+B), Save search (Ctrl+S), Settings (Ctrl+,), the three view segments (Ctrl+1/2/3). Preview has no shortcut but Space.
- Close-out (orchestrator): menu bar, shortcuts, F10 and lone-Alt (Linux, Slint-drawn bar only) landed after three review rounds. Set to needs-info for the two user decisions above (Ctrl+S vs "Save search…", Left/Right between menus); the screenshot hand check after the last round of changes is still pending. Ticket 03 builds on the landed code and does not wait on these decisions.
- 2026-12-15, user decision on Ctrl+S: a menu must not show a shortcut that does something else, and a shown shortcut must do what the item does. Ctrl+S stays the quick save to Local (the model, unchanged). The "Save search…" item and the ☆ button no longer show Ctrl+S (`crates/locate64-gui/ui/main.slint`). Left/Right between open menus is still open.
- 2026-12-15, user decision and implementer finding: Left/Right between open menus is recorded as not done on Linux. With Slint 1.19's drawn `MenuBar`, Left and Right never reach the host while a menu is open (Slint's popup takes them first, and the bar exposes no open-menu state). The only workaround is a winit-level key hook that would guess the open menu from pointer positions, untestable headlessly, so it was not built. Nothing changed in the code for this item. Revisit if Slint adds Left/Right handling or open-menu state to `MenuBar`.
- 2026-12-14, orchestrator: hand check passed (light and dark, default and minimum size): F10 opens the bar, Up/Down move, Esc closes and the Results have the focus again; hover switching works; shortcuts are shown. Only the two decisions for the user are left.

> *This was generated by AI during triage.*

2026-12-24, triage, closed with the user's approval. Both open questions were decided on 2026-12-15: Ctrl+S stays the quick save to Local and is no longer shown beside "Save search…"; Left/Right between open menus is not done on Linux. The pinned Slint 1.19.1 still closes the menu on Left, so that limit stands. The hand check passed on 2026-12-14. The shortcuts box is ticked with the Ctrl+S decision applied.
