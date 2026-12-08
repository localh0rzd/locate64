# 06: Server: browse the Server's folders (Admin)

**What to build:** `GET /api/v1/admin/browse?path=` (Admin only) lists the subfolders of a folder on the Server's filesystem: `{ path, parent, entries: [{ name, is_dir, symlink, hidden }], truncated }`, sorted by name, capped at 2000 entries. Symlinks are marked, never followed. Errors: 404 `not_found`, 400 `not_a_directory`, 403 `permission_denied` (the OS's, not the Access rules'). Audit line per call. See spec story 10.

**Blocked by:** none

**Status:** done

- [x] Non-Admin and Guest get 403/401
- [x] The three errors; truncation at the cap; a symlinked folder is listed and marked, not entered
- [x] Works with the Windows path forms of windows-support/04 where they apply

## Comments

- 2026-12-08, done: `GET /api/v1/admin/browse` in `browse_api.rs`, audited as `folder.browse`. Beyond the ticket: a missing, relative or `.`/`..` path is 400 `invalid_request`, a non-folder mid-path is 404, the order folds ASCII case. On Windows a directory junction is listed as `symlink: true` (tested; a real symlink needs a privilege the VM lacks, so that variant skips), and 403 is tested via an `icacls` deny.
