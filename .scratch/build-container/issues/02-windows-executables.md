# 02: Windows executables from the build container

**What to build:** Extend the build container (01) so it can also produce `locate64.exe` and `locate64-gui.exe` for x86_64 Windows. Like the Linux outputs, it should need only Docker or Podman: no Windows machine and no Visual Studio. Agreed on 2026-12-16 after looking at the alternatives (see Decisions). This is for building locally; releases still build their Windows programs on `windows-latest`.

**Blocked by:** none

**Status:** ready-for-human

## Decisions

- **Same target as the release: `x86_64-pc-windows-msvc`, built with `cargo xwin`** (clang-cl and lld-link, plus the MSVC CRT and Windows SDK files that `xwin` downloads). Rejected: `x86_64-pc-windows-gnu` through zig or mingw. It is a different target from the release, and `crates/locate64-gui/build.rs` embeds the icon only for MSVC, so the `.exe` would have no icon.
- **Static CRT, as in the release:** `RUSTFLAGS=-C target-feature=+crt-static` (see `.github/workflows/release.yml`, the `windows` matrix entry and `gui-windows`). The programs must not need the VC++ redistributable.
- **Everything pinned:** the `cargo-xwin` version (`cargo install --locked cargo-xwin@<x.y.z>`) and the CRT and SDK versions it downloads (its options or env vars for the xwin, CRT and SDK versions). The LLVM tools come from the base image's apt (bookworm), or from a pinned apt.llvm.org release if bookworm's clang is too old. Pick the current versions when implementing, and write them down in the Dockerfile comment.
- **Microsoft licence:** `xwin` downloads the CRT and SDK under Microsoft's licence terms, which it accepts for you. That is acceptable for local builds: the container's `.exe`s are not published. Say so in the Dockerfile comment and in the README.
- **Download once:** the CRT and SDK download goes into its own image layer or a cache mount with a fixed id (`locate64-xwin`). It must not be repeated on every build.
- **New stages, all before the final `FROM runtime`** (the Server image stays the default target):
  - `build-windows`, on `build-base` or a sibling of it. It compiles `-p locate64-cli` (with the web bundle from the `web` stage, as `build-musl` does) and `-p locate64-gui`, using the cache id `locate64-target-msvc`. `LOCATE64_COMMIT` is passed through as in `build-musl`. The GUI needs `packaging/icons/locate64.ico` in the context (build.rs reads it) and whatever `ui/*.slint` embeds.
  - `artifacts-windows` (`FROM scratch`), holding only `locate64.exe` and `locate64-gui.exe`.
  - `artifacts` stays Linux-only, so the existing wrapper behaviour doesn't change.
- **Wrappers:** `scripts/build-in-container.sh --windows` and `scripts/build-in-container.ps1 -Windows` export `artifacts-windows` into the same output folder, alongside or instead of the Linux files. Decide which, and state it in `--help` and in the ps1's comment-based help. `--test` / `-Test` still runs only the Linux `test` target first.
- **Not in scope:** running the Windows tests (no Wine), signing, the installer (that is 03), aarch64 Windows.
- **Known risk:** `aws-lc-sys` (through `aws-lc-rs`) compiles C with cmake and may need NASM for the MSVC target. `ring` and `libsqlite3-sys` compile C through `cc`. If `aws-lc-sys` won't cross-build, find out which crate pulls it in (`cargo tree -i aws-lc-sys --target x86_64-pc-windows-msvc`) and report back before changing any TLS feature. Changing the crypto provider is a product decision, not a build fix.

## Acceptance

- [x] `docker buildx build .` (no `--target`) still produces the same Server image, and `scripts/docker-smoke.sh` passes.
- [x] `docker buildx build --platform linux/amd64 --target artifacts-windows --output type=local,dest=dist/container .` writes `locate64.exe` and `locate64-gui.exe` and nothing else. `file` reports both as `PE32+ executable ... x86-64`.
- [x] Neither `.exe` imports `VCRUNTIME140.dll` or an `api-ms-win-crt-*` DLL (check with `objdump -p` or `llvm-readobj --coff-imports`).
- [x] `locate64-gui.exe` carries the icon resource (`llvm-readobj --coff-resources` lists an icon group).
- [x] `locate64.exe --version` shows the commit passed in `LOCATE64_COMMIT`. Check it on Windows, or by finding the string in the binary.
- [x] A second build after a one-line Rust change rebuilds incrementally and doesn't download the CRT/SDK again.
- [ ] `scripts/build-in-container.sh --windows` exports both files and exits non-zero on failure. The ps1 has the same option. It's untested here if there's no PowerShell, so say so.
- [x] README's Building section: the raw command, the wrapper option, the licence note, and the cache ids to prune.
- [ ] Hand check (ready-for-human): on Windows, the exported `locate64-gui.exe` starts, shows its icon, and runs an Update through the `locate64.exe` beside it. `locate64.exe serve` serves the web app.

## Comments

- 2026-12-16, orchestrator: built in stages `windows-tools` (apt clang/lld/llvm 14, cmake, nasm, ninja, cargo-xwin 0.25.0), `windows-xwin` (CRT 14.44.17.14 and SDK 10.0.26100 downloaded once into an image layer), `build-windows` (cache id `locate64-target-msvc`, `+crt-static`) and `artifacts-windows`. `aws-lc-sys` cross-built without changes. Verified on Linux: only the two `.exe`s exported, PE32+ x86-64, no VCRUNTIME/api-ms-win-crt imports, the GUI has RT_ICON/RT_GROUP_ICON, the commit string is in `locate64.exe`, and a one-line Rust change rebuilt only locate64-server and locate64-cli with no CRT/SDK download. `--windows` exports the `.exe`s *instead of* the Linux files (stated in `--help`, the ps1 help and the README). `scripts/docker-smoke.sh` was already failing at `db874b5` (GNU grep treated `app.js` as binary); fixed with `grep -a` in its own commit, and it now passes. The ps1 `-Windows` option is untested (no PowerShell here); the Windows hand check is still to do. Docker build cache grew by about 6 GB.
