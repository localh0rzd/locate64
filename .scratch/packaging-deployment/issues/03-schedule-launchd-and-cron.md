# 03: launchd and FreeBSD crontab backends

**What to build:** macOS launchd agent in `~/Library/LaunchAgents` (`StartCalendarInterval` / `StartInterval`, `LowPriorityIO`, `Nice`, loaded via `launchctl bootstrap gui/<uid>`), and a FreeBSD crontab line identified by a tag (stories 5–6).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Dry run renders the plist and the cron line for both schedule forms
- [ ] macOS CI: install → status → remove round trip
- [ ] Cron backend replaces and removes only its tagged line, leaving other entries intact
