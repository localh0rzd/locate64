# 04: Models: the Settings category in the Window state

**What to build:** In the settings model:
- view field `window_state: string`: `cat=<category>` while the dialog is open, `""` while it is closed (via 01's module);
- restoring: when the page loads on `/settings` with a hash, the category in `cat` is opened (`SettingsOpened`'s category, or an event that reads the fragment: choose and note it in Comments). A category the viewer does not have (Guest, non-Admin) opens the first, as an unknown one does today. Keys other than `cat` are ignored.
- `web/src/lib/types.ts` mirrors the field; the wasm boundary passes it.

See spec story 6 and "Restoring (settings model)".

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] `window_state` follows the open category and is empty when the dialog is closed
- [ ] Restoring opens the named category; an unavailable one opens the first
- [ ] wasm boundary test for the field

## Comments
