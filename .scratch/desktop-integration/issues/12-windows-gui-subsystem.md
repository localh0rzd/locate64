# 12: Windows: the GUI opens no console window

**What to build:** `locate64-gui.exe` is built for the console subsystem (there is no `#![windows_subsystem = "windows"]`), so starting it from the Start-menu entry the installer adds (packaging-deployment/11), or through a `locate64://` link, also opens a console window. Build the release GUI for the Windows subsystem. Command-line uses still need output: `--register-protocol`, `--help`, and errors before the window opens. Either attach to the parent console when there is one (`AttachConsole(ATTACH_PARENT_PROCESS)`), or report those results another way. Decide which and record the decision here.

**Blocked by:** None

**Status:** needs-triage

- [ ] Starting the installed GUI from the Start menu or a `locate64://` link shows no console window
- [ ] `locate64-gui --register-protocol` run from a terminal still reports its result there
- [ ] The installer's silent `--register-protocol` step still succeeds (packaging-deployment/11 `scripts/test-windows-installer.ps1`)

## Comments

- 2026-12-04: found in the packaging-deployment/11 review; filed separately so the installer ticket stays in scope.
