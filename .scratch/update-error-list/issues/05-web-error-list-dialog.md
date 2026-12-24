# 05: wasm `ErrorListModel` and the web app's Error list dialog

**What to build:** Expose `ErrorListModel` through `locate64-wasm` like `SettingsWindowModel` (constructed from the fetched bytes). `AdminUpdateHistory.svelte` shows "Show all…" on the record marked `error_list`. It opens a dialog that fetches `/api/v1/admin/databases/{name}/errors`, builds the model and renders a windowed list (only the visible rows in the DOM), with filter, open/close, total count and "Copy all". Labels in `messages.ts` (en, de). Rebuild the wasm with `build-wasm.sh`.

**Blocked by:** 02, 03

**Status:** done

- [x] jsdom: the link appears only on the marked record
- [x] The dialog renders only a window of rows for a large list, and scrolling asks for the next window
- [x] Filter and open/close go through the model; Copy all writes the clipboard
- [x] 404 and network errors show a message, not an empty dialog

## Comments

- 2026-12-24, orchestrator: landed after one review round; screenshots (light, dark, phone) looked at.
  - The message is on the group rows; below them it is in the tooltip and in a path row's accessible name. A path row shows no count.
  - Headless Chromium, 200,000 errors: first rows after 0.6 to 1.1 s, "Loading…" painted before it, a filter keystroke 10 to 135 ms after a 150 ms debounce. The model is built on the main thread.
  - A list that is gone (404) shows a message; the history behind the dialog is not reloaded.
  - Left for later: `aria-setsize` / `aria-posinset` (the core's `ErrorRow` does not carry the position), reading a shortened path on touch (only "Copy all" shows it), and one shared Tab trap for the three dialogs that have their own.
