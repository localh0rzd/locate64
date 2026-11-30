# 17: Svelte web app renders the search-window model (desktop and mobile)

**What to build:** The web app runs the model through `locate64-wasm` and renders its view state, executing host commands (fetch/NDJSON with AbortController, SSE, OPFS sync, clipboard, downloads, `locate64://` links, localStorage persistence). On phones: Query field, sideways-scrolling chip row, two-line rows (name + icon; path · size · date), Sources and Preview as sheets, Action bar stuck to the bottom. No behaviour is decided in Svelte.

**Blocked by:** 01–15 (renders what they provide; can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] The model is exposed through `locate64-wasm` with the same events and view state as native
- [ ] Every view-state element listed in the spec has a desktop rendering, including the web header
- [ ] Phone layout uses two-line rows, sheets and a bottom Action bar; no Details table on phones
- [ ] Metered-connection and `content` Permission inputs come from the browser and Server
- [ ] No sorting, chip or enablement logic in Svelte code

**Pass scope from search-window/15:** build `Platform { web: true, metered_connection, server_name, language }` (metered from `navigator.connection`; send `MeteredConnectionChanged(bool)` on change; language via `Language::from_code`). Render `ViewState.header` (Server name, User menu → `UserMenuItemChosen { item, server: None }`, language picker → `LanguageChosen`), each web Source row's `search_locally` toggle and `sync_progress`, and the confirmation (Export size, stored bytes, metered warning, lookup failure). Forward `SearchLocallyToggled`, `SearchLocallyConfirmed/Declined`, `SyncRequested`. Execute `LookUpExportSize` (answer `ExportSizeReceived { export_bytes, stored_bytes }` / `ExportSizeFailed` from the Server's Databases list), `SyncSource { trigger }` (OPFS sync; report `SyncProgressChanged`, then `SyncFinished` or `SyncFailed`, and `LastSyncedChanged` for the age), `CancelSync` (stop and report nothing more), `DiscardSyncedIndex`, `SetLanguage`, `UserMenuAction`. At startup send `SearchLocallyRestored { source, age_secs }` from localStorage/OPFS.

## Note (settings-window/22)

The web host formats dates with the browser's `Intl.DateTimeFormat`, not the Rust `format::date_time_text` the desktop GUI uses (chrono with OS locale).
