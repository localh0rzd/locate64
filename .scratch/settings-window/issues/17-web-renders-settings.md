# 17: Web UI renders the settings model

**What to build:** The Svelte settings page renders the model (through `locate64-wasm`) and executes its commands (web storage, storage estimate, Server calls). No logic in the UI.

**Blocked by:** 01, 10–15 (can start on 01 and grow alongside)

**Status:** ready-for-agent

- [ ] Web sections render and edit, including the Admin section for an Admin
- [ ] Remap rules persist across reloads in browser storage

## Notes

- The one-time sign-in link of a User (settings-window/21) shows as a modal dialog over the settings page, with the User's name, the URL, the expiry, Copy and Close; Close sends `AdminSignInLinkDismissed`.

## Note (settings-window/22)

The web host formats dates with the browser's `Intl.DateTimeFormat`, not the Rust `format::date_time_text` the desktop GUI uses (chrono with OS locale).
