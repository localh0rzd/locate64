# Tests do not wait for time to pass

## Problem

On 2026-11-30 a full `cargo test --workspace` sat for over 20 minutes with no CPU and no IO. A Server events test had failed an assertion under load while its test `Gate` still held an Update thread; the `Gate` is opened only by a call at the end of the test, so the thread blocked for ever and dropping the tokio runtime waited on it. In the same run `cli::a_stopped_update_reports_cancelled_and_exits_130` failed because its fixed sleeps (1 s, then 2.5 s) were not enough under load.

About 60 places in the tests sleep or wait a fixed real time, from 5 ms poll loops to 5 s waits, mostly to let a timer in the code under test fire (stop-file polling, progress throttling, TTLs, peer timeouts) or to show that something does *not* happen within a window. Under a loaded machine these are both slow and flaky.

## Rule

A test never waits for wall-clock time to pass so that the code under test sees time pass. Instead:

- **Time the code reads** comes from an injected clock the test moves (`locate64_server::ManualClock` / `Clock` already do this for the Server; core's `UpdateOptions::clock` does it for progress throttling). Extend such seams where code still reads `Instant::now()` / `SystemTime::now()` or sleeps on a constant.
- **Timers the code waits on** (poll intervals, `recv_timeout`, TTLs, peer timeouts) are driven by that clock, or are config values the test sets small and then waits on an **observable event** (a file appears or disappears, a channel message, a hook call), never a fixed sleep.
- **"Nothing happens"** is checked after a point the code is known to have passed (a hook was called, a later event arrived, the clock was moved past the deadline and the code acknowledged it), not by sleeping and seeing nothing.
- **Upper-bound deadlines** that end early on success (`until(...)` with 10 s, `eventually(...)`, `recv_timeout(WAIT)` waiting for a message that does come) are fine: they cost nothing when the test passes and only bound a failure.
- **Short poll loops** waiting for a condition with a deadline are fine where there is no event to wait on (another process's state); prefer an event when there is one.
- **Held resources are released on panic.** Anything a test uses to hold code under test (gates, locks, FIFOs, child processes) releases in `Drop`, so a failing assertion fails the test instead of hanging the binary.

## Out of scope

The Server integration tests are slow mostly from CPU, not waiting (4–6 s of CPU each when run alone, 2026-11-30); that is test-time/05.
