# 06: Server Update history shows the excluded-directory count

**What to build:** The Server stores the count from 03 in each `UpdateRecord` and returns it from `GET /api/v1/admin/databases/{name}/updates`. The Admin Update history shows it.

**Blocked by:** 03, 05

**Status:** done

- [x] A finished Server Update records the excluded-directory count
- [x] The updates endpoint returns it
- [x] The Admin Update history in the Settings window model shows it

## Comments

Done (2026-12-01): store schema v10 adds `updates.excluded_dirs` (old rows read 0, migration test from v9); a finished Server Update records `UpdateReport::excluded_dirs()`; `GET …/updates` returns `excluded_dirs` (null for failed/cancelled, like `entries`); the Settings window model carries it (serde default for the wasm bridge); the web Admin Update history and the Slint "last update" line show "skipped N excluded directories" when N > 0; the Server log line includes it.
