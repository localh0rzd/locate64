# 05: Server Export cache, Chunk-list and Chunk endpoints

**What to build:** In `locate64-server` (stories 37–41, 44–45, 48, 51): `GET /api/v1/databases/{db}/export` returns the caller's Chunk list (both streams, sizes, format and Index version, Transform ID) with an `ETag` of Index version + Rule-set identity and 304 on `If-None-Match`; `GET /api/v1/chunks/{hash}` returns zstd bytes with `private, immutable` caching and `ETag` = hash. Exports are built lazily per (Index version, Rule-set identity) with single-flight and shared Chunk storage. A Chunk is served only if it belongs to a retained Chunk list the caller's Rule set can see, else 404. The Databases list gains Export size and "has Folded-name stream".

**Blocked by:** 02; external prerequisite: `.scratch/server/issues/04` and `05`

**Status:** ready-for-agent

- [ ] Same auth as search (cookie or token); unauthenticated requests get 401
- [ ] Users with identical rules get the same Chunk list and share stored Chunks
- [ ] A hash from another Rule set's Export returns 404 for this User
- [ ] Concurrent first requests for one pair build the Export once
- [ ] An Access-rule change yields a different Chunk list on the next request
- [ ] The Databases list shows the caller's Export size
