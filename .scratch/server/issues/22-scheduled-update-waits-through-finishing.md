# 22: A scheduled Update that lands in Finishing waits instead of being skipped

**What to build:**
- server/19 added a `Finishing` phase between an Update's end and the release of its Database's Update lock (`updates.rs`, `Phase::Finishing`).
- A manual trigger arriving in that window waits for the release for at most `FINISHING_WAIT` (5 s), and only then gets 409.
- The scheduler does not wait. A scheduled Update that lands in the window is skipped, so the Database waits a whole schedule interval for its next Update.
- Make the scheduler wait through `Finishing` the same way, and run the Update once the lock is free. Share the waiting code with the manual trigger rather than copying it.
- A Database that is `Queued` or `Running` (not `Finishing`) is still skipped by the scheduler, as today. Only the short `Finishing` window waits.

**Blocked by:** none

**Status:** done

- [x] A scheduled trigger that arrives while the Database is `Finishing` starts its Update once the lock is released
- [x] A scheduled trigger that arrives while the Database is `Running` is still skipped
- [x] Tests cover both, deterministically. Use the `after_record` hook from server/19, not sleeps.

## Comments

- 2026-12-05, orchestrator: filed from the search-window/21 review, a finding that was left unfixed. The user asked for it to be fixed.
- 2026-12-05, orchestrator: done.
  - **How it works:** `run_due_updates` tries the trigger as before. When the Database is `Finishing`, it spawns a task that calls `trigger_update_when_free`, the manual trigger's wait (at most `FINISHING_WAIT`). The wait runs off the tick, so other due Databases still start on time. `Queued` and `Running` are still skipped. Both paths log through `log_scheduled_outcome`.
  - **Tests:** `a_due_schedule_waits_for_a_database_whose_update_is_being_recorded` holds an Update at the `after_record` hook, lets the schedule fall due, then releases it. The existing `a_due_schedule_skips_a_database_whose_update_is_still_running` covers `Running`.
  - **Known limit:** the new test relies on less than 5 s of real time between the tick and the release, a window of a few milliseconds. Removing it would need a paused clock or a configurable `FINISHING_WAIT`, so it was left as is.
