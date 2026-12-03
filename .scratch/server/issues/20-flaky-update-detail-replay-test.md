# 20: Flaky `update_detail_is_not_replayed_after_a_reconnect` on Windows

**What to build:** Find out why `crates/locate64-server/tests/events.rs` `update_detail_is_not_replayed_after_a_reconnect` fails intermittently on Windows, and fix the cause. Make the test deterministic if it is a test race; fix the replay if the Server really replays `update_detail`.

**Status:** needs-triage

- [ ] The cause is identified (test timing vs. a real replay of `update_detail` after a reconnect)
- [ ] The test passes reliably on Windows (e.g. 20 runs in a row of the `events::` module)

## Comments

- 2026-12-03, orchestrator: seen while doing content-access/11, which does not touch the events code.
  - **How often:** it fails in about one in three runs of the `events::` module on Windows, and also fails on a stashed baseline. It passes when run alone.
  - **What fails:** the replay after the reconnect contains an `update_detail` event.
  - **Possibly related:** `exports::a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it` failed once in a full run and did not recur.
