# 03: Desktop GUI renders Web folder links

**What to build:** The Slint GUI shows the two new actions with their labels (`render.rs`) in the row menu, the Action bar and the Preview, after Open in browser and Copy web link. Preview buttons appear only when the row has `has_web_folder_link`. The existing `OpenUrl` / `CopyToClipboard` execution covers the commands. Shortcut hints in the menus show Ctrl+Shift+O / Ctrl+Shift+K (Cmd on macOS), so that no hint shows a shortcut that does something else (native-ui-overhaul/02).

**Blocked by:** 02

**Status:** ready-for-human

- [ ] Hand check list gains "open and copy a Web folder link" (a file, a folder, several files in one folder)
- [ ] The hand check passes in the nested Xwayland setup

## Comments

- 2026-12-15, orchestrator: the GUI row menu and Action bar draw the model's action list, so the two actions appear with no Slint change. Waived: the desktop Preview has no web-link buttons at all (only Open), so it gets none; the agreed rule was "wherever Copy web link shows today". Waived: menu shortcut hints; the GUI shows none for any web-link action.
- 2026-12-15, orchestrator: implemented and reviewed (render test covers the Action bar and the row menu); GUI suite and clippy clean. Only the hand check is left.
