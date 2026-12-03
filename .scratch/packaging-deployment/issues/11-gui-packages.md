# 11: GUI packages and installers

**What to build:** Windows x86-64 per-user installer (WiX MSI or Inno Setup) with Start-menu entry, `locate64-gui --register-protocol`, and an offer to run `locate64 schedule install`; uninstall offers to remove both. macOS universal `.app` in a `.dmg`. Linux x86-64 tarball with a `.desktop` file, and an AppImage. On Linux the GUI's first run offers protocol registration and a schedule (stories 37–41). Signing is applied when the certificates from issue 13 are present, otherwise skipped with a warning.

**Blocked by:** 01, 02, 03, 09; external prerequisite: `.scratch/desktop-integration/issues/09`

**Status:** ready-for-agent

- [ ] Dry run produces all three packages
- [ ] Windows CI: silent install registers the protocol; uninstall with the cleanup option removes protocol and schedule
- [ ] The AppImage starts on a clean Linux CI image (smoke test with a virtual display)
- [ ] Linux first-run prompt emits the register and schedule commands only on consent

## Comments

- From update-control (ADR-0012): the GUI runs every local Update as a `locate64 update` process found next to its own executable, so each GUI package must ship the `locate64` CLI binary beside `locate64-gui`.

- 2026-12-03, maintainer: macOS is out of scope: the universal .app/.dmg is wontfix. "All three packages" means the Windows installer, the Linux tarball and the AppImage.
