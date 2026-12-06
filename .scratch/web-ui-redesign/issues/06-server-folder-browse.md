# 06: Server: browse the Server's folders (Admin)

**What to build:** `GET /api/v1/admin/browse?path=` (Admin only) lists the subfolders of a folder on the Server's filesystem: `{ path, parent, entries: [{ name, is_dir, symlink, hidden }], truncated }`, sorted by name, capped at 2000 entries. Symlinks are marked, never followed. Errors: 404 `not_found`, 400 `not_a_directory`, 403 `permission_denied` (the OS's, not the Access rules'). Audit line per call. See spec story 10.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Non-Admin and Guest get 403/401
- [ ] The three errors; truncation at the cap; a symlinked folder is listed and marked, not entered
- [ ] Works with the Windows path forms of windows-support/04 where they apply

## Comments
