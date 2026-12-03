# 03: launchd and FreeBSD crontab backends

**What to build:** macOS launchd agent in `~/Library/LaunchAgents` (`StartCalendarInterval` / `StartInterval`, `LowPriorityIO`, `Nice`, loaded via `launchctl bootstrap gui/<uid>`), and a FreeBSD crontab line identified by a tag (stories 5–6).

**Blocked by:** 01

**Status:** done

- [x] Dry run renders the plist and the cron line for both schedule forms
- [ ] ~~macOS CI: install → status → remove round trip
~~ — wontfix: macOS is out of scope (2026-12-03)
- [x] Cron backend replaces and removes only its tagged line, leaving other entries intact

## Comments

- 2026-12-03: Done on Linux only. Added `Launchd` (`~/Library/LaunchAgents/dev.locate64.update.plist`; `StartCalendarInterval` or `StartInterval` = N*3600 (superseded below), `LowPriorityIO`, `Nice` 19; `launchctl bootout` then `bootstrap gui/<uid>`) and `Cron` (one line tagged `# locate64-update: <schedule>`; `--every N` is `0 h1,h2,... * * *`; replaced/removed by tag, other lines kept) backends in `schedule_cmd.rs`. Defaults: Linux systemd, macOS launchd, FreeBSD cron. Test seams: hidden `schedule --backend systemd|launchd|cron`, `LOCATE64_CRONTAB` (path of the `crontab` program; superseded below), and a fake `launchctl` on `PATH`; tests render and exercise both on Linux. The macOS CI install -> status -> remove round trip was NOT done (no macOS here), so that box stays unticked; the launchctl `print` parsing (`state = ...`) and real FreeBSD `crontab` behaviour (`-l` message for an empty table is matched on "no crontab") are unverified against real systems.
- 2026-12-03 (review fixes): launchd `--every N` is now an array of `StartCalendarInterval` dicts (Hour 0,N,2N..., Minute 0) like systemd/cron, so missed runs are made up after sleep. Re-installing an unchanged, still-loaded agent skips `bootout`/`bootstrap`, because `bootout` would SIGTERM a running Update; a changed schedule does boot out the old agent (a running Update is stopped then), and `bootstrap` is retried once, with an error that names the missing GUI login session. Cron recognises only its exact rendered line (non-comment, ending ` # locate64-update: <known schedule>`), removes the table with `crontab -r` when nothing else is left, and tests fake `crontab` on `PATH` (no env var). Command arguments with control characters are rejected. Still not verified on real macOS/FreeBSD; the macOS CI box stays unticked.
- 2026-12-03 (second review): the cron line is prefixed with `/usr/bin/nice -n 19` (low priority, story 11). Only newline, CR and NUL are rejected in every backend; the launchd backend also rejects other control characters other than tab (XML 1.0). The `bootstrap` retry waits 500 ms (the crate has no time seam).

- 2026-12-03, maintainer: macOS is out of scope: the macOS CI round trip is wontfix. The launchd backend stays in the code as written but unverified. The FreeBSD cron part is done, so the ticket is closed.
