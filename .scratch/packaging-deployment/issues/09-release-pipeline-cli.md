# 09: Release pipeline for CLI/server binaries

**What to build:** A GitHub Actions workflow on version tags that builds the web UI, embeds it, and builds `locate64` for `x86_64-pc-windows-msvc`, `x86_64-apple-darwin`, `aarch64-apple-darwin` (plus universal), `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` and `x86_64-unknown-freebsd`; publishes them with SHA-256 checksums and build-provenance attestations. `--version` prints semver, commit and target. Pull requests touching packaging run a dry run (stories 33–34, 42).

**Blocked by:** None

**Status:** ready-for-agent

- [ ] Dry run builds every target on a pull request without publishing
- [ ] Each binary's `--version` reports its target and commit
- [ ] Checksums file and attestations are attached on a test tag in a fork
