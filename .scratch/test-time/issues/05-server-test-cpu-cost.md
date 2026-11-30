# 05: Server integration tests cost less CPU

**What to build:** Find out why most Server integration tests take 4–6 s of CPU each and cut it.

**Blocked by:** none

**Status:** ready-for-agent

On 2026-11-30 the Server integration binary took 315 s wall time for 401 tests (about 2,700 s of test time in parallel). Run alone, `content::a_single_range_answers_206_with_its_bytes` took 5.3 s wall and 4.9 s CPU, `header_auth::the_rate_limiter_keys_on_the_client_address_behind_a_trusted_proxy` 6.4 s / 6.2 s, `oidc::openid_is_always_among_the_scopes` 4.5 s / 4.2 s. So the time is CPU, not waiting. A likely cause is password hashing (Argon2 or similar) at production cost in a debug build, run for every seeded User in every harness; profile before deciding.

Questions for triage:

- Is it hashing? If so: a test-only cost setting, or `[profile.dev.package.<hash crate>] opt-level = 3`, or caching hashed seeds across harnesses?
- Anything else per harness (TLS cert generation, index builds)?

## Triage (2026-11-30)

- Profile first (e.g. `perf record` on one slow test run alone, or timing the harness's steps) and say in the comment where the CPU goes.
- Prefer fixes that leave shipped behaviour and production parameters alone: `[profile.dev.package.<crate>] opt-level = 3` for the hot dependency crates (argon2 and its hash/blake2 deps, TLS/rcgen, image codecs, whatever the profile shows), or caching expensive per-harness work (hashed seed passwords, generated certs) across harnesses in the test support code. A test-only lower Argon2 cost is acceptable only if hidden from users and the hashing tests still run at the shipped cost.
- Mind SSD writes: report the extra dependency rebuild size of any `opt-level` change.

- [ ] Profile and name the main CPU costs per harness
- [ ] Cut them; the three tests above take well under 1 s CPU each, or the comment says why not
- [ ] Full Server suite passes; report before/after wall time of the integration binary

## Comments
