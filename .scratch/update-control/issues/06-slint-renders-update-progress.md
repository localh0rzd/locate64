# 06: Slint renders Update controls and progress

**What to build:** Render the 04 view model in the Slint GUI: Update now / Stop / Update all in the sidebar ⋯ menus, the compact progress line on Database rows, the detailed progress block in Settings → Databases and Server administration, and the Stop confirmation dialog. Add it as a pass of search-window/16 and settings-window/16 (append a note under their `## Comments`). Check it by eye against the mockup style.

**Blocked by:** 05; external prerequisite: `.scratch/search-window/issues/16`, `.scratch/settings-window/issues/16` (their current passes)

**Status:** done

- [x] Sidebar row shows the compact line while updating or queued
- [x] Settings → Databases shows every detailed field, with ≈ on estimates
- [x] Stop after 60 s opens the confirmation; before, it stops at once
- [x] Non-Admin Server rows show no controls

## Comments

**Deferred to settings-window/16:** the detailed progress block in Server administration. The Slint Settings window has no Server administration section yet; `ServerDatabaseView.update` (compact line, details, controls) is ready in the model for it.

**Resolved (06):** the "From 05" items below are done: the notification text is localised with the other Update messages, macOS (`osascript`) and Windows (PowerShell toast) backends exist behind cfg (compiled on Linux only), and per-path errors of a local Update reach the Settings result (read from the child's stderr, all counted, the first 200 kept).

**From 05 (open items for this ticket):** the desktop notification text in `crates/locate64-gui/src/update_host.rs` is plain English and only Linux (`notify-send`) has a backend; localise it with the other Update messages and add the macOS and Windows backends. The host also does not read the CLI's result line, so a successful local Update's Settings result has no per-path errors; pass them through if the window shows them.
