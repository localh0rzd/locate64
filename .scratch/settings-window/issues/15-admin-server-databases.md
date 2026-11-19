# 15: Admin: Server Databases, schedules, Updates and suggested Remap rules

**What to build:** Manage the Server's Databases, Roots (Scan and Published path), Transforms and schedules; trigger an Update and show progress; Update history with errors; suggested Remap rules per Database. Add a `managed_by: seed|env|null` marker to the Server's Databases and Users responses, and render managed fields read-only with an explanation (stories 59–63).

**Blocked by:** 13; external prerequisite: `.scratch/server/issues/05` and `08`

**Status:** ready-for-agent

- [ ] Server: a seeded or env-set field reports its `managed_by` value over HTTP
- [ ] Model: managed fields are read-only with the reason
- [ ] Trigger Update, progress and history render from scripted responses
