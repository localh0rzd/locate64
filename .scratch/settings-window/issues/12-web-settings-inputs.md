# 12: Web settings page

**What to build:** With the web platform input, native-only sections (Databases/Roots, Servers, thumbnails, schedules) are hidden; the page shows Remap rules, Appearance/language, History, API tokens and account Saved searches links (story 45). The "Search locally" section (stories 50–51) moved to settings-window/23 on 2026-11-30, so that the first web release ships without local search.

**Blocked by:** 10, 11

**Status:** done

- [x] Native-only sections are absent on web
- [x] Appearance, language and History persist in web storage across reloads (see the comment from settings-window/11)
- [x] No "Search locally" section while `Platform.local_search` is off (add `local_search: bool` to `settings_window::Platform`, false on native and in the first web release)

## Comments

- From settings-window/11: the web has no config file, so Appearance (theme, language) and History (limit) need web storage there, e.g. Store/Load commands like Remap's `remap_in_web_storage` (the model currently writes `[appearance]` and `[history]` to the config document). Deferred to this ticket. Thumbnail settings are native-only (`Platform.native_thumbnails` false on the web).
- 2026-11-30, done (model only; settings-window/17 renders it): `Platform { web, local_search }` (a web platform forces web Remap storage and turns off native thumbnails, schedules and protocol registration), `ViewState.sections` (web: Remap, Appearance, History, ApiTokens, SavedSearches, then Admin; `SearchLocally` only with `local_search`). On the web, Appearance and History go through `LoadPreferences` → `PreferencesLoaded(StoredPreferences)` and `StorePreferences` instead of `WriteConfig`; only the first answer counts, and it is merged with choices made before it arrived. The User's own API tokens are a model view (`ViewState.own_tokens`, `ListOwnTokens`/`RevokeOwnToken` against `GET`/`DELETE /api/v1/tokens`, reload after a failure); Saved searches is a section marker (link) only. No wasm binding yet, and the `settings-tokens-error-*` ids have no Fluent entries yet.
