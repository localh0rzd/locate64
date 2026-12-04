# 19: An Update shows as succeeded before its Database is free again

**What to build:** Record a finished Update in the history only once the Database's Update lock is released (or let a trigger that arrives in between queue instead of failing), so a client that sees "succeeded" and triggers again does not get 409. Found while fixing the flaky gui test `sync_http::a_client_pinned_to_a_removed_version_recovers_in_one_sync` (packaging-deployment/02 review); the test now also waits for `update_state == "idle"`.

**Blocked by:** none

**Status:** done

- [x] A trigger sent right after the history shows the last Update as finished is accepted
- [x] A test covers the window between the history entry and the lock release

## Comments

Only the manual HTTP trigger waits through the `Finishing` phase (up to a few seconds, then 409); the scheduler skips the Database, and DELETE gets 409 `update_in_progress`.

- 2026-12-04, orchestrator: done.
  - **How it works now:** a finished Update enters a `Finishing` phase, and `run_update` goes `after_update` → finishing → `record_update` → publish the events → release. A manual trigger in that window waits on a Notify for the release, for at most 5 s (`FINISHING_WAIT`), then returns 409. A stop in that window gets 409 `not_running`.
  - **Tests:** the window is covered deterministically by the `after_record` test hook. The extra idle wait in gui `sync_http.rs` is removed.
  - **Not covered:** no test exercises the 5 s timeout.
  - **Still possible:** the database status can read "running" when `update_finished` arrives. That was already so before this change, and the settings window's 1 s poll corrects it.
