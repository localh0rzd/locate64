# 03: Server serves the Error list to Admins; client method

**What to build:** `GET /api/v1/admin/databases/{name}/errors` returns the stored file bytes as `application/zstd` with `X-Locate64-Index-Version`, Admin only, 404 `no_error_list` when none. Update records keep the `index_version` of a succeeded Update (add the column if the store lacks it), and the Update history response marks the record matching the stored list with `"error_list": true`. `locate64-client` gains `error_list(name) -> Option<ErrorList>` using core's `read_error_list`. Update `web/src/lib/types.ts` for the new field. See spec "Server".

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Admin gets the bytes and the header; the bytes decode to the Update's errors
- [ ] A User gets 403; a Database without a list gets 404 `no_error_list`
- [ ] History marks only the record whose Index version matches; older records and failed ones are unmarked
- [ ] Store migration keeps existing records readable
- [ ] Client method: list, none, and HTTP error cases

## Comments
