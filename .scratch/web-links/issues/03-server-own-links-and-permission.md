# 03: Server: a User's own Web links

**What to build:** `owner`-scoped rows: `PUT /api/v1/web-links/own` (any signed-in User; 401 for the Guest) replaces the caller's own list; `GET /api/v1/web-links` answers a User with `{ admin, own }` and the Guest with the Admin's links whose prefix it can see. Resolution per Hit uses the Admin's plus the viewer's own rules. A Hit on which the viewer's Permission is `metadata` still gets its `web_link` (spec, "Permission"). Deleting a User deletes their links. See spec stories 9, 11, 12.

**Blocked by:** 02

**Status:** done

- [x] A User's own link overrides the Admin's for them only; another User still gets the Admin's
- [x] A `metadata`-only Hit carries its link for the Guest and for a User
- [x] The Guest's `GET /web-links` hides prefixes outside its rules
- [x] Deleting a User drops their links

## Comments

- 2026-12-08, from 02: `GET /web-links` already answers `{admin, own}` for Users and `web_link_rules` already merges own rows (owner column, cascading on user delete/rename); test them here. The Guest gets `{admin: []}` until this ticket filters by what it can see. Mind whole-Database grants and denies, which a first attempt leaked through.

- 2026-12-08: done. `PUT /api/v1/web-links/own` (audit `web_links.own.change`); the Guest GET lists the Admin links whose prefix lies inside or above a Root of a Database it sees and passes its rules. Ancestor prefixes are shown; a Database with no Roots lists none. Known edge: overlapping Roots with Exclusions can expose a prefix URL (no Entries).
