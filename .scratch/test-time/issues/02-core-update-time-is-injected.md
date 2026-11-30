# 02: Core Update timers run on an injected clock

**What to build:** The core Update tests (and the CLI tests that check the same behaviour) never sleep for the stop-file poll, the progress-file throttle or the lock wait.

**Blocked by:** 01

**Status:** done

`crates/locate64-core/src/update_runtime.rs` has `const POLL: Duration = Duration::from_secs(1)` for stop-file polling and progress-file rewrites (`recv_timeout(POLL)`, `t.elapsed() >= POLL`), and `wait_until_idle` polls every 100 ms. `UpdateOptions::clock` already exists but only feeds the throttle. So the tests sleep: `tests/update.rs` 2.5 s, 5 s, 3 s + 1.5 s, 2.5 s, 1.5 s; `tests/atomic_update.rs` 200 ms "still waiting". The CLI's `cli::a_stopped_update_reports_cancelled_and_exits_130` sleeps 1 s then 2.5 s for the same poll and failed under load on 2026-11-30; `cli.rs` also sleeps 400 ms for "still waiting on the lock".

- [x] The poll interval and the elapsed checks in `update_runtime.rs` (and the lock wait in `update.rs`, if it sleeps) go through a clock/ticker the tests can drive through `UpdateOptions` (extend `UpdateClock` or add a ticker; the shipped default is real time with today's intervals)
- [x] Each `tests/update.rs` and `tests/atomic_update.rs` test that sleeps today drives that clock instead and waits on an observable event (hook call, file appearing/disappearing, channel) to know the code reached the point; no fixed sleeps left beyond deadline-bounded polls for success
- [x] "Still waiting" checks (`atomic_update.rs`, `cli.rs`) wait for a sign that the waiter reached the lock (e.g. a hook in core; in the CLI an observable side effect or a test-only env-configured short poll), then assert it has not finished
- [x] The CLI cancel test no longer sleeps 1 s / 2.5 s: it waits for an observable point and, if the CLI must still poll in real time, the poll interval is a hidden setting the test sets short (document it as test-only)
- [x] The behaviour the tests pin is unchanged (a stop cancels within a poll, a quiet scan writes once, a waiting Update leaves another's stop file alone)
- [x] `cargo test -p locate64-core` and `-p locate64-cli` are faster than before; report before/after times

## Comments

- Done (2026-11-30). `UpdateOptions` gains hidden test seams: `poll_interval`, `polled` hook, `waiting` hook (just before a `wait(true)` Update blocks on the lock) and `lock_retry(retries, pause)` (default 10 × 10 ms). The progress-file throttle and quiet-scan rewrite use `options.clock` when set. The CLI reads test-only env vars `LOCATE64_UPDATE_POLL_MS` and `LOCATE64_UPDATE_LOCK_RETRIES`.
- Behaviour change: `publish_latest` uses `try_lock` (skips only on `WouldBlock`), so a blocked progress-file write no longer delays the stop-file poll; the kept-back snapshot is written on the next poll, phase changes and the file's removal still take a blocking lock.
- "Still waiting" checks fire just before the lock call (core `waiting` hook; CLI `updating main...` line), so they can only pass wrongly, never fail wrongly. `wait_until_idle` still sleeps real time, bounded by the 20 ms timeout the test now passes.
- Integration binary wall time: core 26.0 s → 19.8 s, CLI 12.3 s → 11.1 s; the `update::` and `atomic_update::` tests alone run in ~0.35 s.
- 2026-11-30: `publish_latest`'s `try_lock` and `wait_until_idle`'s capped sleep were reviewed and kept (see test-time/07). The `LOCATE64_UPDATE_LOCK_RETRIES` hook was removed there.
