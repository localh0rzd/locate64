# 02: Server: store the Admin's Web links and put them on Hits

**What to build:** The `web_links` table (`id`, `prefix`, `url`, `owner` null for the Admin), a store migration, the seed key `web_links = [{ prefix, url }]` (idempotent like the other seeded settings), `GET /api/v1/web-links` (`{ admin: [...] }` for now) and Admin-only `PUT /api/v1/admin/web-links` replacing the list with per-row field errors (`invalid_prefix`, `invalid_url`, `duplicate_prefix`). Search, paged search and Streaming mode set `web_link` on each Hit through core's `web_link`. Audit line on change. See spec stories 1, 2, 5, 11.

**Blocked by:** 01

**Status:** done

- [x] A Hit under a linked prefix carries the encoded address in all three search modes
- [x] `PUT` by a non-Admin is 403; field errors name the row and the code
- [x] Seeding twice leaves one copy; an Admin edit survives a restart with the seed file unchanged

## Comments

- 2026-12-08, done: store migration 12, `web_links_api.rs`, validation in `definitions.rs::check_web_links`. The seeded list is stored only when it differs from the one last applied (`server_settings.web_links_seeded`), so an Admin edit survives a restart; documented in deployment.md. `GET` already returns `own` (always empty until 03) and resolution already merges own rows. The Guest gets `{admin: []}`: per-prefix visibility is ticket 03's (an early filter leaked prefixes under a whole-Database grant or a deny, so it was removed).
