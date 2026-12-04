# 12: Homebrew tap and Scoop bucket

**What to build:** The release pipeline updates a Homebrew tap (formula for the CLI, cask for the GUI) and a Scoop bucket manifest from the release checksums (stories 35–36).

**Blocked by:** 09, 11

**Status:** ready-for-human

- [ ] ~~`brew install` and `brew install --cask` work from the tap on macOS CI for a test release~~ — wontfix: macOS is out of scope (2026-12-03)
- [ ] `scoop install` works from the bucket on Windows CI for a test release

## Comments

- 2026-12-03, maintainer: macOS is out of scope: the Homebrew tap (formula and cask) is wontfix. Only the Scoop bucket remains.
- 2026-12-04, agent: Scoop bucket done.
  - `scripts/make-scoop-manifests.ps1` writes two manifests from the release checksums: `locate64` (CLI) and `locate64-gui` (GUI zip `locate64-gui-<tag>-x86_64-windows.zip`).
  - The `scoop` job in `release.yml` installs both manifests from locally served zips, checks the versions, shims and uninstall, and gates publish.
  - The `scoop-bucket` job pushes to `vars.SCOOP_BUCKET_REPO` with `secrets.SCOOP_BUCKET_TOKEN`. It skips when the tag is older than the bucket's current version.
  - `scripts/test-scoop-manifests.ps1` passes locally.
  - **Not verified:** the workflow jobs have not run (no CI on this VM, Scoop not installed, YAML not linted). The bucket repo, variable and secret still have to be set up by a human. To close: push a test tag and check that the `scoop` job is green and the bucket updated.
