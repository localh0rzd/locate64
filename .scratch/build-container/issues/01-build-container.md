# 01: Build container

**What to build:** A way to build locate64 on a machine where only Docker (or Podman) is installed: no Rust, Node, wasm-bindgen, jq or C compiler. Use it from Windows PowerShell or a Linux shell. Local convenience first, but every tool version is pinned, so CI or release could use it later. Agreed in a grilling session on 2026-12-09.

**Blocked by:** none

**Status:** ready-for-human

## Decisions

- **Linux containers, BuildKit only.** The work happens in `docker buildx build`, and `--output type=local,dest=<dir>` copies the results out. Nothing is bind-mounted, so Cargo never works on NTFS through WSL2, and no `target/` appears in the checkout. Use only plain Dockerfile and BuildKit features, so it works under Docker Desktop and Podman.
- **Extend the existing `Dockerfile`; don't add a second one.** Add the new stages `artifacts` and `test`, reusing the existing `web` stage, so Rust 1.100.0, Node 26 and wasm-bindgen are pinned in one place. Put them **before** the final `FROM runtime`: the Server image must stay the default target, because CI, release and `docker build .` depend on it. Pick the new stages only with `--target`.
- **Outputs (x86_64 only):**
  - the web bundle, embedded in the Server as today;
  - the `locate64` CLI/Server as a **static musl** binary, built with `cargo zigbuild` like the `build` stage (reuse it where you can);
  - `locate64-gui` linked against **glibc**, built natively on the `rust:1.100.0-bookworm` base (glibc 2.36). It needs no `-dev` packages, because fontconfig, X11 and Wayland are loaded at run time.
  - Not built: Windows binaries or the installer, the AppImage or tarball, aarch64.
- **Commit stamp:** a `LOCATE64_COMMIT` build argument, passed through to `crates/locate64-cli/build.rs`. `.dockerignore` keeps `.git` out of the build context, so the commit can't be read inside. When the argument is absent, builds behave as they do today.
- **Tests only when asked.** The `test` stage runs:
  1. `xvfb-run -a cargo test --workspace` with `LOCATE64_REQUIRE_CLIPBOARD=1`, as CI's native job does;
  2. `cargo test -p locate64-core --no-default-features`;
  3. the core tests on `wasm32-wasip1`, using Node as the runner (`.cargo/config.toml`);
  4. the web unit tests (vitest).

  Not in the stage: the headless-browser web tests (no Chromium in the image), fmt, clippy, and Windows-only tests.
- **A test failure exports nothing.** With `-Test`, the wrapper runs the `test` target first and exports `artifacts` only if it passes.
- **Separate Cargo target caches** with fixed cache ids: `locate64-target-musl`, `locate64-target-gnu` and `locate64-target-test`. The musl, glibc and test builds must not overwrite one another's caches. The existing image build keeps its current cache unchanged.
- **Wrappers:** `scripts/build-in-container.ps1` and `scripts/build-in-container.sh`, with the same behaviour:
  - `-Test` / `--test`;
  - an output-folder option that defaults to `dist/container/` at the repo root (add it to `.gitignore`);
  - they fill `LOCATE64_COMMIT` from `git rev-parse --short HEAD`, adding `-dirty` when the working tree has uncommitted changes;
  - they exit non-zero on failure.
- **Docs:** the README's Building section shows the raw `docker buildx build` command for each target, the wrappers, what is and isn't built, and how to reclaim cache space (`docker builder prune --filter type=exec.cachemount`). No changes to `CONTEXT.md` and no ADR.

## Acceptance

- [ ] `docker buildx build .` (no `--target`) still produces the same Server image. The CI `docker` job and `scripts/docker-smoke*.sh` still pass.
- [x] `docker buildx build --target artifacts --output type=local,dest=dist/container .` writes `locate64` (static musl; `file` says "statically linked") and `locate64-gui` (dynamically linked against glibc), and nothing else unexpected.
- [x] The exported `locate64` serves the web app (not API-only) and reports the commit passed in `LOCATE64_COMMIT` in its version output.
- [x] `docker buildx build --target test .` runs the four suites above and fails the build when a test fails.
- [x] Wrapper: `-Test` with a failing test exports nothing and exits non-zero. A passing run exports to `dist/container/`. A dirty tree is stamped `<sha>-dirty`.
- [x] A second build after a one-line Rust change reuses the cache: it rebuilds incrementally, not from scratch.
- [ ] Hand check: on the Windows machine, `scripts/build-in-container.ps1 -Test` from a fresh clone, with only Docker Desktop installed, produces both binaries. The exported `locate64-gui` starts on a Linux desktop (Debian 12 / Ubuntu 24.04 or newer).

## Comments

- 2026-12-10, orchestrator: built (8345f04, committed early by another session, plus the review follow-ups). New stages `build-base`, `build-musl`, `build-gui`, `artifacts`, `test-run` and `test`, all before `FROM runtime`; `scripts/docker-smoke.sh` still passes on the default target. `scripts/build-in-container.sh --test` passed end to end on Linux and exported only `locate64` (static musl, serves the web app, `--version` shows `<sha>-dirty`) and `locate64-gui` (glibc PIE). A one-line Rust change rebuilt only locate64-server and locate64-cli. A failing test exported nothing and exited 1. Two repo bugs blocked the test stage and are fixed in their own commits: core tests didn't build without default features, and the CLI panicked writing logs to a closed stderr. `.dockerignore` no longer excludes `docs/` (a Server test includes `docs/deployment.md`). The cargo suites run as an unprivileged `tester` user, because `serve` drops root. The ps1 is untested (no PowerShell here); the Windows hand check is still to do. Docker's build cache grew by about 26 GB (reclaim with `docker builder prune --filter type=exec.cachemount`).

- 2026-12-13, status check: only the Windows hand check is left (ready-for-human). The boxes ticked are the ones the 2026-12-10 run covered on Linux, through the `.sh` wrapper. The first box stays open because the CI `docker` job has not been seen passing.
