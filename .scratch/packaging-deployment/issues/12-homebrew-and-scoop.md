# 12: Homebrew tap and Scoop bucket

**What to build:** The release pipeline updates a Homebrew tap (formula for the CLI, cask for the GUI) and a Scoop bucket manifest from the release checksums (stories 35–36).

**Blocked by:** 09, 11

**Status:** ready-for-agent

- [ ] `brew install` and `brew install --cask` work from the tap on macOS CI for a test release
- [ ] `scoop install` works from the bucket on Windows CI for a test release
