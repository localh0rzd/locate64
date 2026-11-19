# 17: Svelte web app renders the search-window model (desktop and mobile)

**What to build:** The web app runs the model through `locate64-wasm` and renders its view state, executing host commands (fetch/NDJSON with AbortController, SSE, OPFS sync, clipboard, downloads, `locate64://` links, localStorage persistence). On phones: Query field, sideways-scrolling chip row, two-line rows (name + icon; path · size · date), Sources and Preview as sheets, Action bar stuck to the bottom. No behaviour is decided in Svelte.

**Blocked by:** 01–15 (renders what they provide; can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] The model is exposed through `locate64-wasm` with the same events and view state as native
- [ ] Every view-state element listed in the spec has a desktop rendering, including the web header
- [ ] Phone layout uses two-line rows, sheets and a bottom Action bar; no Details table on phones
- [ ] Metered-connection and `content` Permission inputs come from the browser and Server
- [ ] No sorting, chip or enablement logic in Svelte code
