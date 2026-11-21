# 05: Schedules via `locate64 schedule`

**What to build:** Schedule controls (daily at a time, every N hours, off) that emit register/unregister/query commands executed by the host through `locate64 schedule install|remove|status`, and render installed state, schedule, last run and last result (stories 24–27).

**Blocked by:** 01; external prerequisite: `.scratch/packaging-deployment/issues/01`

**Status:** done

- [x] Setting a schedule emits install with the schedule; "off" emits remove
- [x] Status events render installed/not installed, last run and result
- [x] Without an available backend (platform input), the section explains why it's disabled
