# 07: Settings window: Global exclusions block in Admin → Databases

**What to build:** Reuse the block from 04 at the top of the Server's Admin → Databases section, in the desktop GUI and the web UI. It is backed by the endpoints from 05 rather than `config.toml`: add with validation, remove, the preset button, the hint, and "Update all now" (triggers an Update of every Server Database). When `managed_by` is set, the block is read-only with the reason, using the existing `managed.rs` wording. The Server Root edit form gets the "Use global exclusions" switch.

**Blocked by:** 04, 05

**Status:** done

- [x] The block lists the Server's patterns and saves edits through `PUT /api/v1/admin/exclude`
- [x] A 400 shows per-pattern problems inline
- [x] A managed list is read-only with "set by the seed file" / "set by an environment variable"
- [x] "Update all now" triggers an Update of every Server Database
- [x] The Root form's switch round-trips `global_exclude`
- [x] Model tested in the `server_databases` test style
- [x] GUI and web checked by eye

## Comments

- 2026-11-29: Model and GUI host wire done. `ServerGlobalExclusionsView` embeds the local `GlobalExclusionsView` (plus `pattern_errors`, `managed_by`/`managed_reason`, `read_only`, `loaded`, `saving`), so one renderer can serve both blocks. Add is checked with `exclusions::with_pattern` before any PUT; the server's 400 `patterns[N]` problems are mapped onto the add field or the listed rows; a 409 `exclude_managed` is its own `AdminFailure::ExcludeManaged` and triggers a re-read; one change in flight at a time. The host maps `GetExclude`/`SetExclude` to `GET`/`PUT /api/v1/admin/exclude` and round-trips each Root's `global_exclude` (missing = true).
- Still open: rendering. The Slint settings window has no Server Admin section yet (`admin_servers` is empty in `settings_app.rs`), so there is nowhere to put the block; that comes with settings-window/16's Admin pass. The web part waits for settings-window/17. Reuse the local block's `LineKind::Global*` lines and callbacks when rendering.


- GUI pass (Slint, Server administration → Databases): the Server's Global exclusions block renders through Slint components shared with the local block (`GlobalHeaderView`, `GlobalPatternView`, `GlobalToolsView`, `UpdateControls`); the Admin rows use their own `AdminKind`/`AdminAct` vocabulary (`settings_admin_rows.rs`) instead of reusing `LineKind::Global*`. Checked by eye in the GUI against a local Server:
  - adding a pattern; the inline error for an invalid one, which clears when the field is cleared;
  - the preset adds its entries in order and is idempotent; Remove works;
  - "Update all now" applies the list;
  - a Root's "Use global exclusions" switch round-trips;
  - an env-managed list shows read-only with its reason, and "Update all now" stays enabled.
  An add-field error now clears on edit in both blocks, while list and call errors stay (model flag `exclude_error_is_about_add`). Still open: the web half (waits for settings-window/17), so "GUI and web checked by eye" stays unticked.
- Done (2026-12-01): web half checked by eye against a local Server in the browser:
  - an invalid pattern ("foo[") shows its error inline, and the error clears when the field is emptied;
  - the preset is idempotent; Remove works; the list survives a reload;
  - a new Database applies the Global exclusions by default, and "Update all now" skips the excluded directory (the history says so);
  - a Root's "Apply the Global exclusions" switch round-trips (`global_exclude: false` stored; Edit shows it unchecked).
  Found along the way: after a very fast Update, the Admin row keeps "Update queued" and the history doesn't refresh until Reload. Filed as `.scratch/update-control/issues/08`.
