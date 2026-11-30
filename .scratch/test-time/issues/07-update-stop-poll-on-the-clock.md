# 07: An Update's stop check runs on the injected clock

**What to build:** Make the stop-file check of a running Update use the clock tests drive, so stop tests don't wait in real time.

**Blocked by:** none

**Status:** needs-triage

test-time/02 asked that the Update's timers "go through a clock/ticker the tests can drive". The throttle uses `options.clock`, but the stop-file check still blocks on `recv_timeout(poll)` in real time (`crates/locate64-core/src/update_runtime.rs`). Only the interval got shorter, through the hidden `poll_interval` option and the CLI's test-only `LOCATE64_UPDATE_POLL_MS`. A test that stops an Update therefore still waits up to one real poll interval.

Also from that ticket's review, and to be judged here: three production changes that were not asked for.

- `publish_latest` now uses `try_lock`.
- `wait_until_idle` sleeps `min(remaining, 100ms)`.
- The CLI has a `LOCATE64_UPDATE_LOCK_RETRIES` hook.

Each is recorded in test-time/02's comments. Confirm each one, or revert it.

Questions for triage:

- Should the stop check use a ticker from the clock, or be woken by the control channel directly, so it doesn't poll?
- If the poll stays, can the env-var hooks go once tests drive the clock?

## Comments

- Filed from the code review of test-time/02–05 (2026-11-30).
