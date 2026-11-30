# 07: Web app renders Update controls and progress

**What to build:** Render the 04 view model in the Svelte web app for Server Databases: Admin Update now / Stop in the sidebar ⋯ menu and Server administration, the compact line and detailed block, the Stop confirmation, and an in-page message where the GUI would show a desktop notification. The web host feeds SSE events (`update_progress`, `update_detail`, end events) into the model and calls the Server endpoints from 03. See stories 14–16, 18.

**Blocked by:** 03, 04; external prerequisite: `.scratch/search-window/issues/17`, `.scratch/settings-window/issues/17`

**Status:** done

- [x] The Admin can start and stop a Server Update and sees full progress
- [x] A non-Admin sees only the phase and no controls
- [x] Failures and long hand-started Updates show an in-page message

## Comments

- 2026-11-30: built in the web app.
  - **Sidebar:** each Database row has a ⋯ menu with Update now / Stop. It appears only where the model offers a control, so a non-Admin sees only the phase.
  - **Stop confirmation:** a shared `StopConfirm` alertdialog, used by the sidebar and Server administration.
  - **Settings feed:** `update_detail` and end events from the SSE stream reach Server administration directly.
  - **In-page messages:** `NotifyUpdate` from either model is shown once per Update end (`web/src/lib/update-ends.ts`, keyed on server/database/outcome and limited to one dispatch).
  - **Refused requests:** a refused start POST is sent to the model as `UpdateFinished{Failed}`, as the GUI does. A failed Stop is ignored.
  - **Timer-started Updates:** they show in Server administration from the first `update_detail` or the next status poll, because the settings model has no phase-only event.
  - **Testing:** checked in jsdom only. The menu layout and keyboard handling have not been tried in a real browser.
