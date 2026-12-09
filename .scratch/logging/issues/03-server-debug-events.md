# 03: The Server logs debug events

**What to build:** Add debug-level events to the Server so that `-v` explains what it is doing.

**Blocked by:** logging/01

**Status:** done

- Scheduler: on each tick, which Database it starts an Update for and why, or why it skips one (not due, already running, reserved)
- Update: each Root starting and finishing, with its Entry count and elapsed time
- Export cache: hits, builds (Database, Rule set, Index version, time taken) and evictions
- Sign-in: successful sign-ins with the User and the method (password, OIDC, auth header, Guest). Refusals stay at info, as they are today
- Access: on a User's first request in a session, which Access rules and which Rule set applied
- Settings: how each setting was resolved, layer by layer, for example `bind: default 127.0.0.1:26464, seed file 0.0.0.0:26464, LOCATE64_BIND unset → 0.0.0.0:26464`. Secrets show as `set`/`unset`

No event may contain a password, token, session cookie or OIDC secret.

- [x] With `-v`, a scheduled Update's start decision, every Root's progress and its completion appear in order
- [x] With `-v`, an Export request logs a cache hit or a build
- [x] With `-v`, a password sign-in logs the User and `password`. Without `-v`, it logs nothing
- [x] A test exercising password, OIDC and setup-token flows shows that no event contains the secret

## Comments

- 2026-12-09 (orchestrator): Done after two review rounds. Debug events now cover the scheduler (due, each Root started/finished with Entries, outcome; "not due" once per next_due in UTC), Export cache hit/build/evict, the Access line once per session (also "no Database visible"), sign-in lines (password, header, OIDC, sign-in link, Guest request per visitor) and a settings table that shows each setting's source and the value in force. Secrets are marked where read (`take_secret_string`) and shown only as set/unset. The record of what was read is still a thread-local (`TAKEN` in seed.rs): passing a recorder through every `take_*` call was judged not worth it.
