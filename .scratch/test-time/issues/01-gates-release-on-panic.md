# 01: Test gates and holds release when a test fails

**What to build:** No test can hang the test binary by failing while it holds the code under test. Every test-side gate, lock or held child releases in `Drop`.

**Blocked by:** none

**Status:** done

The `Gate` in `crates/locate64-server/tests/events.rs` and the one in `tests/updates.rs` block an Update thread until `open()` / a permit is given at the end of the test. If an assertion fails first, the thread blocks for ever, and the runtime's drop waits on it: on 2026-11-30 the Server integration binary sat idle for 20+ minutes in `events::update_…`.

- [x] Both `Gate`s (and any other hook in the test suites that blocks the code under test until the test lets it go) open in `Drop` of a guard the test holds, so a panic releases them; keep the existing API where it reads well
- [x] Look through all four crates' tests for the same pattern: held `fs4` locks, FIFOs, `Condvar`/channel waits in hooks, spawned children without a kill-on-drop guard; give each a release-on-drop
- [x] A test proves it: a test that deliberately panics while its gate is closed (e.g. inside `std::panic::catch_unwind` or a spawned thread / runtime) finishes instead of hanging; run under `scripts/stale-guard.sh` with a small `STALE_SECS`
- [x] Full suite passes

## Comments

- Done. Both Server test `Gate`s (`tests/events.rs`, `tests/updates.rs`) are owners whose `Drop` opens them; the hook holds only the shared inner state, so dropping the test's `Gate` really releases a held Update. Proof tests `events::a_gate_dropped_by_a_failing_test_releases_the_held_hook` and `updates::a_gate_dropped_by_a_failing_test_releases_the_held_updates` wait until the hook is parked, panic inside `catch_unwind` and expect the release within 10 s, so a regression fails instead of hanging. A probe `panic!` in the formerly hanging events test made it fail in 4 s.
- Other holds released on drop: `KillOnDrop` children in `cli/tests/cli.rs` (the FIFO `Guard` wraps one) and `gui/tests/single_instance.rs`; `CancelOnDrop` in `gui/tests/server.rs`; `ReleaseOnDrop` for `HangingFs` probes in `gui/tests/exists.rs`; the fs4 lock in `core/tests/atomic_update.rs` moves into the scope.
- Left alone: `core/tests/update.rs` scoped lock tests (the lock is already moved into the scope); `gui/update_host.rs` `closing_the_gui_leaves_a_running_child_running` (the child is meant to outlive the test); short-lived `output()` children.
- Full suite (2026-11-30): all pass except `desktop::linux_clipboard_round_trip_where_a_display_is_available`, which is flaky on the real desktop clipboard (it also failed 1 of 4 runs alone); this ticket does not touch it (test-time/03).
