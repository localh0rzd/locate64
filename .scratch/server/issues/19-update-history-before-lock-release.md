# 19: An Update shows as succeeded before its Database is free again

**What to build:** Record a finished Update in the history only once the Database's Update lock is released (or let a trigger that arrives in between queue instead of failing), so a client that sees "succeeded" and triggers again does not get 409. Found while fixing the flaky gui test `sync_http::a_client_pinned_to_a_removed_version_recovers_in_one_sync` (packaging-deployment/02 review); the test now also waits for `update_state == "idle"`.

**Blocked by:** none

**Status:** needs-triage

- [ ] A trigger sent right after the history shows the last Update as finished is accepted
- [ ] A test covers the window between the history entry and the lock release

## Comments
