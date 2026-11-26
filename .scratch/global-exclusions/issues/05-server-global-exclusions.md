# 05: Server-wide Global exclusions: state, seed, env and admin API

**What to build:** The Server keeps one Global exclusion list in its SQLite state and applies it to every Root of every Database it updates, together with `global_exclude` per Root.
- The seed file's top-level `exclude` sets it and marks it `managed_by: "seed"`. `LOCATE64_EXCLUDE` (comma-separated, empty means unset) sets it with `managed_by: "env"` and takes precedence, as for other keys. A managed list is overwritten on every start.
- Admin endpoints: `GET /api/v1/admin/exclude` → `{patterns, managed_by}`, and `PUT /api/v1/admin/exclude` with `{patterns}`. The PUT returns a 400 with per-pattern problems when patterns are invalid, and a refusal when the list is managed.
- Roots in `GET/PUT /api/v1/admin/databases` and in the seed file gain `global_exclude` (default `true`).
- `LOCATE64_DATABASE_<NAME>_EXCLUDE` keeps its current meaning.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] A Server Update skips paths matching the global list in every Database
- [ ] `global_exclude = false` on a Root (seed or admin PUT) opts it out
- [ ] Seed and env set the list and mark it managed; env wins over seed
- [ ] PUT on a managed list is refused; PUT with an invalid pattern is a 400 naming it
- [ ] Non-Admins get the usual 403
- [ ] Tested in the existing `seed.rs` and admin-endpoint test styles

## Comments

- From global-exclusions/02 review: `seed.rs` passes the whole seed table to `Config::parse`, so the seed's top-level `exclude` is already validated (an invalid pattern stops the Server with the "global exclusion list" error), but valid patterns and a Root's `global_exclude = false` are dropped because `SeedRoot` only copies `r.exclude()`. Carry `Config::exclude()` and `RootDef::global_exclude()` through `SeedDatabase`/`SeedRoot` here.
