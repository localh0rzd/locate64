# 01: Raw content endpoint with path resolution and access checks

**What to build:** The walking skeleton of `../spec.md`: `GET /api/v1/databases/{db}/content?path=…[&download=1]` (stories 27–35, 38). Resolve the Published path against the caller's Rule-set filtered view of the current Index version (404 if absent, 403 without `content`), map it to the Scan path, open with no-follow and verify a regular file inside the Root's Scan path. Stream with `Range`, `If-Range`, `ETag` (size + mtime), `Last-Modified`; `download=1` adds `Content-Disposition: attachment` with an RFC 5987 filename. This sets the test pattern: real fixture files in a Root + seeded Users → in-process Server → HTTP requests.

**Blocked by:** None; external prerequisite: `.scratch/server/issues/04` (Access rules enforced, `content` Permission stored)

**Status:** done

- [x] `metadata`-only User gets 403; hidden Entry, excluded file, file outside Roots, file created after the last Update, `..` and encoded separators all get 404
- [x] Symlink Entries yield no content; a symlink escaping the Root is never followed
- [x] Full body, single range, `If-Range` resumption and 416 for bad ranges behave per HTTP
- [x] Non-ASCII filenames survive in `Content-Disposition`
- [x] No response contains a Scan path; Roots mounted read-only work
- [x] Folders and symlinks return a typed "not downloadable" error

## Comments

- Content resolves against the current Root definitions (Scan paths, exclusions, `one_filesystem`), not those of the last Update. A Root whose Scan path changed after the last Update therefore serves from the new Scan path until the next Update. Known gap.
- Requests in a different Unicode normalization (for example NFD) for an existing Entry succeed: the Index lookup normalizes to NFC and the Entry's own NFC path is used for permission checks and Root mapping. Decided deliberately; on disk the name is found by exact name first, then by the single directory name with the same NFC form.
- If the winning Root's file was deleted after the Update, a shadowed file at the same Published path in a later Root may be served. Accepted.
