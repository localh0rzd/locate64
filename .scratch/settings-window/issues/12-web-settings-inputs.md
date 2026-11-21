# 12: Web settings page

**What to build:** With the web platform input, native-only sections (Databases/Roots, Servers, thumbnails, schedules) are hidden; the page shows Remap rules, Appearance/language, History, API tokens and account Saved searches links, and "Search locally": Databases with toggles, Export sizes, storage used and the browser's quota from a storage-estimate command (stories 45, 50–51).

**Blocked by:** 10, 11; external prerequisite: `.scratch/export-sync/issues/10`

**Status:** ready-for-agent

- [ ] Native-only sections are absent on web
- [ ] Storage estimate and per-Database usage render
- [ ] Toggles emit the same sync/delete commands as the sidebar toggle

## Comments

- From settings-window/11: the web has no config file, so Appearance (theme, language) and History (limit) need web storage there, e.g. Store/Load commands like Remap's `remap_in_web_storage` (the model currently writes `[appearance]` and `[history]` to the config document). Deferred to this ticket. Thumbnail settings are native-only (`Platform.native_thumbnails` false on the web).
