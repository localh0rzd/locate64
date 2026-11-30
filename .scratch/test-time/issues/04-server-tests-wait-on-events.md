# 04: Server tests wait on events, not on time

**What to build:** The Server crate's tests never sleep to let time pass, and "no event arrives" is checked without waiting out a window.

**Blocked by:** 01

**Status:** done

The Server already has `Clock` / `ManualClock` (`crates/locate64-server/src/clock.rs`) and some tests use it (`header_auth.rs`, `oidc.rs`). Others still sleep: `updates.rs` (150 ms, 5 ms polls), `deployment.rs` (300 ms, 50 ms, 10–25 ms polls), `thumbnail.rs` (100 ms ×2), `streaming.rs` (50 ms, 5 ms), `audit.rs`, `events.rs` (20, 50 ms). About 13 places check that nothing arrives by waiting 300–400 ms (`event(Duration::from_millis(..))` returning `None`), e.g. `events::update_detail_is_not_replayed_after_a_reconnect` and `a_stopped_update_sends_update_cancelled_and_no_index_updated`.

- [x] Each sleep either moves a `ManualClock` (adding the clock to whatever code path still reads real time) or waits on an observable event
- [x] "Nothing arrives" checks end at a marker the test knows comes after the event it is ruling out (e.g. a later event on the same stream, a heartbeat/comment the Server sends on request, or a test hook), not a fixed window
- [x] Deadline-bounded waits for things that do happen (`until`, 10 s) stay
- [x] Behaviour pinned by the tests is unchanged; full Server suite passes; report before/after time for the touched test files

## Comments

- Done (2026-11-30). New hidden seam `UpdateSettings::after_scheduler_tick` (called after each `run_due_updates`; `None` by default). `tests/support/mod.rs` has async `until(what, cond)` and the shared `Gate` (events, updates and deployment use it; release on drop).
- Scheduler "nothing started" checks wait on `Ticks::a_few()` (two more scheduler looks at the moved clock) and then assert the Database is neither queued nor running, since a wrongly fired Update is only queued at that point.
- "Nothing arrives" windows (6 in `events.rs`, 1 in `header_auth.rs`; the ticket's ~13 was an overcount) end at a marker: a `secret` Update's `index_updated` after `main` is idle, the replay read through `index_updated`, or an Update's events before which no `: keepalive` may come.
- Left: `SearchHook` hold loops poll their `&AtomicBool` cancel flag every 5 ms (no event; 10 s bound); state only visible over HTTP or in files is polled with `until`; `thumbnail_timeout` stays 1 s in three tests, as a shell start under this suite's CPU load can exceed 100 ms before the fake writes its pid.
- Wall time of the touched modules did not change measurably (e.g. updates 14.4 → 14.5 s, events 11.1 → 11.2 s in-test): these tests are CPU-bound (test-time/05). The gain is that no assertion depends on timing.
