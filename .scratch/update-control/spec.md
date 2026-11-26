# Spec: Update control and progress

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md and ADR-0005, ADR-0009, ADR-0012.

## Problem Statement

An Update of a big Database can take many minutes, and while it runs I see nothing useful. In the GUI I can't even start one: "Update now" in Settings emits a command the host ignores. On a Server the Admin can trigger one, but SSE only says "scanning", with no counts, no current folder, and no sense of how long is left. Nothing anywhere can stop an Update that I started by mistake or that is thrashing a disk. Updates started by `locate64 update` or by the nightly OS timer are invisible to the GUI apart from a held lock.

## Solution

In the GUI and the web app I can start, stop and watch Updates. The sidebar's ⋯ menu on each Database row (and on its header, "Update all") has Update now / Stop, and the row shows a compact progress line. Settings → Databases (and Server administration for the Admin) shows the full **Update progress**: phase, files and folders scanned, total size, a recently scanned directory, errors so far, time elapsed, and an approximate percent and time left estimated from the previous Update. Stopping discards the scan and keeps the previous Index version; the Update is recorded as **cancelled**.

Local Updates always run as a separate `locate64 update` process that publishes its Update progress to a small file in the runtime directory and watches a stop-request file next to it (ADR-0012). So the GUI shows and stops any local Update, whoever started it, and closing the GUI never stops one. On a Server, the Admin gets the same detail over SSE; other Users see only the phase.

## User Stories

1. As a user, I want "Update now" on a local Database's sidebar ⋯ menu and in Settings → Databases to actually run an Update, so that I can refresh an Index from the GUI.
2. As a user, I want "Update all" for local Databases (sidebar header ⋯ and Settings → Databases), so that I can refresh everything at once.
3. As a user, I want several requested local Updates to run one after another, with waiting ones shown as "Queued", so that parallel scans don't fight over the same disk.
4. As a user, I want Stop on a running or queued local Update, so that I can abort one I started by mistake or remove it from the queue.
5. As a user, I want Stop to ask for confirmation only when the Update has run longer than about a minute, so that a long scan isn't lost by a slip but short ones stop in one click.
6. As a user, I want a stopped Update to leave the previous Index version in place and to be recorded as cancelled (not failed), so that my searches keep working and the history is honest.
7. As a user, I want Stop to take effect within about a second, so that it really frees the disk.
8. As a user, I want the sidebar row of an updating Database to show a compact line (e.g. "≈42 % · 1.2 M entries", or "Queued"), so that I know fresh results are coming without opening Settings.
9. As a user, I want Settings → Databases to show the full Update progress (phase, files and folders, total size, recent directory, errors so far, elapsed, ≈percent and ≈time left), so that I can see what a long Update is doing.
10. As a user, I want the percent and time left to be marked approximate and hidden when there is no previous Update to estimate from, so that I'm never shown made-up numbers.
11. As a user, I want to see and stop a local Update that `locate64 update` or the OS timer started, so that the GUI is the one place to watch indexing.
12. As a user, I want closing the GUI to leave a running local Update running, so that I never lose a scan by closing a window.
13. As a user, I want a desktop notification when an Update fails, and when one I started by hand finishes after more than about 30 s, so that I learn the outcome without watching, while nightly Updates stay quiet.
14. As an Admin, I want Update now / Stop for Server Databases in the GUI and the web app (sidebar and Server administration), so that I can manage Server Updates from any client.
15. As an Admin, I want the same detailed Update progress for Server Databases, so that a Server Update is as visible as a local one.
16. As a User who isn't the Admin, I want to see that a Server Database is updating (its phase), but no counts, sizes or paths, so that nothing outside my view leaks.
17. As an Admin, I want a stopped Server Update recorded as cancelled in Update history, and a stopped scheduled Update not retried before its next scheduled run, so that stopping is final and visible.
18. As a web user, I want an in-page message instead of a desktop notification for the same outcomes as story 13, so that the web app behaves like the GUI.
19. As a CLI user, I want `locate64 update` to show a live progress line when stderr is a terminal, so that I see what a long Update is doing.
20. As a CLI user, I want `locate64 update --stop <db>` to stop a running local Update, whoever started it, so that I can stop the nightly scan from a shell.

## Implementation Decisions

