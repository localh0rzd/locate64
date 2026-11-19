# 02: Task Scheduler backend

**What to build:** Windows backend creating a per-user task (COM API or `schtasks /Create /XML`) with `StartWhenAvailable=true`, `WakeToRun=false`, `Priority=7`, `MultipleInstancesPolicy=IgnoreNew` (story 4).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Dry run renders the task XML for both schedule forms
- [ ] Windows CI: install → status → remove round trip without admin rights
