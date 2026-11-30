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

## Comments

### Pass A (non-Admin web sections)

Rendered and executed: the settings page at the `settings` client route, reached from the User menu's "API tokens" and "Saved searches" items (and by URL), with Back to the search window. Sections: Remap rules (list, add, edit, move, remove, test a path; kept in `localStorage` per Server, restored on reload), Appearance (theme, language; the page's colours follow the model's resolved scheme at every page, the language carries over to the search window), History (limit with validation, Clear History with confirmation), API tokens (list with dates by `Intl.DateTimeFormat`, revoke, reload, errors) and a Saved searches link that returns to the search window (where the account Saved searches are listed). `locate64-wasm` exposes `SettingsWindowModel` (`drain_commands`/`dispatch`/`view`); core's settings types gained serde derives (Serialize for views and commands, Deserialize for events and `Platform`) and nothing else. The Admin section is not rendered (pass B): the model is made with `admin_servers` already, so `sections` and `admin` are in the view; the host ignores the Admin commands. The one-time sign-in link dialog (note above) belongs to pass B.

Core changes of pass A beyond the page (after review): the serde derives of the settings types (and `Platform`'s `serde(default)`) sit behind a new `json` cargo feature of `locate64-core` (`cfg_attr`), enabled only by `locate64-wasm`; the types that gained derives outside `settings_window` are `TransformPreset`, `RemapRuleText` and `TokenStorage` (`config.rs`), `PathState` (`search_window.rs`), `UpdateField` (`update_control.rs`), and `Fingerprint` (de)serializes as its `AA:BB:..` text. The search window has a History limit input (`Platform.history_limit`, `HistoryLimitChanged`, command `StoreHistory`; the native GUI passes `[history] limit` through `history_limit_from_text` and its History file keeps that many), and the settings model keeps the add-a-rule row (`RemapServerView::new_from`/`new_to`, event `RemapNewRuleEdited`).

