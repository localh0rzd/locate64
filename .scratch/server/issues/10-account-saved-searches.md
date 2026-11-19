# 10: Account Saved searches

**What to build:** CRUD for Saved searches stored in the User's Server account (stories 72–74): name, Query and view settings as an opaque JSON object defined by the search-window model. Each User sees only their own.

**Blocked by:** 03

**Status:** ready-for-agent

- [ ] Create, list, update and delete work for the signed-in User
- [ ] Another User (including a non-Admin) can't list, read or modify them
- [ ] View settings round-trip unchanged
- [ ] Invalid Query text is accepted and stored (the client validates), but the name is required
