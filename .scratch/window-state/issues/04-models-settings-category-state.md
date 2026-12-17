# 04: Models: the Settings category in the Window state

**What to build:** In the settings model:
- view field `window_state: string`: `cat=<category>` while the dialog is open, `""` while it is closed (via 01's module);
- restoring: when the page loads on `/settings` with a hash, the category in `cat` is opened (`SettingsOpened`'s category, or an event that reads the fragment: choose and note it in Comments). A category the viewer does not have (Guest, non-Admin) opens the first, as an unknown one does today. Keys other than `cat` are ignored.
- `web/src/lib/types.ts` mirrors the field; the wasm boundary passes it.

See spec story 6 and "Restoring (settings model)".

**Blocked by:** 01

**Status:** done

- [x] `window_state` follows the open category and is empty when the dialog is closed
- [x] Restoring opens the named category; an unavailable one opens the first
- [x] wasm boundary test for the field

## Comments

- Restoring mechanism: a new event `WindowStateRestored { state: String }` (the whole fragment), not `SettingsOpened`'s category. The web app hands the same fragment to both models (spec), so the settings model parses `cat` itself with `WindowState::from_fragment`; the web app needs no category-name table. It behaves as `SettingsOpened { category }` (opens the dialog, unavailable or missing category opens the first). `window_state` is empty until the dialog is opened (`SettingsOpened`, `CategoryChosen`, `WindowStateRestored`) and after `SettingsClosed`, so a settings model created at page load adds nothing to the hash.
- Contract for ticket 05: a page loaded on `/settings` sends no `SettingsOpened`, so `dialog_open` stays false and `window_state` is `""` while the dialog shows. On boot on `/settings` the web app must send `WindowStateRestored { state: <hash, possibly empty> }` to the settings model.
