# 07: Deployment docs: guest access

**What to build:** Add a "Guest access" section to docs/deployment.md covering:
- `LOCATE64_GUEST_ACCESS` and the Admin switch, and how locking works
- that the Guest sees nothing without Access rules, and how to grant them
- `LOCATE64_SERVER_NAME`
- the three `LOCATE64_GUEST_*` limits, their defaults, and that `0` disables a limit
- a warning that, behind a forward-auth proxy, paths the proxy leaves unauthenticated become Guest requests

Mention guest access in the README's Server quick start. See spec Further Notes.

**Blocked by:** 02, 03

**Status:** done

- [x] The deployment doc section exists and matches the implemented settings and defaults
- [x] The README mentions guest access

## Comments

- 2026-12-03: written from the code and reviewed against it; 13 corrections applied, not reviewed a second time. Worth knowing: a stated `LOCATE64_GUEST_ACCESS` is stored, so removing the variable only unlocks the switch and leaves guest access as it was.
