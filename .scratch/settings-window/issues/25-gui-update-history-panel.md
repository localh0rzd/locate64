# 25: Desktop Settings shows a Server Database's past Update history

**What to build:** The desktop Settings window's Server Databases section gets a per-Database "Update history" panel that sends `ServerUpdateHistoryRequested { server, database }` when opened and renders what the model returns, including errors, with an empty-state line (story 62). Today the GUI never sends that event, so the model only knows Updates it saw finish while the window was open; a failed scan from last night is invisible.

**Blocked by:** none (the model event already exists; settings-window/17 pass B does the same on the web)

**Status:** needs-triage

- [ ] Each Server Database has an Update history panel that loads past Updates when opened
- [ ] Failed Updates show their error; no history shows an empty-state line

## Comments

- 2026-11-30, from the settings-window/17 pass B review. Not part of the MVP (desktop GUI).
