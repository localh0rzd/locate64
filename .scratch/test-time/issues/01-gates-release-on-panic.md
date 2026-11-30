# 01: Test gates and holds release when a test fails

**What to build:** No test can hang the test binary by failing while it holds the code under test. Every test-side gate, lock or held child releases in `Drop`.

**Blocked by:** none

**Status:** ready-for-agent

The `Gate` in `crates/locate64-server/tests/events.rs` and the one in `tests/updates.rs` block an Update thread until `open()` / a permit is given at the end of the test. If an assertion fails first, the thread blocks for ever, and the runtime's drop waits on it: on 2026-11-30 the Server integration binary sat idle for 20+ minutes in `events::update_…`.

- [ ] Both `Gate`s (and any other hook in the test suites that blocks the code under test until the test lets it go) open in `Drop` of a guard the test holds, so a panic releases them; keep the existing API where it reads well
- [ ] Look through all four crates' tests for the same pattern: held `fs4` locks, FIFOs, `Condvar`/channel waits in hooks, spawned children without a kill-on-drop guard; give each a release-on-drop
- [ ] A test proves it: a test that deliberately panics while its gate is closed (e.g. inside `std::panic::catch_unwind` or a spawned thread / runtime) finishes instead of hanging; run under `scripts/stale-guard.sh` with a small `STALE_SECS`
- [ ] Full suite passes

## Comments
