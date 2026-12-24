# 04: Desktop GUI: "Show all…" and the Error list window

**What to build:** In the Settings window, the Update block of a local Database shows "Show all…" after the "… and N more" line when an Error list exists (`load_error_list`); a Server Database's block and its Update history show it on the record marked `error_list` (via the client method). It opens one Error list window per Database (clicking again focuses it). Loading and `ErrorListModel::new` run off the UI thread, with "Loading…" meanwhile. The window has a filter field, "Copy all", the total count, and a Slint `ListView` fed from the model's row windows: open/close arrow, count, folder or path elided in the middle with the full text as tooltip, and message. English and German labels as in the spec. The focus rule holds: nothing appears, moves or changes because focus moved.

**Blocked by:** 02, 03

**Status:** done

- [x] Row-builder tests: "Show all…" appears only with a stored list (local) or a marked record (Server)
- [x] The window model glue: filter, open/close and scrolling request the right row windows
- [x] Copy all puts the text on the clipboard through the existing host command
- [x] Hand check list gains: open the Error list of a Database with many errors, filter, open a folder, copy all

## Comments

- 2026-12-24, orchestrator: landed after one review round. Hand check done in a container (Xvfb + openbox, Linux/X11, debug build); Windows and Wayland not checked.
  - The local link does not depend on this run having seen the Update: a thread per open Settings window looks for stored lists of the current Index every 2 s, reading headers only. After an error-free Update the old count can stay for up to 2 s.
  - 200,058 errors: 1.9 s until the rows show (debug build), scrolling smooth. The filter works on every key.
  - "Show all…" again raises the window and reads the list again; what is open stays if it is the same list. Closing Settings leaves the window open.
  - X11's clipboard takes at most about 16 MiB at once, so a larger "Copy all" is refused with a note that names `locate64 errors <database>`. Lifting it needs incremental transfers (INCR), which arboard does not do.
  - The list is fetched through the GUI's `Transport` (pin, token, 64 MiB limit), not `Client::error_list`.
  - No German texts: the desktop has no catalogs yet; the texts carry `TODO(fluent)`.
  - There is no standing hand-check list in the repo, so the steps are here.

### Hand check

A Database whose tree has a few folders made unreadable with `chmod 000`:

1. With Settings › Indexed folders open, run `locate64 update` in a terminal. Within a few seconds "N errors" and "Show all…" appear under the Database.
2. Press "Update now". The listed paths and "Show all…" appear.
3. Close Settings and open it again: count and link are there. Quit and restart the GUI: the same.
4. Click "Show all…". Filter the list, open a folder, "Copy all", paste.
5. Press Tab from the filter to the list: a ring shows until a row is chosen. The arrow keys move, Left and Right close and open, Esc closes the window.
6. With the window open, damage `<database>.errors.zst` and click "Show all…" again: the rows stay, with the problem above them in red.
7. Restore the permissions and run an Update: count and link go.
