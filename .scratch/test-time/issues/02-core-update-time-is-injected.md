# 02: Core Update timers run on an injected clock

**What to build:** The core Update tests (and the CLI tests that check the same behaviour) never sleep for the stop-file poll, the progress-file throttle or the lock wait.

**Blocked by:** 01

**Status:** ready-for-agent

`crates/locate64-core/src/update_runtime.rs` has `const POLL: Duration = Duration::from_secs(1)` for stop-file polling and progress-file rewrites (`recv_timeout(POLL)`, `t.elapsed() >= POLL`), and `wait_until_idle` polls every 100 ms. `UpdateOptions::clock` already exists but only feeds the throttle. So the tests sleep: `tests/update.rs` 2.5 s, 5 s, 3 s + 1.5 s, 2.5 s, 1.5 s; `tests/atomic_update.rs` 200 ms "still waiting". The CLI's `cli::a_stopped_update_reports_cancelled_and_exits_130` sleeps 1 s then 2.5 s for the same poll and failed under load on 2026-11-30; `cli.rs` also sleeps 400 ms for "still waiting on the lock".

- [ ] The poll interval and the elapsed checks in `update_runtime.rs` (and the lock wait in `update.rs`, if it sleeps) go through a clock/ticker the tests can drive through `UpdateOptions` (extend `UpdateClock` or add a ticker; the shipped default is real time with today's intervals)
- [ ] Each `tests/update.rs` and `tests/atomic_update.rs` test that sleeps today drives that clock instead and waits on an observable event (hook call, file appearing/disappearing, channel) to know the code reached the point; no fixed sleeps left beyond deadline-bounded polls for success
- [ ] "Still waiting" checks (`atomic_update.rs`, `cli.rs`) wait for a sign that the waiter reached the lock (e.g. a hook in core; in the CLI an observable side effect or a test-only env-configured short poll), then assert it has not finished
- [ ] The CLI cancel test no longer sleeps 1 s / 2.5 s: it waits for an observable point and, if the CLI must still poll in real time, the poll interval is a hidden setting the test sets short (document it as test-only)
- [ ] The behaviour the tests pin is unchanged (a stop cancels within a poll, a quiet scan writes once, a waiting Update leaves another's stop file alone)
- [ ] `cargo test -p locate64-core` and `-p locate64-cli` are faster than before; report before/after times

## Comments
