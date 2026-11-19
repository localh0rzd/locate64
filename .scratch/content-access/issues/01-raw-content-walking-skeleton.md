# 01: Raw content endpoint with path resolution and access checks

**What to build:** The walking skeleton of `../spec.md`: `GET /api/v1/databases/{db}/content?path=…[&download=1]` (stories 27–35, 38). Resolve the Published path against the caller's Rule-set filtered view of the current Index version (404 if absent, 403 without `content`), map it to the Scan path, open with no-follow and verify a regular file inside the Root's Scan path. Stream with `Range`, `If-Range`, `ETag` (size + mtime), `Last-Modified`; `download=1` adds `Content-Disposition: attachment` with an RFC 5987 filename. This sets the test pattern: real fixture files in a Root + seeded Users → in-process Server → HTTP requests.

**Blocked by:** None; external prerequisite: `.scratch/server/issues/04` (Access rules enforced, `content` Permission stored)

**Status:** ready-for-agent

- [ ] `metadata`-only User gets 403; hidden Entry, excluded file, file outside Roots, file created after the last Update, `..` and encoded separators all get 404
- [ ] Symlink Entries yield no content; a symlink escaping the Root is never followed
- [ ] Full body, single range, `If-Range` resumption and 416 for bad ranges behave per HTTP
- [ ] Non-ASCII filenames survive in `Content-Disposition`
- [ ] No response contains a Scan path; Roots mounted read-only work
- [ ] Folders and symlinks return a typed "not downloadable" error
