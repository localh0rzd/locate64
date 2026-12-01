# 12: "Sync now" in the sidebar menu (native)

**What to build:** A native "Sync now" item in a Server Database row's "..." menu. It needs a native search-window model event (today `SyncRequested` is web-only) that the GUI host turns into `SyncService::request(database)`. Progress and "last synced" already reach the row (issue 09).

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] The row's menu offers "Sync now" for a Database marked for syncing, and not for others
- [ ] Choosing it starts a sync unless one runs; a running sync is not doubled (it coalesces into one follow-up)
- [ ] The row shows its progress and the new "last synced"
