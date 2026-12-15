# 04: Web app renders Web folder links

**What to build:** The Svelte app shows the two new actions in the row menu, the Action bar and the Preview (`web/src/components/Preview.svelte`, after the Copy web link button, with the same gating pattern on `has_web_folder_link` and the action being enabled). Opening and copying reuse the existing `OpenUrl` / `CopyToClipboard` execution. No `style=` markup (CSP).

**Blocked by:** 02

**Status:** ready-for-human

- [x] jsdom: the Preview buttons send `OpenWebFolderLink` / `CopyWebFolderLink`; `window.open` gets the folder address; the clipboard gets the deduplicated lines
- [x] jsdom: a Hit without the field shows neither button
- [ ] Hand check against a running Server with a copyparty-style link, including Ctrl+Shift+K left to the browser when nothing is selected

## Comments

- 2026-12-15, orchestrator: Preview gains the two buttons; the Action bar and the row menu (`Results.svelte`) draw the model's actions generically. End-to-end tests in `web/tests/app.test.ts` with the real model: row menu items, one clipboard line for two Hits in one folder, `window.open` with the folder address, Ctrl+Shift+K left to the browser with nothing selected. Web suite 726/726, svelte-check clean. Only the hand check against a running Server is left.
