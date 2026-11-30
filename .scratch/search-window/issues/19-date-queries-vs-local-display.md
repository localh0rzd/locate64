# 19: Date queries and displayed dates use different time zones

**What to build:** Decide whether `modified:` / `created:` count days in the local time zone, now that the GUI shows dates in local time (settings-window/22), and change one side or document the gap.

**Blocked by:** none

**Status:** needs-triage

`docs/design.md` says date modifiers compare whole **UTC** days. Since settings-window/22, the GUI shows every date in the OS locale and the local zone. In Tokyo, a file shown as `2023年11月15日 07:13` was modified on 2023-11-14 UTC, so `modified:2023-11-15` does not find it. Near midnight, a file's shown date and the day a query matches can disagree.

Questions for triage:

- Should queries use local days? Then which zone counts on a Server, where the client and the Server may be in different zones: the client's, sent with the query, or the Server's?
- Or should they stay UTC, with the GUI saying so (for example a tooltip on the Modified column, or a note in the query help)?
- Does the web host (browser `Intl.DateTimeFormat`, local zone) need the same answer?

## Comments

- Filed from the code review of settings-window/22 (2026-11-30).
