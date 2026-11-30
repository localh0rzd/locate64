# 23: Web settings: the "Search locally" section

**What to build:** The "Search locally" section of the web settings page, split out of 12 on 2026-11-30 so that the first web release (the Server + web app MVP in `.scratch/roadmap.md`) ships without local search. It lists the Databases with their toggles and Export sizes, the storage used and the browser's quota from a storage-estimate command (stories 50–51), and is shown only when `Platform.local_search` is on.

**Blocked by:** 12. External prerequisites: `.scratch/export-sync/issues/10`, `.scratch/search-window/issues/20`

**Status:** ready-for-agent

- [ ] Hidden while `Platform.local_search` is off
- [ ] Storage estimate and per-Database usage render
- [ ] Toggles emit the same sync/delete commands as the sidebar toggle (search-window/20)
