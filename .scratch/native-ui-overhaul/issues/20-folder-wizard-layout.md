# 20: The folder wizard opens at a usable size and keeps its buttons in view

**What to build:** Fix what the hand check of web-ui-redesign/09 (2026-12-14) found in the desktop's "Add a folder" / "Edit a folder" window (`FolderWizardDialog` in `ui/settings.slint`, `settings_wizard_page.rs`). The steps themselves work.

**Blocked by:** 18 (same files)

**Status:** done

- [x] The window opens high enough for the folder list: at the moment it opens 560×216 px and shows the crumb row and nothing of the list, because it is measured before the Server's answer arrives. A fixed sensible size is fine (the step pages and the list then do not change the window's height), with a minimum size that still shows a few folders
- [x] "Go" and "Up" stay in view with a deep path: the crumbs of `/tmp/a/b/c/d/e` push the whole page wider than the window and both buttons out of it. Only the crumb row may scroll or shorten; its last part (the current folder) is visible
- [x] The folder buttons are even: full width with the name at the left and "hidden" / "symlink" at the right, instead of centred names on buttons of different widths. The crumb "/" alone is not stretched over the full width
- [x] The scroll bar has its own gutter, it does not cover "Up"
- [x] Measured tests where the popups/size tests can (deep path, long list, minimum size); hand check in both themes

## Comments

- 2026-12-14, orchestrator: built in two rounds, the first reviewed (6 must-fix items, all fixed); the second was checked by tests and on screen. Hand check: opens at 560×480, even rows, deep path with the current folder, Go and Up in view (also after Tab to the first crumb and a new path), all four steps at the minimum 480×380 without a sideways scroll bar, the scroll bar beside "Up" also when hovered; light theme, and the dark theme in round one. Not tested: the jump to the top of the list when the folder changes has no test. Done.
