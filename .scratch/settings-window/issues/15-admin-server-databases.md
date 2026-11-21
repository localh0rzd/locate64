# 15: Admin: Server Databases, schedules, Updates and suggested Remap rules

**What to build:** Manage the Server's Databases, Roots (Scan and Published path), Transforms and schedules; trigger an Update and show progress; Update history with errors; suggested Remap rules per Database. Add a `managed_by: seed|env|null` marker to the Server's Databases and Users responses, and render managed fields read-only with an explanation (stories 59–63).

**Blocked by:** 13; external prerequisite: `.scratch/server/issues/05` and `08`

**Status:** done

- [x] Server: a seeded or env-set field reports its `managed_by` value over HTTP
- [x] Model: managed fields are read-only with the reason
- [x] Trigger Update, progress and history render from scripted responses

## Comments

- Server: Databases report `managed_by` for the definition (Roots, Transform, options: `env` when a `LOCATE64_DATABASE_<NAME>_*` variable other than SCHEDULE is set or `LOCATE64_DATABASES` added the name, else `seed`, null when created through the API) and `schedule_managed_by` separately (set only when the seed or `..._SCHEDULE` states a schedule). Users report `managed: {password, disabled, rules, exists}` (each `seed`, `env` or null; `exists` is `seed` for any User the seed lists; the seed overwrites only what it states; the Admin's password is `env`/`seed`). On `GET /api/v1/admin/databases[/{name}]` and `GET /api/v1/users`.
- Model/host: Databases part in `settings_window/server_databases.rs`; progress is the Databases list's `update_state` polled with `ServerUpdateProgressRequested` (the SSE events of server/09 are not used); when an Update finishes the model reads its history.
- Not done: Slint rendering, English text, web host (settings-window/16).

