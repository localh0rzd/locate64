# 11: Windows content open without following reparse points

**What to build:** On Windows the raw content endpoint (`01`) answers 501 `content_unsupported`, because it has no race-free way to refuse symlinks and junctions on the way to a file. Implement the open for Windows: walk from the Root's handle with handle-relative opens (`NtCreateFile` with a `RootDirectory`, or equivalent), using `FILE_FLAG_OPEN_REPARSE_POINT` on every component so a reparse point is opened as itself and refused, then verify the final handle is a regular file (not a directory or device) inside the Root. Apply the same exclusion matching on the names found on disk, and the `one_filesystem` rule (volume serial number instead of `st_dev`), as the Unix open does. Reject `\` and drive-letter forms in request paths before any open.

**Blocked by:** 01

**Status:** needs-triage

- [ ] A symlink, junction or other reparse point on the way to the file is never followed and yields 404
- [ ] Only regular files are opened; folders and devices are refused
- [ ] Exclusions and `one_filesystem` behave as in the Unix open
- [ ] The 501 `content_unsupported` fallback is removed on Windows
