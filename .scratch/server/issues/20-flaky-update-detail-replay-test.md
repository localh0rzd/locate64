# 20: Flaky `update_detail_is_not_replayed_after_a_reconnect` on Windows

**What to build:** Find out why `crates/locate64-server/tests/events.rs` `update_detail_is_not_replayed_after_a_reconnect` fails intermittently on Windows, and fix the cause. Make the test deterministic if it is a test race; fix the replay if the Server really replays `update_detail`.

**Status:** done

- [x] The cause is identified (test timing vs. a real replay of `update_detail` after a reconnect)
- [x] The test passes reliably on Windows (e.g. 20 runs in a row of the `events::` module)

## Comments

- 2026-12-03, orchestrator: seen while doing content-access/11, which does not touch the events code.
  - **How often:** it fails in about one in three runs of the `events::` module on Windows, and also fails on a stashed baseline. It passes when run alone.
  - **What fails:** the replay after the reconnect contains an `update_detail` event.
  - **Possibly related:** `exports::a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it` failed once in a full run and did not recur.
- 2026-12-04, orchestrator: done, already fixed by 059c544 (no code change in this ticket).
  - **Cause:** the test reconnected as soon as it saw the first `update_detail`, while the Update was still scanning. A later live detail then reached the new stream and looked like a replay.
  - **Not a Server bug:** details are kept outside the replay buffer, and a reconnected stream starts at the current detail generation.
  - **The fix in 059c544:** the test now waits for the `after_write` hold before reconnecting.
  - **Repeat runs on Windows:** 20 sequential runs of the `events::` module, 40 runs under concurrent load, and 36 concurrent runs of the single test, with no failures.
