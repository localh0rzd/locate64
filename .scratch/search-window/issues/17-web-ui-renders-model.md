# 17: Svelte web app renders the search-window model (desktop and mobile)

**What to build:** The web app runs the model through `locate64-wasm` and renders its view state, executing host commands (fetch/NDJSON with AbortController, SSE, clipboard, downloads, `locate64://` links, localStorage persistence). On phones: Query field, sideways-scrolling chip row, two-line rows (name + icon; path · size · date), Sources and Preview as sheets, Action bar stuck to the bottom. No behaviour is decided in Svelte.

**Blocked by:** 01–15 (renders what they provide; can start on 01 and grow alongside)

**Status:** ready-for-agent

- [x] The model is exposed through `locate64-wasm` with the same events and view state as native
- [x] Every view-state element listed in the spec has a desktop rendering, including the web header
- [ ] Phone layout uses two-line rows, sheets and a bottom Action bar; no Details table on phones
- [ ] Metered-connection and `content` Permission inputs come from the browser and Server
- [x] No sorting, chip or enablement logic in Svelte code
- [x] With `Platform.local_search` off, no `search_locally` toggle, sync progress or confirmation appears, and every Hit comes from the Server

## MVP scope (2026-11-30)

The first web release is Server search only (see the MVP milestone in `.scratch/roadmap.md`). Local search in the browser (OPFS sync, Synced indexes, the `search_locally` toggle and its confirmation) moved to search-window/20.

- Add `local_search: bool` to `search_window::Platform`. When false, the model leaves `search_locally` empty on every Source row, never emits `LookUpExportSize`, `SyncSource`, `CancelSync` or `DiscardSyncedIndex`, and ignores `SearchLocallyToggled` and `SyncRequested`. Native hosts and this ticket's web host pass false; search-window/20 turns it on.
- From the "Pass scope from search-window/15" below, this ticket keeps the `Platform` fields, `MeteredConnectionChanged`, the web header (Server name, User menu, language picker), `SetLanguage` and `UserMenuAction`. The rest of that pass (the toggle, sync progress, confirmation, the sync commands and `SearchLocallyRestored`) belongs to search-window/20.
- The web app is served by the Server (server/18), so the host talks to the API on its own origin under the base path that `index.html` gives it.

**Pass scope from search-window/15:** build `Platform { web: true, metered_connection, server_name, language }` (metered from `navigator.connection`; send `MeteredConnectionChanged(bool)` on change; language via `Language::from_code`). Render `ViewState.header` (Server name, User menu → `UserMenuItemChosen { item, server: None }`, language picker → `LanguageChosen`), each web Source row's `search_locally` toggle and `sync_progress`, and the confirmation (Export size, stored bytes, metered warning, lookup failure). Forward `SearchLocallyToggled`, `SearchLocallyConfirmed/Declined`, `SyncRequested`. Execute `LookUpExportSize` (answer `ExportSizeReceived { export_bytes, stored_bytes }` / `ExportSizeFailed` from the Server's Databases list), `SyncSource { trigger }` (OPFS sync; report `SyncProgressChanged`, then `SyncFinished` or `SyncFailed`, and `LastSyncedChanged` for the age), `CancelSync` (stop and report nothing more), `DiscardSyncedIndex`, `SetLanguage`, `UserMenuAction`. At startup send `SearchLocallyRestored { source, age_secs }` from localStorage/OPFS.

## Note (settings-window/22)

The web host formats dates with the browser's `Intl.DateTimeFormat`, not the Rust `format::date_time_text` the desktop GUI uses (chrono with OS locale).


## Comments

- 2026-11-30, from server/18: the Server embeds `web/dist` (see `web/README.md`). When the Svelte app lands: (1) the Dockerfile needs a web build stage producing `web/dist`, and `scripts/docker-smoke.sh` must check `GET /` and the CSP header; (2) the CSP has no `'unsafe-inline'` for `script-src` or `style-src`, so the build must avoid inline scripts and styles, and style attributes must be checked in a browser; (3) the app needs a client route for `/sign-in-link-invalid` (where a bad sign-in link lands).
- 2026-11-30, from search-window/19: the web host must fill `Platform::time_zone` from `Intl.DateTimeFormat().resolvedOptions().timeZone`. The model then carries it on `StartServerSearch.time_zone`, and the host sends it as the request's `"time_zone"` field. Nothing reads the browser zone yet.
- 2026-11-30, pass A (Rust side) committed: `Platform.local_search` gating (no toggle, sync reports or Synced-index fallback when off; local Databases are rejected on the web), the `locate64-wasm` crate (`SearchWindowModel` JSON API, documented in `web/README.md`), serde shapes matching `search_window/wire.rs` and the Server API (Unix-second times, `[a,b]` ranges, lowercase language codes), and `scripts/build-wasm.sh`. Still to do: pass B (the Svelte desktop app with host commands, base href, CSP-safe build, `/sign-in-link-invalid`, the Docker web stage and smoke test) and pass C (the phone layout).
- 2026-11-30, pass B (desktop web app) built: the `content` Permission and the Server name have no endpoint yet, so the web host assumes `content_permission = true` (a 403 from the Server is the only "no") and uses `location.hostname` as the Server name. Checkbox 4 ("Metered-connection and `content` Permission inputs come from the browser and Server") stays unticked until there is an endpoint. Phone layout (pass C) is still to do.
- 2026-11-30, pass B notes: the Type, Flags, elapsed and size cells are English strings from core's `display` module under `TODO(fluent)`, like native, not message ids yet. The User menu items "API tokens" and "Account Saved searches" only show "not available yet" until settings-window/17.
- 2026-11-30, pass B (Svelte desktop web app) committed: `web/` builds with `npm run build` into `web/dist`, which the Server embeds. The page runs the model through wasm, renders every desktop view-state element, and executes host commands (NDJSON search with cancel, SSE with backoff and resync, clipboard, downloads, localStorage, account Saved searches, password sign-in, `/sign-in-link-invalid`). Key meaning comes from the model (`claims_key`), and shared display texts live in core `display.rs`. The Dockerfile has a web stage and `scripts/docker-smoke.sh` checks the app, but neither Docker nor a real browser was run. Still to do: pass C (the phone layout).
