# 01: Access rules folder picker closes on Close and Use

**What to build:** In Access rules, after "Browse…", both Close and Use close the folder picker (Use first fills the rule's path). Fix it in the shared core so that `AccessPickerClosed` emits a new view, as the other picker events do via `access_call`; the web UI and the desktop GUI then both close it. See spec, Findings.

**Blocked by:** none

**Status:** done

- [x] A core test: open, close → the next view has no picker
- [x] Use fills the path and closes the picker (web and desktop)
- [x] Reopening after a close starts at the Database root again

- 2026-12-10, orchestrator: not reproduced in code. The core drops the picker on `AccessPickerClosed`, and both hosts publish a new view after every event, commands or not (web `ModelRunner.send`, desktop `settings_app::dispatch`). Tests added that pin the behaviour: core `closing_a_loaded_picker_drops_it_and_reopening_starts_at_the_root`, web "closes the folder picker on Close, and reopening starts at the Database root again"; the existing GUI test `using_the_folder_fills_the_path_and_closes_the_picker` covers Use. No source change. A hand check in a real browser against a fresh build is still to do (the served `web/dist` was from 2026-12-05).

## Comments

- 2026-12-13, status check: all three boxes are covered by tests. What is left is confirming in a real browser, on a fresh build, that the reported bug is gone. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed in Chromium 1255 on a fresh build: "Browse…" opens the picker, Close closes it, reopening starts at `/` again, "Use this folder" fills the path and closes it. Done.
