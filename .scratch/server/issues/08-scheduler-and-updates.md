# 08: Scheduler, manual Updates and Update history

**What to build:** The Update runner (stories 42–48). Per-Database schedules (cron-like or interval) run core Updates; the Admin can trigger one now. At most one Update per Database runs at a time (a trigger during one is reported, not queued twice), with a global concurrency limit. Each Update's result (time, Entries, errors, duration) is recorded and readable. Searches keep using the previous Index version until the new one is swapped in; a missing Root fails that Update and keeps the previous version. Schedules are driven by the injectable clock in tests.

**Blocked by:** 05

**Status:** ready-for-agent

- [ ] A schedule fires an Update at the expected (clock-driven) time
- [ ] Manual trigger works for the Admin and is forbidden for others
- [ ] Triggering during a running Update reports "already running"
- [ ] The global concurrency limit is respected across Databases
- [ ] Update history shows time, Entries, errors and duration
- [ ] Searches during an Update return the old Index version's Hits; afterwards, the new
- [ ] A missing Root fails the Update and the previous Index version keeps serving

## Comments

- From server/02: seeding schedules (story 3) belongs here; extend the seed reconcile and its `LOCATE64_*` variables to cover them.
