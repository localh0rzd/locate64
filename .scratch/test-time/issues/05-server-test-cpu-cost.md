# 05: Server integration tests cost less CPU

**What to build:** Find out why most Server integration tests take 4–6 s of CPU each and cut it.

**Blocked by:** none

**Status:** needs-triage

On 2026-11-30 the Server integration binary took 315 s wall time for 401 tests (about 2,700 s of test time in parallel). Run alone, `content::a_single_range_answers_206_with_its_bytes` took 5.3 s wall and 4.9 s CPU, `header_auth::the_rate_limiter_keys_on_the_client_address_behind_a_trusted_proxy` 6.4 s / 6.2 s, `oidc::openid_is_always_among_the_scopes` 4.5 s / 4.2 s. So the time is CPU, not waiting. A likely cause is password hashing (Argon2 or similar) at production cost in a debug build, run for every seeded User in every harness; profile before deciding.

Questions for triage:

- Is it hashing? If so: a test-only cost setting, or `[profile.dev.package.<hash crate>] opt-level = 3`, or caching hashed seeds across harnesses?
- Anything else per harness (TLS cert generation, index builds)?

## Comments
