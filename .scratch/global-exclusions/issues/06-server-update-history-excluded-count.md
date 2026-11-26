# 06: Server Update history shows the excluded-directory count

**What to build:** The Server stores the count from 03 in each `UpdateRecord` and returns it from `GET /api/v1/admin/databases/{name}/updates`. The Admin Update history shows it.

**Blocked by:** 03, 05

**Status:** ready-for-agent

- [ ] A finished Server Update records the excluded-directory count
- [ ] The updates endpoint returns it
- [ ] The Admin Update history in the Settings window model shows it
