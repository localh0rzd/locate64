# 01: Server: the Guest principal, `LOCATE64_GUEST_ACCESS` and Guest Access rules

**What to build:** The walking skeleton of guest access on the Server. It adds a reserved, non-loginable Guest row with a fixed internal id that no username can take, and a `guest_access` setting read from `LOCATE64_GUEST_ACCESS` or the seed key `guest_access` (default off). A `Viewer` extractor yields the signed-in User, or the Guest when guest access is on and the request carries no credentials. Bad credentials are still 401 and never fall back to the Guest. Search, paged search, streaming, events, the Databases list and content endpoints take `Viewer`. Tokens, account Saved searches, setup and admin keep `AuthUser` and answer 401 to the Guest. Add the Admin-only `/api/v1/guest/rules` and `/api/v1/guest/effective-rules`, which mirror the per-User rules endpoints. The Guest's Rule set goes through the existing checks, ancestor hiding and Rule-set change handling, with no default grant. `GET /api/v1/user` answers the Guest with `{ "guest": true }` and adds `"guest": false` for Users. With trusted-header auth, a missing header means the Guest only when guest access is on, and a header naming an unknown User stays 401. Audit lines for the Guest record `"user": null, "guest": true` and the client address. See spec stories 2–4, 6–7, 10, 15 (audit part) and 17.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Guest access off: an anonymous search is 401, as today
- [ ] Guest access on with no Guest rules: an anonymous search has no Hits and the Databases list is empty
- [ ] With a Guest subtree rule, an anonymous search sees exactly that subtree and no ancestors; `content` endpoints follow the Guest's Permission
- [ ] An invalid cookie, token or unknown trusted-header User is 401 even with guest access on
- [ ] Tokens, account Saved searches and admin endpoints answer 401 to the Guest
- [ ] A User named `guest` keeps their own rules and sign-in, separate from the Guest
- [ ] Guest rules API works for the Admin and answers 403 to other Users
- [ ] Audit lines for Guest requests carry `"guest": true` and the address
