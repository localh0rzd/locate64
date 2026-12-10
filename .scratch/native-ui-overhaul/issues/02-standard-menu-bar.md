# 02: Standard menu bar with shortcuts

**What to build:** First check by hand that Slint 1.19's Slint-rendered `MenuBar` on Linux switches menus when the pointer moves to another title while one is open, and that the highlight follows the pointer. If it does not, stop, record what you saw under Comments and set `Status: needs-info`. Otherwise replace `MenuTitle` / `MenuItem` / `MenuPanel` in the menu bar with `MenuBar` (View, Search, Tools; same items, checkable items stay checkable). Add the shortcuts Ctrl+, Ctrl+1/2/3, Ctrl+S, Esc (cancel streaming) and F10/Alt to open the menu bar, shown next to their items; toolbar buttons with a shortcut name it in their tooltip. Check each against the keys the search window claims in `key-input`; report a clash under Comments instead of picking a winner. See spec, Menus and shortcuts.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Hover switching and pointer-following highlight verified on Linux before the swap (recorded under Comments)
- [ ] Every shortcut works and is visible in its menu item; toolbar tooltips name theirs
- [ ] Keyboard: F10 opens the bar, arrows move, Esc closes
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
