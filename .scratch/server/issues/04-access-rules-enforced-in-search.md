# 04: Users, Access rules and Rule-set enforcement in search

**What to build:** Admin APIs for Users (create, rename, disable, delete) and Access rules per Database (whole-Database grant/withhold; subtree allow/deny by Published path, deny wins; Permission `metadata` or `content`). The Access module computes each User's effective Rule set with a stable identity and evaluates searches on the core filtered view for that Rule set, cached by (Index version, Rule-set identity) with LRU eviction (ADR-0007). Hits, Hit totals and Folder sizes include only visible Entries, and no ancestors outside an allowed subtree appear. Rule changes apply on the next request. An Admin-only endpoint previews a User's effective Rule set.

**Blocked by:** 01; external prerequisite: core Rule-set filtering (`.scratch/folder-size/issues/04`)

**Status:** ready-for-agent

- [ ] A User without access to a Database gets no Hits from it
- [ ] Subtree allow shows only that subtree, with no ancestors above it
- [ ] Deny inside allow hides the denied subtree, including from Hit totals and Folder sizes
- [ ] Two Users with identical rules get identical results (sharing the cached view); different rules give different totals
- [ ] Changing or revoking a rule takes effect on the next request
- [ ] Disabled Users can't sign in or use tokens
- [ ] Non-Admins get 403 on User and Access-rule endpoints
- [ ] The effective Rule-set preview matches what the User actually sees

## Comments

- From server/02: seeding Users and Access rules (story 3) is not done yet; the seed reconcile in `seed.rs`/`store.rs` should also seed them here. `the_admin_searches_every_database` (tests/first_run.rs) is trivially true until restricting rules exist; re-check Admin bypass once they do.
