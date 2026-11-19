# 05: Windows Explorer context menu (prototype first)

**What to build:** First, a small prototype proving `IContextMenu` (via `SHCreateDefaultContextMenu`) can be hosted alongside Slint's event loop, dispatching `WM_INITMENUPOPUP`/`WM_DRAWITEM`/`WM_MEASUREITEM`/`WM_MENUCHAR` to the shell. Then: the Explorer menu as a submenu of the app's context menu, and directly on Shift+right-click (stories 16–18).

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] Prototype outcome recorded under `## Comments` (works / workaround / not feasible)
- [ ] Manual checklist: shell extensions (e.g. 7-Zip) appear and work; Shift+right-click shows the menu directly
- [ ] The app's own menu items are unchanged on all OSes
