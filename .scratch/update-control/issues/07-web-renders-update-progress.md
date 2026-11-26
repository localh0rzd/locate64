# 07: Web app renders Update controls and progress

**What to build:** Render the 04 view model in the Svelte web app for Server Databases: Admin Update now / Stop in the sidebar ⋯ menu and Server administration, the compact line and detailed block, the Stop confirmation, and an in-page message where the GUI would show a desktop notification. The web host feeds SSE events (`update_progress`, `update_detail`, end events) into the model and calls the Server endpoints from 03. See stories 14–16, 18.

**Blocked by:** 03, 04; external prerequisite: `.scratch/search-window/issues/17`, `.scratch/settings-window/issues/17`

**Status:** ready-for-agent

- [ ] The Admin can start and stop a Server Update and sees full progress
- [ ] A non-Admin sees only the phase and no controls
- [ ] Failures and long hand-started Updates show an in-page message
