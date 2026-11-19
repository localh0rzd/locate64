# 04: Users, Access rules and Rule-set enforcement in search

**What to build:** Admin APIs for Users (create, rename, disable, delete) and Access rules per Database (whole-Database grant/withhold; subtree allow/deny by Published path, deny wins; Permission `metadata` or `content`). The Access module computes each User's effective Rule set with a stable identity and evaluates searches on the core filtered view for that Rule set, cached by (Index version, Rule-set identity) with LRU eviction (ADR-0007). Hits, Hit totals and Folder sizes include only visible Entries, and no ancestors outside an allowed subtree appear. Rule changes apply on the next request. An Admin-only endpoint previews a User's effective Rule set.

**Blocked by:** 01; external prerequisite: core Rule-set filtering (`.scratch/folder-size/issues/04`)

**Status:** done

- [x] A User without access to a Database gets no Hits from it
- [x] Subtree allow shows only that subtree, with no ancestors above it
- [x] Deny inside allow hides the denied subtree, including from Hit totals and Folder sizes
- [x] Two Users with identical rules get identical results (sharing the cached view); different rules give different totals
- [x] Changing or revoking a rule takes effect on the next request
- [x] Disabled Users can't sign in or use tokens
- [x] Non-Admins get 403 on User and Access-rule endpoints
- [x] The effective Rule-set preview matches what the User actually sees

## Comments

- From server/02: seeding Users and Access rules (story 3) is not done yet; the seed reconcile in `seed.rs`/`store.rs` should also seed them here. `the_admin_searches_every_database` (tests/first_run.rs) is trivially true until restricting rules exist; re-check Admin bypass once they do.

- Implemented (uncommitted): Users CRUD, Access rule CRUD, effective Rule-set preview (`GET /api/v1/users/{name}/effective-rules`), seeding of Users and rules (also via `[users.<name>]` in the seed file), core `RuleSet` identity (sorted, deduplicated, `Hash`), `Index::filtered`, `Databases::restricted`, and the LRU view cache keyed by (Database, Index version, Rule set).
- Deferred: the Permission `content` is stored, validated and previewed but nothing enforces it yet (needs the content-access spec); the cache's size and evictions are not yet exposed in logs or a metrics endpoint (spec "Further Notes", belongs with structured logging); rule-change audit logging (story 79) likewise; no `LOCATE64_*` environment variables for Users (seed file and API only).
- A seeded User's `disabled` flag and `rules` are reconciled only when the seed states them; a stated value wins on every start (even over an API change) and is logged.
- Follow-up: `LOCATE64_*` environment variables for Users and rules are not done.
