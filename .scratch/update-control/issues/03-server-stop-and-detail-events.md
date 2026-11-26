# 03: Server: stop an Update, `cancelled` outcome, detailed progress for the Admin

**What to build:** `DELETE /api/v1/admin/databases/{name}/update` (Admin only) stops a running or queued Update: 202, or 409 `not_running`. The runner passes the cancel flag and a progress sink from 01. Update history gains outcome `cancelled`; a cancelled scheduled Update isn't retried before its next scheduled time. SSE keeps phase-only `update_progress` for every subscriber who can see the Database, now with `phase` (scanning / building / writing), adds `update_cancelled` next to `update_finished`/`update_failed`, and adds `update_detail` (full snapshot plus `previous_entries`), sent only to subscribers whose Rule set for the Database is unrestricted, at most ~4 per second, not kept in the replay buffer. Update the `events.rs` module doc. See stories 14–17.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] DELETE stops a running Update; history records `cancelled`; the previous Index version keeps serving
- [ ] DELETE on a queued Update removes it without running; 409 when idle; 403 for non-Admins
- [ ] A cancelled scheduled Update does not run again before its next tick (clock-driven)
- [ ] The Admin receives `update_detail`; a User with a restricted Rule set receives only phase `update_progress` and `update_cancelled`
- [ ] `update_detail` is throttled and absent from `Last-Event-ID` replay
