# 01: Server walking skeleton (serve → sign in → search → JSON Hits)

**What to build:** The first slice of `locate64-server` (see `../spec.md`). A test starts the Server in-process on an ephemeral port with a temp data directory, seeds it with an Admin password and one Database built from a fixture tree (reusing the core test fixtures), signs in with username and password over real HTTP, sends a Query to the `/api/v1` search endpoint and gets back a JSON first page of Hits in Ranked order, in the core Hit shape with Published paths only. `/healthz` answers without auth. This sets the test pattern for every later issue: fixture Databases + seed → in-process Server → HTTP client → responses.

**Blocked by:** None; external prerequisite: the core Index, Query and Hits from `.scratch/local-index-core/` (at least issues 01 and 04)

**Status:** ready-for-agent

- [ ] The Server starts in-process on an ephemeral port with a temp SQLite state directory
- [ ] Seeding creates the Admin with the given password and registers a Database from a fixture Index
- [ ] Sign-in with the right password succeeds; a wrong one fails
- [ ] Search returns Hits in Ranked order with the same fields as local Hits, and Published paths only
- [ ] Requests without auth get a 401 in the shared JSON error shape (`code`, `message_id`, `args`, `status`)
- [ ] `/healthz` works without auth
- [ ] Tests use only HTTP; they never read SQLite or internal state
