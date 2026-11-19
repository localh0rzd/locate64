# 16: Slint GUI renders the search-window model

**What to build:** `locate64-gui` renders the model's view state and forwards input as events: Query field, chips, view switcher, sidebar, virtualised results table/list/grid, Start panel, Action bar, context menu, Preview pane, status bar, "N new above" pill. It executes host commands (searches, timers, open/open folder/clipboard, existence checks, persistence). Dense table-with-chips style; light/dark follows the OS with an override; English and German via the shared Fluent catalogs. No behaviour is decided in the GUI.

**Blocked by:** 01–14 (renders what they provide; can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] Every view-state element listed in the spec has a rendering
- [ ] Platform input is forwarded only as model events; no sorting, chip or enablement logic in Slint code
- [ ] Virtualised results scroll smoothly at 1M Hits
- [ ] Light/dark follows the OS with an override; English and German both render
- [ ] Manual smoke check of the keyboard model on Windows, macOS and Linux

## Comments

**Pass 1 (roadmap Milestone 1):** new crate `crates/locate64-gui` (binary `locate64-gui`). Renders only what search-window/01 provides: a Query field and a virtualised results table (Name, Path, Size, Modified; rows built on demand from the model's `ViewState`) over the local Databases of the existing Config. Typing forwards `QueryChanged`; the host executes `ScheduleDebounce` (Slint timer) and `RunLocalSearch` (worker thread) and feeds `DebounceElapsed` / `LocalHitsReceived` back. The search glue and cell formatting live in the crate's lib (`host.rs`, `format.rs`, tested headless); superseded searches are skipped or dropped by search counter. Not yet rendered: the Source column (spec story 23, shown when more than one Source is active), local-time display of Modified (currently UTC), chips, view switcher, sidebar, Start panel content (placeholder text only), Action bar, context menu, Preview, status bar, "N new above" pill, theming override, Fluent catalogs (strings are hard-coded English), 1M-Hit smoothness not measured (local search is capped at 10,000 Hits per Source; the cap must move into the model with a capped flag on `LocalHitsReceived` before status-bar/sort ship, see TODO(search-window/02,03)). The Index is loaded only at startup, so the GUI needs a restart after `locate64 update`. Launch: `cargo run -p locate64-gui [-- --config <file> --data-dir <dir>]`.
