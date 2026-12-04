# 12: Windows: the GUI opens no console window

**What to build:** `locate64-gui.exe` is built for the console subsystem (there is no `#![windows_subsystem = "windows"]`), so starting it from the Start-menu entry the installer adds (packaging-deployment/11), or through a `locate64://` link, also opens a console window. Build the release GUI for the Windows subsystem. Command-line uses still need output: `--register-protocol`, `--help`, and errors before the window opens. Either attach to the parent console when there is one (`AttachConsole(ATTACH_PARENT_PROCESS)`), or report those results another way. Decide which and record the decision here.

**Blocked by:** None

**Status:** done

- [x] Starting the installed GUI from the Start menu or a `locate64://` link shows no console window
- [x] `locate64-gui --register-protocol` run from a terminal still reports its result there
- [x] The installer's silent `--register-protocol` step still succeeds (packaging-deployment/11 `scripts/test-windows-installer.ps1`)

## Comments

- 2026-12-04: found in the packaging-deployment/11 review; filed separately so the installer ticket stays in scope.
- 2026-12-04: decision: attach to the parent console. `locate64-gui` is built for the Windows subsystem (`#![cfg_attr(windows, windows_subsystem = "windows")]`, in debug builds too so the test sees what ships; `tests/windows_subsystem.rs` reads the PE Subsystem field). Early in `main`, `console::attach_parent` calls `AttachConsole(ATTACH_PARENT_PROCESS)`; when stdout/stderr have no handle (a terminal launch without redirection) it points them at `CONOUT$`, and redirected or piped handles are left alone. With no parent console (Start menu, `locate64://` link, the installer's hidden `--register-protocol` run) the attach fails and nothing changes, so no console window opens.
- 2026-12-04: known limit of a Windows-subsystem program run from an interactive cmd or PowerShell: the shell does not wait for it, so the prompt returns before the output appears and the exit code does not reach `$LASTEXITCODE` / `%ERRORLEVEL%`. Workaround: `start /wait locate64-gui --register-protocol` in cmd, or `locate64-gui --register-protocol | Out-Host` in PowerShell (scripts and the installer use `Start-Process -Wait` or Inno's wait, which are fine). Once the command-line paths are past, `console::detach` calls `FreeConsole` (and restores the original std handles), so Ctrl+C or closing the terminal does not take the running GUI with it. `CONOUT$` is opened with read and write access so std treats it as a console (non-ASCII text stays intact).

- 2026-12-04, orchestrator: done. Item 1 checked by hand with a release build launched without a console (no console window; PE subsystem test in `tests/windows_subsystem.rs`); item 2 checked by hand in a real console and by `help_reaches_a_piped_stdout`. Item 3 checked by reading only: `locate64.iss` runs the step `runhidden` and reads the exit code, and a redirected `--unregister-protocol` exits 0; `scripts/test-windows-installer.ps1` was not run (it writes the real HKCU, Start menu and Task Scheduler), so it stays on the packaging-deployment/11 manual checklist.
