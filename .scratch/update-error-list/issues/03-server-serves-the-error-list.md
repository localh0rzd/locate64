# 03: Server serves the Error list to Admins; client method

**What to build:** `GET /api/v1/admin/databases/{name}/errors` returns the stored file bytes as `application/zstd` with `X-Locate64-Index-Version`, Admin only, 404 `no_error_list` when none. Update records keep the `index_version` of a succeeded Update (add the column if the store lacks it), and the Update history response marks the record matching the stored list with `"error_list": true`. `locate64-client` gains `error_list(name) -> Option<ErrorList>` using core's `read_error_list`. Update `web/src/lib/types.ts` for the new field. See spec "Server".

**Blocked by:** 01

**Status:** done

- [x] Admin gets the bytes and the header; the bytes decode to the Update's errors
- [x] A User gets 403; a Database without a list gets 404 `no_error_list`
- [x] History marks only the record whose Index version matches; older records and failed ones are unmarked
- [x] Store migration keeps existing records readable
- [x] Client method: list, none, and HTTP error cases

## Comments

- 2026-12-24, orchestrator: landed after one review round.
  - The response header and the history mark follow the Index version the list states itself, not the current Index's.
  - A list with a damaged header or an unknown format version is `no_error_list` (404) with a warning in the log, and marks no record. `locate64 errors` reports the same file as an error (exit 2).
  - Readers refuse a list of more than 512 MiB of text (`ErrorListError::TooLarge`). That bounds the text, not the memory of the parsed list, and the writer does not check it.
  - `Client::error_list` takes the API token as a second argument, because the client holds no credentials.
  - `error_list` is already in core's `ServerUpdateRecord` and `ServerUpdateRecordView`, the GUI's history parser and the web's `admin-api.ts`: 04 and 05 only draw it.
  - The Index version is 64 bits: do not compare it in JavaScript.
