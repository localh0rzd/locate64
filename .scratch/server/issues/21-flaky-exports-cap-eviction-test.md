# 21: Flaky `a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it` on Windows

**What to build:** Find out why `crates/locate64-server/tests/exports.rs` `a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it` (line ~1084) fails intermittently on Windows, and fix the cause. If the test is racing (for example, timing of last use or a rebuild still in flight), make it deterministic. If the LRU eviction itself is wrong, fix the eviction.

**Status:** needs-triage

- [ ] The cause is identified (test timing vs. wrong eviction order)
- [ ] The test passes reliably on Windows (e.g. 20 runs in a row of the `exports::` module)

## Comments

- 2026-12-04, orchestrator: seen while doing server/19.
  - **How often:** it failed in 2 of 6 runs of `cargo test -p locate64-server`, and also fails at baseline 2a2e017, so server/19 did not cause it.
  - **Related:** server/20 already noted it once.