- **Core scan reports and can be cancelled.** `update_with` takes an optional progress sink and a cancel flag (`&AtomicBool`, as search already does). The scanner checks the flag between directories and returns `UpdateError::Cancelled` without writing anything. Progress is a snapshot struct `UpdateProgress { phase, files, folders, bytes, errors, recent_dir, started }` with `phase` one of `scanning`, `building`, `writing`. The scan threads update shared atomic counters; the sink is called at most ~4 times per second (and once at each phase change), so it costs nothing measurable. `bytes` is the sum of file sizes, the measure Folder size uses, not disk usage. `recent_dir` is a recently entered directory, sampled; the scan is parallel, so there is no single "current" one.
- **Estimate.** Percent and time left are derived from `files + folders` against the previous Index's Entry count, only while scanning, capped at 99 %, and absent when there is no previous Index. They are computed in the shared view model, not in the progress file, so every client estimates the same way.
- **Progress file and stop request (ADR-0012).** Every local Update (`locate64 update`, whether started by hand, the OS timer or the GUI) writes `<db>.progress` (JSON: the snapshot plus `pid`, `trigger`, `started_by_hand`, `previous_entries`) in the per-user runtime directory (`$XDG_RUNTIME_DIR/locate64` on Linux; the per-user temp directory on macOS and Windows; the data directory if neither exists), overwritten in place at most once a second, and removed when the Update ends. It polls `<db>.stop` in the same directory once a second; when present it sets the cancel flag and removes it. The Update lock in the data directory stays the source of truth for "is running": a progress file without a held lock is debris and is ignored and deleted.
- **CLI.** `locate64 update` renders the snapshot as one live line on stderr when it is a terminal, and its result line says "cancelled" with exit code 130 on a stop. `locate64 update --stop <db>…` writes the stop request and waits (up to ~10 s) for the lock to be released, reporting "not running" when the lock is free.
- **GUI host runs local Updates as processes.** The GUI starts `locate64 update <db>` from the same directory as its own executable (packaging ships both), never in-process. One GUI-side queue runs requested local Updates one at a time; Stop on a queued one just removes it. The host watches the progress directory (polling ~1 s while any lock is held or any GUI Update is queued, otherwise every few seconds to notice timer-started Updates) and turns files into model events. Stop writes the stop request. The child's exit status and final report become `UpdateFinished` (succeeded, failed, cancelled).
- **Server.** `DELETE /api/v1/admin/databases/{name}/update` (Admin only) stops a running or queued Update: 202 when stopping, 409 `not_running` otherwise. Server Update history gains outcome `cancelled`; a cancelled scheduled Update is not retried. The runner passes the cancel flag and progress sink to core. SSE keeps `update_progress` (phase only, every visible Database) and adds `update_detail` with the full snapshot plus `previous_entries`, sent only to subscribers whose Rule set for that Database is unrestricted (in practice the Admin), throttled to ~4 per second and not kept in the replay buffer. `update_finished`/`update_failed` gain a sibling `update_cancelled`.
- **One shared Update-progress view model.** In `locate64-core`, one type per Database: `idle | queued | running(UpdateProgress, estimate) | stopping`, plus `can_start`, `can_stop`, `stop_needs_confirmation` (running > 60 s) and a compact line and a detailed field list as Fluent messages. The search-window sidebar row (replacing `update_progress: Option<u8>`) and the Settings Databases section (local and Server administration) both render it. Events in: progress snapshot, queued, finished (with outcome), phase-only progress (non-Admin Server). Commands out: start Update, stop Update, update all, notify.
- **Notifications.** The model emits a notify command for a failure, and for a success or cancel of an Update started by hand from this client that ran longer than ~30 s. The GUI host shows a desktop notification; the web app shows an in-page message.
- **Permissions.** Local Databases: anyone using the GUI may start and stop. Server Databases: start and stop only for the Admin (both GUI and web); others get no controls and only the phase.

## Testing Decisions

- **Core:** Update a fixture tree with a sink that records snapshots; assert monotonic counts, final counts equal the report, phase order, and that a pre-set or mid-scan cancel flag gives `Cancelled`, leaves the previous Index file byte-identical and leaves no temp debris.
- **Progress file / CLI:** run the Update API with a temp runtime directory; assert the file appears with the right fields, is removed at the end, and a stop file cancels. Stale-file handling with no lock held. `--stop` against a fake lock holder.
- **Server:** in the existing runner test style with an injectable clock: DELETE stops a running Update and records `cancelled`; 403 for non-Admin; 409 when idle; `update_detail` reaches the Admin and not a restricted User; a cancelled scheduled Update doesn't re-run before the next tick.
- **View model:** event/command tests: queue order, Stop on queued vs running, confirmation threshold driven by the event clock, estimate absent without previous Entries and capped at 99 %, compact line text, notify rules (failure always, hand-started > 30 s, scheduled silent), non-Admin Server rows have no controls.
- **GUI host:** the process runner behind a trait so tests drive a fake `locate64 update`; no real long scans in tests (memory: no busy-loop load tests).
- Follow the SSD-friendly build rules (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Pausing and resuming an Update.
- Saving a partial Index from a stopped scan.
- Percent from anything other than the previous Entry count (e.g. pre-counting, `statfs` used-inode counts).
- Counts or paths for non-Admin Server Users.
- A separate "Updates" window listing all Updates across Sources.
- Progress for Synced-index syncs (export-sync has its own `sync_progress`).
- Incremental / change-journal Updates (ADR-0009).

## Further Notes

- GUI packages must ship the `locate64` CLI binary next to `locate64-gui` (noted on packaging-deployment/11).
- The GUI host doesn't yet subscribe to Server SSE; ticket 05 adds that if no earlier ticket has.
