# 04: Desktop GUI: "Show all…" and the Error list window

**What to build:** In the Settings window, the Update block of a local Database shows "Show all…" after the "… and N more" line when an Error list exists (`load_error_list`); a Server Database's block and its Update history show it on the record marked `error_list` (via the client method). It opens one Error list window per Database (clicking again focuses it). Loading and `ErrorListModel::new` run off the UI thread, with "Loading…" meanwhile. The window has a filter field, "Copy all", the total count, and a Slint `ListView` fed from the model's row windows: open/close arrow, count, folder or path elided in the middle with the full text as tooltip, and message. English and German labels as in the spec. The focus rule holds: nothing appears, moves or changes because focus moved.

**Blocked by:** 02, 03

**Status:** ready-for-agent

- [ ] Row-builder tests: "Show all…" appears only with a stored list (local) or a marked record (Server)
- [ ] The window model glue: filter, open/close and scrolling request the right row windows
- [ ] Copy all puts the text on the clipboard through the existing host command
- [ ] Hand check list gains: open the Error list of a Database with many errors, filter, open a folder, copy all

## Comments
