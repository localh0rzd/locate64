# 04: Core models: the search window, settings and Add Server know about the Guest

**What to build:** Teach the shared models about guest access, with no rendering. The search-window model gets the viewer kind (User or Guest) from the host. As the Guest it offers no account Saved searches, API tokens or Update controls, keeps history and Saved searches local, its header shows "Guest" and Sign in, and it turns a 429 `rate_limited` into a status message with the retry time. The settings model shows a Guest only the personal sections stored on the device. For the Admin it adds a "Guest access" switch (on/off, locked with its reason, and a "Guest can see nothing yet" hint when `guest_has_access` is false while it's on), and the Guest is listed first in the Access-rules User picker, using the guest rules endpoints. The Add Server flow reads `server-info` and offers "Continue as guest" when `guest_access` is true, storing the Server with `guest = true` and no token. A guest Server in Settings → Servers offers Sign in. The model treats a 401 on a guest Server the same way as an expired token. See spec stories 1, 5, 8, 9, 11 and 14.

**Blocked by:** 01, 02

**Status:** ready-for-agent

- [ ] Guest search window: no account features, "Guest" and Sign in in the header, local history and Saved searches
- [ ] A 429 becomes a status message with the retry time
- [ ] The Admin's switch: on/off, locked with its reason, and the hint
- [ ] The Guest is first in the Access-rules picker and edits go to the guest rules endpoints
- [ ] Add Server offers "Continue as guest" only when `server-info.guest_access` is true; the stored Server has no token
- [ ] A guest Server that gets a 401 shows "sign in again"
