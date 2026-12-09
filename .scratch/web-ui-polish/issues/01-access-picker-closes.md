# 01: Access rules folder picker closes on Close and Use

**What to build:** In Access rules, after "Browse…", both Close and Use close the folder picker (Use first fills the rule's path). Fix it in the shared core so that `AccessPickerClosed` emits a new view, as the other picker events do via `access_call`; the web UI and the desktop GUI then both close it. See spec, Findings.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] A core test: open, close → the next view has no picker
- [ ] Use fills the path and closes the picker (web and desktop)
- [ ] Reopening after a close starts at the Database root again
