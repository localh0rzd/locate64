# 06: Slint renders Update controls and progress

**What to build:** Render the 04 view model in the Slint GUI: Update now / Stop / Update all in the sidebar ⋯ menus, the compact progress line on Database rows, the detailed progress block in Settings → Databases and Server administration, and the Stop confirmation dialog. Add it as a pass of search-window/16 and settings-window/16 (append a note under their `## Comments`). Check it by eye against the mockup style.

**Blocked by:** 05; external prerequisite: `.scratch/search-window/issues/16`, `.scratch/settings-window/issues/16` (their current passes)

**Status:** ready-for-agent

- [ ] Sidebar row shows the compact line while updating or queued
- [ ] Settings shows every detailed field, with ≈ on estimates
- [ ] Stop after 60 s opens the confirmation; before, it stops at once
- [ ] Non-Admin Server rows show no controls
