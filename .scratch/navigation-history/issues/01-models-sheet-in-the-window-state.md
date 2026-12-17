# 01: Models: the open phone sheet joins the Window state

**What to build:** In `crates/locate64-core`:
- `window_state.rs`: `WindowState` gains the open sheet; fragment key `sheet` (`preview`, `sources`), left out when none is open. Unknown values are ignored like any other.
- `search_window.rs`: `window_state` writes `sheet` while a phone sheet is open; `WindowStateRestored` opens the sheet on a phone (ignored when not on a phone, or when the sheet cannot open there, as `toggle_sheet` decides).
- Amend `.scratch/window-state/spec.md` (the phone sheet is now part of the Window state) and the **Window state** entry in `CONTEXT.md`.

See spec "The open phone sheet joins the Window state".

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Core: `sheet` round-trips; no sheet gives no key
- [ ] Model: `window_state` follows a sheet opening and closing
- [ ] Model: a restored `sheet` opens it on a phone, and is ignored on a desktop

## Comments
