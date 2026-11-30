# 17: Web UI renders the settings model

**What to build:** The Svelte settings page renders the model (through `locate64-wasm`) and executes its commands (web storage, storage estimate, Server calls). No logic in the UI.

**Blocked by:** 01, 10–15 (can start on 01 and grow alongside)

**Status:** done

- [x] Web sections render and edit, including the Admin section for an Admin
- [x] Remap rules persist across reloads in browser storage

## Notes

- The one-time sign-in link of a User (settings-window/21) shows as a modal dialog over the settings page, with the User's name, the URL, the expiry, Copy and Close; Close sends `AdminSignInLinkDismissed`.

## Note (settings-window/22)

The web host formats dates with the browser's `Intl.DateTimeFormat`, not the Rust `format::date_time_text` the desktop GUI uses (chrono with OS locale).

## Comments

### Pass A (non-Admin web sections)

Rendered and executed: the settings page at the `settings` client route, reached from the User menu's "API tokens" and "Saved searches" items (and by URL), with Back to the search window. Sections: Remap rules (list, add, edit, move, remove, test a path; kept in `localStorage` per Server, restored on reload), Appearance (theme, language; the page's colours follow the model's resolved scheme at every page, the language carries over to the search window), History (limit with validation, Clear History with confirmation), API tokens (list with dates by `Intl.DateTimeFormat`, revoke, reload, errors) and a Saved searches link that returns to the search window (where the account Saved searches are listed). `locate64-wasm` exposes `SettingsWindowModel` (`drain_commands`/`dispatch`/`view`); core's settings types gained serde derives (Serialize for views and commands, Deserialize for events and `Platform`) and nothing else. The Admin section is not rendered (pass B): the model is made with `admin_servers` already, so `sections` and `admin` are in the view; the host ignores the Admin commands. The one-time sign-in link dialog (note above) belongs to pass B.

Core changes of pass A beyond the page (after review): the serde derives of the settings types (and `Platform`'s `serde(default)`) sit behind a new `json` cargo feature of `locate64-core` (`cfg_attr`), enabled only by `locate64-wasm`; the types that gained derives outside `settings_window` are `TransformPreset`, `RemapRuleText` and `TokenStorage` (`config.rs`), `PathState` (`search_window.rs`), `UpdateField` (`update_control.rs`), and `Fingerprint` (de)serializes as its `AA:BB:..` text. The search window has a History limit input (`Platform.history_limit`, `HistoryLimitChanged`, command `StoreHistory`; the native GUI passes `[history] limit` through `history_limit_from_text` and its History file keeps that many), and the settings model keeps the add-a-rule row (`RemapServerView::new_from`/`new_to`, event `RemapNewRuleEdited`).

### Pass B (Admin section)

Rendered and executed: the "Administration" section of the settings page for an Admin (absent otherwise), in `web/src/components/admin/` (`Admin`, `AdminUsers`, `AdminCredentials`, `AdminAccess`, `AdminDatabases`, `DatabaseForm`, `RemapSuggestions`, `SignInLinkDialog`). The host (`settings-host.ts`) executes `AdminRequest` through `web/src/lib/admin-api.ts`, which maps each `AdminAction` to the Server's Admin endpoints on the same origin under the base path (cookie session, `x-locate64-csrf` on every non-GET call) and reads the answers into `AdminOutcome` / `AdminFailure` as the GUI host does (`crates/locate64-gui/src/settings.rs`), including the picker's paged search; a 401 ends the session like the own-tokens calls.

- Users: list, create, disable/enable, reset password (form closes when the Server accepted), delete with confirmation, the managed-by reasons from the model.
- Tokens and sessions of a User, revoke / end; the one-time sign-in link in a modal dialog (`role="dialog"`, `aria-modal`, focus on Close, Tab kept inside, Escape closes) with the User's name, URL, expiry (`Intl.DateTimeFormat`), Copy (`navigator.clipboard`) and Close; Close and Escape send `AdminSignInLinkDismissed`. A refused link shows the model's error in the page.
- Access rules: User and Database choosers, rule list with the model's overlap notes and the "deny wins" explanation, add/edit/remove form, subtree picker over the search API (`type:dir`, children, Up, Use this folder), effective Rule-set preview as a tree.
- Server Databases: Global exclusions (add, remove, common development folders, Update all now, managed reason), Database list with state, managed reasons, Update now, Stop (with the model's confirmation flag), the Update progress (details, and a timer that sends `ServerUpdateProgressRequested` while any Update runs), the Update history with its errors, create / edit form (name fixed when editing, managed definition read-only but the schedule editable unless managed, the Server's field problems shown beside the fields), delete with confirmation, and the suggested Remap rules editor (`ServerRemapSuggestionsSet`).
- English and German texts for every id the Admin views can carry are in `messages.ts` (`size` and `duration` placeholder formats added for the Update values).
- Tests: `web/tests/settings-admin.test.ts` (25 tests, real wasm model, fake fetch), shared opener in `web/tests/settings-support.ts`; the size/duration formats in `web/tests/format.test.ts`.

Host-side decisions, as in the GUI (the model has no command for them): the host sends `AdminUsersRequested` and `ServerDatabasesRequested` once per administered Server (the GUI's `sections_to_open`), and polls the Server's Database status every second while an Update line is shown (the GUI's `progress_due`). The password-reset, create-User and rule forms are page state that the host's `AdminResponses` (the answer of each Admin call) empties or closes when the Server accepted the call, as the GUI's `observe` does for those forms. The Database form's draft (a `ServerDatabaseSpec` assembled from the fields) is page state too; it closes when the model's `ServerDatabasesView::saved` grows and stays open on `error` / `field_errors`.

After review: the Transform presets (preset name and Transform ID) come from the model through the new `transformPresets()` export of `locate64-wasm` (boundary test in `crates/locate64-wasm/tests/boundary.rs`), not from a constant in the page. Each Database has an "Update history" disclosure that sends `ServerUpdateHistoryRequested` when opened, with an empty-state line. The suggested Remap rules editor keeps unsaved edits until the Server's rules change by value.

Remap "Import suggested rules" (story 41) now works on the web: the model gained `web_remap_servers` (the Platform's `remap_servers` when Remap rules live in web storage), so `RemapImportRequested` for the page's own Server emits `FetchRemapSuggestions` with the default storage and no pin; a Server that is neither in the config nor a web Remap Server still gets no call. Native behaviour is unchanged. Core test: `the_web_model_imports_suggested_rules_for_its_own_server_only` in `crates/locate64-core/tests/settings_window_remap.rs`. The host executes the command with `GET /api/v1/databases` and `GET /api/v1/databases/{name}/remap-suggestions` (cookie session) and answers `RemapSuggestionsReported`; the Remap section renders `RemapServerView.import*` (button, list with check boxes, add selected, cancel, the model's errors). Not done: Updates UI (update-control/07).
- 2026-11-30: passes A and B are committed; the ticket is done. Follow-ups filed: settings-window/24 (native History limit without a restart) and settings-window/25 (desktop Update history panel). Not tried in a real browser yet, only jsdom.
