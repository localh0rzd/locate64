# 03: Windows installer with NSIS instead of Inno Setup

**What to build:** Replace the Inno Setup installer (`packaging/windows/locate64.iss`) with an NSIS one that does the same things. NSIS's compiler, `makensis`, runs natively on Linux, so the installer can be built in the build container and on Linux CI runners with no Wine and no Windows machine. Agreed on 2026-12-16. Rejected: Inno Setup under Wine (fragile); MSI via `wixl` (supports only part of WiX, custom actions are weak, per-user MSI is awkward); MSIX (needs signing to install, and its sandbox changes how the protocol and Task Scheduler registration work).

**Blocked by:** none (the container step at the end needs 02)

**Status:** ready-for-human

## Decisions

- **Same behaviour as the Inno installer.** Keep everything `locate64.iss` does today, and keep `docs/deployment.md` (the installer section, around "The Windows installer puts the programs under...") true:
  - per-user install with no admin rights (`RequestExecutionLevel user`) into `$LOCALAPPDATA\Programs\locate64`, with the folder changeable on the Directory page;
  - installs `locate64-gui.exe` and `locate64.exe` side by side (the GUI starts Updates with the CLI next to it, ADR-0012);
  - a Start-menu shortcut "locate64";
  - after install, runs `locate64-gui.exe --register-protocol` hidden;
  - an optional, unticked component "Update my Indexes every night at 03:00", which runs `locate64.exe schedule install --daily 03:00` hidden;
  - a Finish-page option "Start locate64", skipped in silent mode;
  - an entry in Apps & features under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\locate64`, with DisplayName, DisplayVersion, Publisher, DisplayIcon, UninstallString, QuietUninstallString, InstallLocation, NoModify and NoRepair;
  - the uninstaller: before removing the files, it offers to run `locate64-gui.exe --unregister-protocol` and `locate64.exe schedule remove` (a Yes/No question in a normal run). In a silent run it does so only when given `/CLEANUP`. It logs a cleanup command that fails or exits non-zero, and still continues;
  - installer icon `packaging/icons/locate64.ico`, solid LZMA compression, Modern UI 2 pages;
  - output name unchanged: `locate64-gui-<version>-x86_64-setup.exe`, so the release assets, Scoop manifests and docs links stay the same.
- **Upgrades:** installing over an existing NSIS install replaces it in place. If an **Inno Setup** install is found (the uninstall key `{6B2A0F0E-3D3C-4C55-9E55-4F0C5D2E7A64}_is1` under HKCU), the installer runs its `unins000.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART` (without `/CLEANUP`, so the user keeps the registrations), then installs. The user must not be left with two "locate64" entries.
- **Files:** `packaging/windows/locate64.nsi` replaces `locate64.iss`, and the `.iss` is deleted. Version, input folder and output folder are passed as `makensis -DAppVersion=… -DBinDir=… -DOutputDir=…`. The uninstaller is written as `uninstall.exe` in the install folder.
- **Pinned NSIS:** in the container, use the Debian `nsis` package of the base image (bookworm ships 3.08), or a pinned source build if bookworm's version is missing a needed feature. In CI, the same version.
- **`scripts/build-windows-installer.sh`** calls `makensis`. Same arguments (`BIN_DIR VERSION OUT_DIR`), same printed path. It works on Linux and in Git Bash on Windows (`makensis` from `choco install nsis` there). Remove the `cygpath` handling where `makensis` doesn't need it.
- **`scripts/test-windows-installer.ps1`** keeps its checks but uses NSIS flags: `/S` and `/D=<dir>` (which must be the last argument, unquoted) to install, and `uninstall.exe /S [/CLEANUP]` to uninstall. NSIS's uninstaller copies itself to temp and returns at once unless given `_?=<dir>`. Wait for it properly, as the script does today for Inno. Add one check for the Inno-to-NSIS upgrade path if a released Inno installer can be fetched on the runner; otherwise do that check by hand (see Acceptance).
- **Release workflow (`gui-windows`):** swap the Inno Setup step for NSIS. Building the installer may move to a Linux job, but signing (`scripts/sign-windows.sh`) and the silent install test stay on `windows-latest`. Keep the change minimal: build it on the same runner as today, with `makensis` from choco.
- **Build container (needs 02):** add `nsis` to the Windows stage and put the unsigned `locate64-gui-<version>-x86_64-setup.exe` into `artifacts-windows`. The version is `0.0.0-<commit>`, or a `LOCATE64_VERSION` build argument. If 02 hasn't landed yet, leave this part for later and add a comment on 02.
- **Docs:** `docs/deployment.md` changes "(Inno Setup)" to NSIS, and the silent-install flags if they are documented. README Building section: the installer comes out of the container when 02 is done. `CHANGELOG.md`: note the installer change and that upgrading from the old installer is automatic.

## Acceptance

- [x] `makensis` builds `locate64-gui-<version>-x86_64-setup.exe` on Linux from a folder holding the two `.exe`s (`scripts/build-windows-installer.sh dist 1.2.3 out`).
- [ ] `scripts/test-windows-installer.ps1` passes on `windows-latest` against the NSIS installer: install with and without the schedule, protocol registered, uninstall without `/CLEANUP` keeps the registrations, uninstall with `/CLEANUP` removes them and the program.
- [ ] The release workflow's `gui-windows` job passes (on a PR run), including signing when the secrets are present.
- [x] `packaging/windows/locate64.iss` is gone, and nothing (scripts, workflows, docs) mentions Inno Setup or `iscc` any more, apart from the upgrade code and the changelog.
- [x] With 02 done: `--target artifacts-windows` also exports the setup `.exe`.
- [ ] Hand check (ready-for-human) on Windows: a normal (non-silent) install and uninstall look right (pages, icon, Start-menu entry, Apps & features entry, cleanup question). Installing the new installer over an existing Inno-installed release leaves one entry and keeps the `locate64://` registration and the schedule.

