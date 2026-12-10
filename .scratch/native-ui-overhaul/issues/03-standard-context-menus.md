# 03: Standard menus for every other menu

**What to build:** The Hit right-click menu, the filter menu, the column menu, the Source row menus (user, all, row) and the save-target menu become Slint `Menu`s, via `ContextMenuArea` for right-click and a button-opened menu otherwise. Remove the custom `MenuItem` / `MenuPanel` and `MenuTitle` once unused. The Save search form stays a popup (it is a form, not a menu). Tooltip hints that menu items carried today move to the status bar or the item text. See spec, Menus and shortcuts.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] Existing popup tests (`tests/popups.rs`) pass against the new menus or are rewritten to the same behaviour
- [ ] Each menu opens by mouse and by keyboard (Menu key / Shift+F10 for right-click menus) and closes on Esc
- [ ] Hand check (headless gnome-shell): screenshots light and dark, default and minimum size of every touched window; nothing clipped or overlapping
