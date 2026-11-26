# 04: Shared Update-progress view model

**What to build:** One core type per Database: `idle | queued | running(snapshot, estimate) | stopping`, with `can_start`, `can_stop`, `stop_needs_confirmation` (running > 60 s by the event clock), a compact line ("≈42 % · 1.2 M entries", "Queued", or just the phase) and a detailed field list (phase, files, folders, total size, recent directory, errors, elapsed, ≈percent, ≈time left), all as Fluent messages. The estimate comes from `files + folders` against `previous_entries`, only while scanning, capped at 99 %, and absent without a previous Index. Wire it into the search-window model (sidebar rows replace `update_progress: Option<u8>`; Database row ⋯ gets Update now / Stop; the local header ⋯ gets Update all) and into the Settings model (local Databases section and Server administration Databases). Local rows and Admin Server rows have controls; other Server rows show only the phase. Commands out: start Update, stop Update, notify. Notify rule: always on failure; on success or cancel only for an Update started by hand from this client that ran > 30 s. See stories 1–5, 8–10, 13, 14, 16, 18.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Update all queues every local Database; Stop on a queued row removes it; Stop on a running row emits the stop command
- [ ] Confirmation asked only after 60 s of running
- [ ] Estimate absent without previous Entries, capped at 99 %, absent outside scanning
- [ ] Non-Admin Server rows show the phase and no controls
- [ ] Notify rules: failure always; hand-started > 30 s; scheduled/timer-started success silent
- [ ] Settings' existing `UpdateProgress { entries_scanned }` event is replaced by the snapshot
