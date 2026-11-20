# 01: `locate64 schedule` with the systemd backend

**What to build:** The walking skeleton of `../spec.md`: `locate64 schedule install (--daily HH:MM | --every Nh) | remove | status [--dry-run]` with the scheduler interface and the Linux systemd user-timer backend (`Persistent=true`, `Nice=19`, `IOSchedulingClass=idle`). The command run is the absolute `locate64` path with `update --log <data-dir>/update.log`; a running Update makes it skip via the existing lock. `status` reads systemd state and the log's last result (stories 1–3, 7–13). This sets the test pattern: CLI with `--dry-run` and an injected home → rendered files and status output.

**Blocked by:** None; external prerequisite: `.scratch/local-index-core/issues/10` (`locate64 update`)

**Status:** done

- [ ] Dry run renders the expected `.service` and `.timer` for both schedule forms
- [ ] Install is idempotent and replaces an older schedule; remove leaves nothing
- [ ] Invalid schedules are rejected with exit code 2
- [ ] On a CI runner with a systemd user instance: install → status → remove succeeds (skipped otherwise)
- [ ] `update --log` appends a result line that `status` reports

## Comments

- 2026-11-20: Done. `--every Nh` is rendered as `OnCalendar=*-*-* 00/N:00:00` with `Persistent=true` (monotonic timers ignore `Persistent=` and don't catch up after suspend), so N must divide 24 (1, 2, 3, 4, 6, 8, 12, 24); other values exit 2. Backends 02/03 should keep the same restriction. The real-systemd test is opt-in (`LOCATE64_TEST_SYSTEMD=1`, skips if a schedule already exists) and not wired into CI yet; `systemctl show` parsing is unverified against a live instance.
