# 16: Slint GUI renders the search-window model

**What to build:** `locate64-gui` renders the model's view state and forwards input as events: Query field, chips, view switcher, sidebar, virtualised results table/list/grid, Start panel, Action bar, context menu, Preview pane, status bar, "N new above" pill. It executes host commands (searches, timers, open/open folder/clipboard, existence checks, persistence). Dense table-with-chips style; light/dark follows the OS with an override; English and German via the shared Fluent catalogs. No behaviour is decided in the GUI.

**Blocked by:** 01–14 (renders what they provide; can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] Every view-state element listed in the spec has a rendering
- [ ] Platform input is forwarded only as model events; no sorting, chip or enablement logic in Slint code
- [ ] Virtualised results scroll smoothly at 1M Hits
- [ ] Light/dark follows the OS with an override; English and German both render
- [ ] Manual smoke check of the keyboard model on Windows, macOS and Linux
