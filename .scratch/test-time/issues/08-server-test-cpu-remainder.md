# 08: The last slow Server tests, and the cost of optimized test deps

**What to build:** Finish what test-time/05 left open: two tests still take about 1 s of CPU, and nobody has measured the rebuild cost of the `opt-level` change.

**Blocked by:** none

**Status:** needs-triage

test-time/05 asked for three tests to take "well under 1 s CPU each, or the comment says why not", and for a report of "the extra dependency rebuild size". After that ticket:

- `content::a_single_range_answers_206_with_its_bytes` took 0.97 s of CPU.
- `oidc::openid_is_always_among_the_scopes` took 1.04 s.

The ticket's comment says "not chased further" and "the two small crates" but gives no reason and no size.

- [ ] Profile one of the two tests (or time the harness's steps) and name what the remaining second is spent on
- [ ] Cut it, or record why it stays
- [ ] Measure the build-dir growth and the rebuild time that `[profile.dev.package.argon2/blake2] opt-level = 3` adds

## Comments

- Filed from the code review of test-time/02–05 (2026-11-30).
