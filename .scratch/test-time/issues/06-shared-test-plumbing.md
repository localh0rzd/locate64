# 06: One shape for test waits, clocks and hooks

**What to build:** Bring the test seams added by test-time/02–04 down to one shape per job, so the next ticket reuses them instead of adding a fifth.

**Blocked by:** none

**Status:** needs-triage

The code review of test-time/02–05 (2026-11-30) found these:

- The `until` polling helper exists four times, each with a 10 s deadline and 2 ms sleep:
  - `core/tests/common/mod.rs`;
  - `gui/tests/support.rs`;
  - `server/tests/support/mod.rs` (async);
  - `cli/tests/cli.rs`.
  The Server tests wrap it once more in `eventually` (`audit.rs`, `updates.rs`), and the wrapper in `updates.rs` only forwards.
- Time is injected in two shapes:
  - core uses `UpdateClock = &dyn Fn() -> Duration` (`update_progress.rs`);
  - the GUI uses a `Clock` trait returning `Instant`, with `ManualClock` (`gui/src/clock.rs`).
  The Server tests have their own `h.clock.advance`.
- Hidden test hooks follow four conventions:
  - `#[doc(hidden)]` builder methods on `UpdateOptions` (`poll_interval`, `polled`, `lock_retry`, `waiting`);
  - a public `Option<Arc>` field (`after_scheduler_tick`, `server/src/lib.rs`);
  - a public `listener_closed` field (`sso.rs`);
  - GUI functions (`spawn_observing` in `latest.rs`, `running_probes` in `exists.rs`).
- Smaller points:
  - `UpdateOptions::lock_retry` is an anonymous `Option<(u32, Duration)>`. The GUI's `single_instance::Timing` shows the named-struct shape.
  - `gui/src/clock.rs` writes the boxed-closure-with-placeholder-Debug wrapper twice, as `Observer` and `IdleHook`.
  - In `update_runtime.rs`, the local `poll` (the stop-file poll interval) reads like the constant `POLL` (the 1 s throttle). `stop_poll` would say what it is.

Questions for triage:

- Should the `until` helper be one shared dev-dependency (a small `locate64-test-support` crate) or stay a copy per crate?
- Should there be one clock abstraction across core and the GUI, or an ADR saying why core keeps the closure?
- Which hook convention wins at each crate boundary?

## Comments

- Filed from the code review of test-time/02–05 and settings-window/20–22 (2026-11-30).
