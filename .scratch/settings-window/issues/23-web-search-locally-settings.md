# 23: Web settings: the "Search locally" section

**What to build:** The "Search locally" section of the web settings page, split out of 12 on 2026-11-30 so that the first web release (the Server + web app MVP in `.scratch/roadmap.md`) ships without local search. It lists the Databases with their toggles and Export sizes, the storage used and the browser's quota from a storage-estimate command (stories 50–51), and is shown only when `Platform.local_search` is on.

**Blocked by:** 12. External prerequisites: `.scratch/export-sync/issues/10`, `.scratch/search-window/issues/20`

**Status:** done

- [x] Hidden while `Platform.local_search` is off
- [x] Storage estimate and per-Database usage render
- [x] Toggles emit the same sync/delete commands as the sidebar toggle (search-window/20)

## Comments

- 2026-12-03, implementation pass.

  Built:
  - Core (ADR-0002, the search window's model): `SearchLocallyListOpened` / `SearchLocallyListClosed` events, `EstimateStorage { sources }` command (emitted on open, and again while the list is open when a sync ends or a toggle goes off), `StorageEstimated { usage, quota, databases: [DatabaseStorage { source, export_size, stored_bytes }] }` event (ignored unless the list is open), `ViewState.search_locally_storage` and `SearchLocally.export_size` / `stored_bytes`. Never asked for the Guest or without `local_search`. Tests in `search_window_web.rs`. The native GUI's exhaustive matches list the new command with the other web-only ones.
  - Web: the Settings page's "Search locally" section (`SearchLocallySettings.svelte`) renders the search window's model (the page passes its `view` and the Host's `send` as the `search` prop), so toggles, confirmation, progress, "Sync now" and warnings are the sidebar's own: the row controls moved into one shared `LocallyControls.svelte` used by both. They go through the same events, the same model and the same controller/kept set, so the two cannot disagree, and the sidebar read after returning to the search window shows the model's current state. The section is in the page only when the settings model lists `SearchLocally`: `buildSettingsPlatform` takes the search window's `localSearch` answer (off for the Guest and a browser without Worker/WebAssembly/OPFS).
  - Host: `LocalSearch` answers `EstimateStorage` from `navigator.storage.estimate()`, the Export sizes from one read of `GET api/v1/databases` (no per-Database `/export` fallback, so opening Settings never makes the Server build an Export; an unbuilt one is unknown), and the Worker's stored bytes only for Databases searched locally or syncing (so opening Settings never starts the Worker for a Database that stores nothing). It waits, bounded, for deletions still running before reading the estimate, bounds the Server read so the quota does not wait on the network, and drops all but the latest of overlapping asks. Any figure it cannot get is null and shown as unknown (stored bytes: "Stored here: unknown", not 0 B).
  - en and de messages (`ui-settings-locally*`).

  Tests: core `search_window_web`, vitest `settings-locally` (real models: hidden when off or Guest, rows and toggles, estimate and sizes, toggles agree with the sidebar, close, German), `local-toggle` (EstimateStorage), `platform`; browser smoke `local-toggle.mjs` now goes through Settings (toggle on there, usage and quota, Export size and stored bytes, turning it off there empties OPFS, the sidebar agrees on return).

  Not done: the browser smoke does not check that the usage drops after the toggle goes off (the figure is too coarse to compare reliably; the ordering is a vitest). The desktop GUI has no matching wording. Not checked in Firefox/Safari.

- 2026-12-03, close-out: two reviews; every finding of the first and the findings of the second are fixed. Full run: `cargo test --workspace` green with the Chrome tests mandatory, clippy and fmt clean, svelte-check 0 errors, vitest 435. The sidebar's confirmation still says "download size".
