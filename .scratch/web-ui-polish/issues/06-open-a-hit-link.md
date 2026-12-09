# 06: Following a Hit link opens that Hit

**What to build:** The web UI handles `<base>/open?db=<Database>&path=<Published path>`. It opens the search window with only that Database checked, a Query that matches exactly that Hit (shown in the Query field, editable), the Hit selected and its Preview open. Not signed in and the Guest cannot see it → the sign-in page, then on to the Hit. The Guest can see it → straight there. Signed in but no Permission, or no such Hit → one message, "This Hit no longer exists or you can't see it", with a way into the normal search window; the two cases must look the same. The route decision lives in the core models, not in Svelte. See spec, Following a Hit link.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Model tests for each case above, including a path with spaces, `#`, `%` and non-ASCII
- [ ] The sign-in round trip lands on the Hit
- [ ] The Server answers the same way for "no Permission" and "not found"
- [ ] wasm rebuilt after the model change
