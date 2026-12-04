# 21: Flaky `a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it` on Windows

**What to build:** Find out why `crates/locate64-server/tests/exports.rs` `a_cap_evicts_the_least_recently_used_rule_set_and_a_later_request_rebuilds_it` (line ~1084) fails intermittently on Windows, and fix the cause. If the test is racing (for example, timing of last use or a rebuild still in flight), make it deterministic. If the LRU eviction itself is wrong, fix the eviction.

**Status:** done

- [x] The cause is identified (test timing vs. wrong eviction order)
- [x] The test passes reliably on Windows (e.g. 20 runs in a row of the `exports::` module)

## Comments

- 2026-12-04, orchestrator: seen while doing server/19.
  - **How often:** it failed in 2 of 6 runs of `cargo test -p locate64-server`, and also fails at baseline 2a2e017, so server/19 did not cause it.
  - **Related:** server/20 already noted it once.
- 2026-12-04, orchestrator: done. The test was racing; the LRU eviction is correct.
  - **Cause:** the cap was sized from a probe Server, then checked on a second Server over freshly created fixture files.
    - Their mtime and btime, in Unix seconds, change the Chunk contents and how much they dedup, so the Exports' weights differed between the two Servers.
    - Measured: good runs had a probe weight of about 3242 bytes; bad runs had about 6374 bytes, and there the second Server's 3 Exports (3242) fit under the cap of 5312, so nothing was evicted.
  - **Fix (test only):**
    - The second Server now reuses the probe's fixtures (`Scanned::into_fixtures`, `scanned_harness_in`).
    - `touch_new` writes the seed and `update_db` files only if they are missing, so their times stay the same on every platform.
  - **Runs:** `exports::` passed 20/20, then 10/10 after the review fixes, on Windows. Linux was checked by reading the code only.
