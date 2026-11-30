# 04: Server tests wait on events, not on time

**What to build:** The Server crate's tests never sleep to let time pass, and "no event arrives" is checked without waiting out a window.

**Blocked by:** 01

**Status:** ready-for-agent

The Server already has `Clock` / `ManualClock` (`crates/locate64-server/src/clock.rs`) and some tests use it (`header_auth.rs`, `oidc.rs`). Others still sleep: `updates.rs` (150 ms, 5 ms polls), `deployment.rs` (300 ms, 50 ms, 10–25 ms polls), `thumbnail.rs` (100 ms ×2), `streaming.rs` (50 ms, 5 ms), `audit.rs`, `events.rs` (20, 50 ms). About 13 places check that nothing arrives by waiting 300–400 ms (`event(Duration::from_millis(..))` returning `None`), e.g. `events::update_detail_is_not_replayed_after_a_reconnect` and `a_stopped_update_sends_update_cancelled_and_no_index_updated`.

- [ ] Each sleep either moves a `ManualClock` (adding the clock to whatever code path still reads real time) or waits on an observable event
- [ ] "Nothing arrives" checks end at a marker the test knows comes after the event it is ruling out (e.g. a later event on the same stream, a heartbeat/comment the Server sends on request, or a test hook), not a fixed window
- [ ] Deadline-bounded waits for things that do happen (`until`, 10 s) stay
- [ ] Behaviour pinned by the tests is unchanged; full Server suite passes; report before/after time for the touched test files

## Comments
