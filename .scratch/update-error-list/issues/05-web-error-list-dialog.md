# 05: wasm `ErrorListModel` and the web app's Error list dialog

**What to build:** Expose `ErrorListModel` through `locate64-wasm` like `SettingsWindowModel` (constructed from the fetched bytes). `AdminUpdateHistory.svelte` shows "Show all…" on the record marked `error_list`. It opens a dialog that fetches `/api/v1/admin/databases/{name}/errors`, builds the model and renders a windowed list (only the visible rows in the DOM), with filter, open/close, total count and "Copy all". Labels in `messages.ts` (en, de). Rebuild the wasm with `build-wasm.sh`.

**Blocked by:** 02, 03

**Status:** ready-for-agent

- [ ] jsdom: the link appears only on the marked record
- [ ] The dialog renders only a window of rows for a large list, and scrolling asks for the next window
- [ ] Filter and open/close go through the model; Copy all writes the clipboard
- [ ] 404 and network errors show a message, not an empty dialog

## Comments
