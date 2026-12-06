# 03: Server: a viewer's own effective rules

**What to build:** `GET /api/v1/user/effective-rules[?database=]` answers the caller (a User or the Guest) with their own effective Rule set, the same shape as `/api/v1/users/{name}/effective-rules`, through the existing `effective_rules_of`. Paths outside the viewer's rules never appear, ancestors included. See spec stories 4, 7.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] A User gets their own set; the Guest gets the Guest's; no credentials with guest access off is 401
- [ ] The answer equals the Admin's view of the same principal

## Comments
