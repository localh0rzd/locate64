# 12: Web settings page

**What to build:** With the web platform input, native-only sections (Databases/Roots, Servers, thumbnails, schedules) are hidden; the page shows Remap rules, Appearance/language, History, API tokens and account Saved searches links (story 45). The "Search locally" section (stories 50–51) moved to settings-window/23 on 2026-11-30, so that the first web release ships without local search.

**Blocked by:** 10, 11

**Status:** ready-for-agent

- [ ] Native-only sections are absent on web
- [ ] Appearance, language and History persist in web storage across reloads (see the comment from settings-window/11)
- [ ] No "Search locally" section while `Platform.local_search` is off (add `local_search: bool` to `settings_window::Platform`, false on native and in the first web release)

## Comments

- From settings-window/11: the web has no config file, so Appearance (theme, language) and History (limit) need web storage there, e.g. Store/Load commands like Remap's `remap_in_web_storage` (the model currently writes `[appearance]` and `[history]` to the config document). Deferred to this ticket. Thumbnail settings are native-only (`Platform.native_thumbnails` false on the web).
