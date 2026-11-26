# 07: Settings window: Global exclusions block in Admin → Databases

**What to build:** Reuse the block from 04 at the top of the Server's Admin → Databases section, in the desktop GUI and the web UI. It is backed by the endpoints from 05 rather than `config.toml`: add with validation, remove, the preset button, the hint, and "Update all now" (triggers an Update of every Server Database). When `managed_by` is set, the block is read-only with the reason, using the existing `managed.rs` wording. The Server Root edit form gets the "Use global exclusions" switch.

**Blocked by:** 04, 05

**Status:** ready-for-agent

- [ ] The block lists the Server's patterns and saves edits through `PUT /api/v1/admin/exclude`
- [ ] A 400 shows per-pattern problems inline
- [ ] A managed list is read-only with "set by the seed file" / "set by an environment variable"
- [ ] "Update all now" triggers an Update of every Server Database
- [ ] The Root form's switch round-trips `global_exclude`
- [ ] Model tested in the `server_databases` test style; GUI and web checked by eye
