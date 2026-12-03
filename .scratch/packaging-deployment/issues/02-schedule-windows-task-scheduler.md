# 02: Task Scheduler backend

**What to build:** Windows backend creating a per-user task (COM API or `schtasks /Create /XML`) with `StartWhenAvailable=true`, `WakeToRun=false`, `Priority=7`, `MultipleInstancesPolicy=IgnoreNew` (story 4).

**Blocked by:** 01

**Status:** ready-for-agent

- [x] Dry run renders the task XML for both schedule forms
- [ ] Windows CI: install → status → remove round trip without admin rights

## Comments

- 2026-12-03: Done on Linux only. Added the `TaskScheduler` backend in `schedule_cmd.rs` (hidden `--backend windows`, default on Windows). It renders Task Scheduler XML 1.4 (InteractiveToken, LeastPrivilege, `StartWhenAvailable` true, `WakeToRun` false, `Priority` 7, `IgnoreNew`, both battery settings false so a laptop still updates overnight; the spec names no battery behaviour). `--daily` is one `CalendarTrigger`; `--every Nh` is one daily trigger per hour (0, N, 2N, ...; N must divide 24) rather than a `Repetition`, because `StartWhenAvailable` then catches up each missed start. The definition is written UTF-16 LE with BOM to `<data-dir>\update-task.xml` and installed with `schtasks /Create /TN locate64\update /XML <file> /F`; `remove` runs `schtasks /Delete ... /F` (a failure is fine if `/Query` shows the task gone) and deletes the file; `status` parses `schtasks /Query /TN ... /V /FO LIST` (English keys `Status`, `Last Result`, `Last Run Time`, `Next Run Time`; a localized Windows would show `-`) and reads the schedule from the XML file. Tests fake `schtasks` on `PATH`. The Windows CI install -> status -> remove round trip was NOT done (no Windows here), so that box stays unticked; the real `schtasks` output format, XML acceptance and non-admin install are unverified.
- 2026-12-03 (review fixes): The task is `locate64 update (<USERNAME>)` in the library's root folder, not `locate64\update`: deviation from the spec's "under the user's folder", because the library is machine-wide, creating a subfolder may need admin rights and `remove` would leave it behind. `USERNAME` unset (or holding `\ / : * ? " < > |`) is an error. `StartBoundary` is today's local date (jiff; hidden `schedule --today YYYY-MM-DD` pins it in tests) instead of 2000-01-01, which `StartWhenAvailable` could treat as a missed run right after install. Windows CI must check `Last Run Time` is `N/A` right after install (a start time earlier today may still count as missed; unverified). `status` treats only a `/Query` failure containing "cannot find" as not installed, anything else (access denied) is an error (English message only). Arguments with a `%NAME%` pair are rejected, since Task Scheduler expands them in `Exec` with no escape. Windows CI round trip still NOT done.
- 2026-12-03 (last review round): `--today` is a clap-parsed `jiff::civil::Date`. The task name is `locate64 update (<USERDOMAIN>.<USERNAME>)` when `USERDOMAIN` is set and usable (no `\ / : * ? " < > |`), else `locate64 update (<USERNAME>)`. `spec.md` now describes the root-folder per-user task name instead of "under the user's folder".
- 2026-12-03, maintainer: confirmed the per-user task name in the root folder (`locate64 update (<USERDOMAIN>.<USERNAME>)`) instead of a locate64 subfolder.
