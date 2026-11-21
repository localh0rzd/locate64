# 14: Admin: Access rules, subtree picker and Rule-set preview

**What to build:** Per-Database Access-rule editor (allow/deny, `metadata`/`content`, subtree or whole Database); subtree picker browsing the Database via the search API (`type:dir path:<prefix>`) as the Admin; effective Rule-set preview ("what does Alice see?") as a small tree; overlapping rules explained with "deny wins" (stories 55–58).

**Blocked by:** 13; external prerequisite: `.scratch/server/issues/04`

**Status:** done

- [x] Picker issues the directory searches and lists children
- [x] Rule CRUD emits the right calls; the preview renders from a scripted response
- [x] A deny inside an allow is annotated

## Comments

- Model: `crates/locate64-core/src/settings_window/access.rs` (state, views, overlap notes, picker); events and wiring in `settings_window.rs`; the calls travel as `AdminAction::Access(AccessAction)` through the existing `AdminRequest` / `AdminResponded`. Host: `crates/locate64-gui/src/settings.rs` (`admin`, `browse_pages`). Tests: `crates/locate64-core/tests/settings_window_access.rs`, `crates/locate64-gui/tests/settings.rs`.
- The Admin has no rules (the Server refuses them with `admin_protected`); the model refuses locally and shows the error without a call.
- Picker: a search as the Admin (`type:dir path:"<prefix>"`, values quoted and escaped, `stream: false`), children derived from the next path segment, up to 10 result pages read, then `truncated`. The top level has no `path:`.
- Late answers for a previously selected User, or an abandoned picker folder, are dropped.
- Deferred: Fluent text for the new ids (`settings-access-*`, with settings-window/16), Slint rendering (16), the web host.
