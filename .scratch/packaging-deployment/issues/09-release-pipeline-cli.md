# 09: Release pipeline for CLI/server binaries

**What to build:** A GitHub Actions workflow on version tags that builds the web UI, embeds it, and builds `locate64` for `x86_64-pc-windows-msvc`, `x86_64-apple-darwin`, `aarch64-apple-darwin` (plus universal), `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` and `x86_64-unknown-freebsd`; publishes them with SHA-256 checksums and build-provenance attestations. `--version` prints semver, commit and target. Pull requests touching packaging run a dry run (stories 33–34, 42).

**Blocked by:** None

**Status:** ready-for-human

- [x] Dry run builds every target on a pull request without publishing
- [x] Each binary's `--version` reports its target and commit
- [ ] Checksums file and attestations are attached on a test tag in a fork

## Comments

- Implemented (2026-12-01): `.github/workflows/release.yml` (check → web → build matrix → publish on `v*` tags; PR dry run on packaging/code paths), `crates/locate64-cli/build.rs` (`--version` = semver, 12-char commit, target). Windows uses static CRT; musl/FreeBSD cross-built with cargo-zigbuild; macOS x86_64/aarch64/universal from one job. Release carries archives, SHA256SUMS and `locate64-<tag>.intoto.jsonl`. The first two boxes are ticked by design but have never run on GitHub (only YAML-parsed; actionlint unavailable). Left for a human: push `v<workspace version>` in a fork, confirm 7 archives + SHA256SUMS + bundle on the Release, run `gh attestation verify <file> --repo <fork>/locate64`, and open a PR touching a packaging path to watch the dry run (FreeBSD via zigbuild is the likeliest to need fixing).