## Comments

- 2026-12-16, orchestrator: built. `packaging/windows/locate64.nsi` (NSIS 3.08, bookworm's `nsis=3.08-*`; CI pins `choco install nsis --version=3.08` and checks `makensis -VERSION`) replaces the `.iss`. The container gets a separate `build-installer` stage (so installer changes don't invalidate the cached xwin layers), and `artifacts-windows` now also exports `locate64-gui-<version>-x86_64-setup.exe` (`0.0.0-<commit>` or `LOCATE64_VERSION`). Additions beyond the Inno behaviour: a `/SCHEDULE` silent switch (NSIS has no silent task list), failures of the hidden register/schedule/cleanup commands appended to `%TEMP%\locate64-setup.log`, the x64-only check, `InstallDirRegKey` so an upgrade stays in a custom folder, and an Inno upgrade adopts the Inno `InstallLocation` (unless `/D=` names a non-default folder) so the kept schedule's path stays valid; the Inno uninstaller runs in a hidden first section (cancelling the wizard leaves it alone) and the install aborts if Inno's key and `unins000.exe` aren't gone within 60 s. `docs/deployment.md` says to close locate64 before upgrading or uninstalling (no Restart Manager in NSIS). Verified under wine 12 in a throwaway prefix: silent install with `/SCHEDULE` into a custom `/D`, a reinstall without `/D` landing in the same folder, the nine Apps & features values, protocol registered, uninstall with `_?=` with and without `/CLEANUP` (registration kept / removed), and a fake Inno key upgrade into its `InstallLocation` leaving one entry. Not verified: `scripts/test-windows-installer.ps1` and the release `gui-windows` job (no PowerShell/Windows here), whether Chocolatey still serves nsis 3.08, the Task Scheduler side, the 60 s abort path, the wizard pages, and an upgrade from a real Inno release (no release could be checked: `gh` isn't installed and no tags were found), so the Inno-upgrade check stays a hand check.
