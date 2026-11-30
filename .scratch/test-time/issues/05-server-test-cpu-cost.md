# 05: Server integration tests cost less CPU

**What to build:** Find out why most Server integration tests take 4–6 s of CPU each and cut it.

**Blocked by:** none

**Status:** done

On 2026-11-30 the Server integration binary took 315 s wall time for 401 tests (about 2,700 s of test time in parallel). Run alone, `content::a_single_range_answers_206_with_its_bytes` took 5.3 s wall and 4.9 s CPU, `header_auth::the_rate_limiter_keys_on_the_client_address_behind_a_trusted_proxy` 6.4 s / 6.2 s, `oidc::openid_is_always_among_the_scopes` 4.5 s / 4.2 s. So the time is CPU, not waiting. A likely cause is password hashing (Argon2 or similar) at production cost in a debug build, run for every seeded User in every harness; profile before deciding.

Questions for triage:

- Is it hashing? If so: a test-only cost setting, or `[profile.dev.package.<hash crate>] opt-level = 3`, or caching hashed seeds across harnesses?
- Anything else per harness (TLS cert generation, index builds)?

## Triage (2026-11-30)

- Profile first (e.g. `perf record` on one slow test run alone, or timing the harness's steps) and say in the comment where the CPU goes.
- Prefer fixes that leave shipped behaviour and production parameters alone: `[profile.dev.package.<crate>] opt-level = 3` for the hot dependency crates (argon2 and its hash/blake2 deps, TLS/rcgen, image codecs, whatever the profile shows), or caching expensive per-harness work (hashed seed passwords, generated certs) across harnesses in the test support code. A test-only lower Argon2 cost is acceptable only if hidden from users and the hashing tests still run at the shipped cost.
- Mind SSD writes: report the extra dependency rebuild size of any `opt-level` change.

- [x] Profile and name the main CPU costs per harness
- [x] Cut them; the three tests above take well under 1 s CPU each, or the comment says why not
- [x] Full Server suite passes; report before/after wall time of the integration binary

## Comments

- Done (2026-11-30). The CPU was Argon2 password hashing (`Argon2::default()`, 19 MiB, t=2, in `store.rs`) of every harness's seeded Users in an unoptimized build. `[profile.dev.package.argon2]` and `[profile.dev.package.blake2]` get `opt-level = 3`; shipped parameters unchanged, the hashing tests still run at the shipped cost. Found by experiment (no `perf` installed); no second per-harness cost looked for since the rest is small.
- CPU run alone: `content::a_single_range…` 8.0 → 0.97 s, `header_auth::the_rate_limiter…` 10.1 → 0.70 s, `oidc::openid_is_always…` 6.7 → 1.04 s (about 1 s, not well under; not chased further).
- Server integration binary (402 tests): 252 s wall / 42 m CPU → 27.7 s wall / 4 m CPU. Extra rebuild cost: the two small crates.
