# 06: Following a Hit link opens that Hit

**What to build:** The web UI handles `<base>/open?db=<Database>&path=<Published path>`. It opens the search window with only that Database checked, a Query that matches exactly that Hit (shown in the Query field, editable), the Hit selected and its Preview open. Not signed in and the Guest cannot see it → the sign-in page, then on to the Hit. The Guest can see it → straight there. Signed in but no Permission, or no such Hit → one message, "This Hit no longer exists or you can't see it", with a way into the normal search window; the two cases must look the same. The route decision lives in the core models, not in Svelte. See spec, Following a Hit link.

**Blocked by:** none

**Status:** done

- [x] Model tests for each case above, including a path with spaces, `#`, `%` and non-ASCII
- [x] The sign-in round trip lands on the Hit
- [x] The Server answers the same way for "no Permission" and "not found"
- [x] wasm rebuilt after the model change

## Comments

- 2026-12-10, orchestrator: done. Route decision in `HitLink::route`/`follow`; a failed, 429 or 401 search is never "gone"; a Guest who sees the Database but not the Hit is sent to sign-in (`SignInForHitLink`); "Back to search" restores the Sources checked before the link; the link-opened Preview is session-only. Web hand check of the Preview opening on a real Hit not done.
