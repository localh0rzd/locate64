# 05: GUI host runs local Updates as processes and watches them

**What to build:** The GUI host answers the model's start and stop commands. Local start: a host-side queue runs `locate64 update <db>` (found next to the GUI executable) one at a time; Stop writes the stop request from 02. The host watches the runtime progress directory with the 02 reader (~1 s while anything is running or queued, otherwise every few seconds, so timer- and CLI-started Updates appear too) and feeds snapshots to both windows' models; the child's exit becomes `UpdateFinished` (succeeded / failed / cancelled). Closing the GUI leaves children running. Server: Admin start/stop call the Server endpoints; subscribe to each signed-in Server's SSE (if nothing does yet) and feed `update_progress`, `update_detail` and the end events into the models. Notify commands show a desktop notification. Replaces the `StartUpdate` TODO in `crates/locate64-gui/src/settings.rs`. See stories 1–4, 11–15.

**Blocked by:** 02, 03, 04

**Status:** ready-for-agent

- [ ] Process runner behind a trait; tests drive a fake `locate64 update` (no real long scans)
- [ ] Two requested Updates run one after another
- [ ] An Update started outside the GUI shows up and can be stopped
- [ ] Closing the GUI doesn't kill a running child
- [ ] Server SSE events reach the sidebar and Settings for the Admin

## Note from ticket 04: one notification per Update end

Both window models (the search window and Settings) emit `NotifyUpdate` for the same Update end, each with its own rule check. The host must show one notification per Update end: dedupe per Server + Database + finish (`NotifyUpdate` carries `server: Option<String>`, `None` for a local Database). Failures notify from every model that saw the Update, including a non-Admin's phase-only row.

The detail fields (`update-field-*` / `update-value-*`) still need English text in gui `format.rs` and rendering (ticket 06).
