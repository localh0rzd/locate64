# 11: GUI packages and installers

**What to build:** Windows x86-64 per-user installer (WiX MSI or Inno Setup) with Start-menu entry, `locate64-gui --register-protocol`, and an offer to run `locate64 schedule install`; uninstall offers to remove both. macOS universal `.app` in a `.dmg`. Linux x86-64 tarball with a `.desktop` file, and an AppImage. On Linux the GUI's first run offers protocol registration and a schedule (stories 37–41). Signing is applied when the certificates from issue 13 are present, otherwise skipped with a warning.

**Blocked by:** 01, 02, 03, 09; external prerequisite: `.scratch/desktop-integration/issues/09`

**Status:** ready-for-human

- [ ] Dry run produces all three packages
- [ ] Windows CI: silent install registers the protocol; uninstall with the cleanup option removes protocol and schedule
- [ ] The AppImage starts on a clean Linux CI image (smoke test with a virtual display)
- [x] Linux first-run prompt emits the register and schedule commands only on consent

## Comments

- From update-control (ADR-0012): the GUI runs every local Update as a `locate64 update` process found next to its own executable, so each GUI package must ship the `locate64` CLI binary beside `locate64-gui`.

- 2026-12-03, maintainer: macOS is out of scope: the universal .app/.dmg is wontfix. "All three packages" means the Windows installer, the Linux tarball and the AppImage.

- 2026-12-04, implementer: **the AppImage's first run offers no schedule (deviates from story 40).** The AppImage's `locate64` CLI lives in a temporary mount that disappears when the GUI exits, so an OS timer registered from it would point at a path that no longer exists when it fires. The protocol registration is offered and names the AppImage file itself (`$APPIMAGE`). Users who want the nightly Update use the tarball or run `locate64 schedule install` with an installed CLI. Documented in `docs/deployment.md`.

- 2026-12-04, implementer: the pinned SHA-256 of the AppImage type2 runtime (`release.yml`, `gui-linux`) was computed from a local download; upstream publishes it only as a rolling `continuous` asset with no checksum. The `appimagetool` 1.9.0 hash was computed the same way. If upstream replaces the runtime, the job fails its check and the hash must be re-pinned.

- 2026-12-04, implemented and reviewed twice; the fixes are in. On Windows the full `cargo test --workspace` passes. A debug build of the Inno Setup installer passed `scripts/test-windows-installer.ps1` locally before the review fixes; the installer was not rebuilt after them. The test touched this machine's HKCU class key, Task Scheduler and Start menu, and all were confirmed removed afterwards. The implementer also added Windows `register_protocol` (registry under `HKCU\Software\Classes\locate64`), which was still a TODO and which the installer needs.
  - **Left for a human (why ready-for-human):** none of the workflow jobs (`gui-windows`, `gui-linux`, `gui-linux-smoke`) has run. Open a PR touching `packaging/**` and watch the dry run: all three packages, the silent install and uninstall, and the AppImage smoke test. Nothing for Linux (tarball, AppImage, first-run window) was built or run here.
  - **Review nits not done:**
    - The "03:00" text in `first_run_app.rs` is not built from `OFFERED_SCHEDULE`.
    - `FirstRun::offer` checks `answered` twice.
    - Both the workflow and `build-windows-installer.sh` look for ISCC.
    - `needs: [check, build]` repeats `check`.
  - Console window on GUI start: see desktop-integration/12.
