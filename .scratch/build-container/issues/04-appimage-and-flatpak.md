# 04: AppImage and Flatpak from the build container and the other Linux packaging paths

**What to build:** The build container's Linux `artifacts` target, and every other way locate64's Linux GUI gets packaged (`scripts/package-linux-gui.sh`, the release workflow's `gui-linux` job), also produce an **AppImage** and a **Flatpak bundle**. The AppImage already exists in the release workflow (packaging-deployment/11); the container doesn't make it yet. The Flatpak is new everywhere. Asked for by the user on 2026-12-17 ("build container (and other ways to compile) should also create appimage and flatpak artifacts"); the decisions below were taken by the orchestrator.

**Blocked by:** none

**Status:** ready-for-human

## Decisions

### One packaging script

- `scripts/package-linux-gui.sh BIN_DIR TAG OUT_DIR` stays the single place that packages the Linux GUI. It now writes three files: the tarball and the AppImage as today, plus `locate64-gui-TAG-x86_64.flatpak`. The container stage and the release job both call it, so they can't drift apart.
- The Flatpak part needs `flatpak` on PATH (`flatpak build-finish`, `build-export`, `build-bundle`; no `flatpak-builder`, no bubblewrap, no runtime or SDK installed). If `flatpak` is missing the script fails with a clear message. Don't skip silently.

### Flatpak

- **Repackage the binaries; don't rebuild.** No `flatpak-builder` manifest that compiles Rust in the SDK. That would need bubblewrap (user namespaces, which `docker buildx build` doesn't give) and the SDK download. Instead, build the build directory by hand: `metadata`, `files/bin/locate64-gui`, `files/bin/locate64`, `files/share/...`. Then run `flatpak build-finish` (permissions, command), `flatpak build-export` into a throwaway repo, and `flatpak build-bundle` (with `--runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo`, so installing the bundle can fetch the runtime from Flathub). If one of these steps turns out to need the runtime installed or a sandbox, report back before switching approach.
- **App id `io.github.localh0rzd.locate64`** (from the GitHub remote). **Runtime `org.freedesktop.Platform` branch `26.08`**, the current one. The glibc 2.36 GUI from the container runs on its newer glibc, and fontconfig, X11, Wayland and xkbcommon are in the runtime. Bundle branch `stable`. Pin both in one place in the script, with a comment.
- **Permissions (finish-args):** `--socket=wayland`, `--socket=fallback-x11`, `--share=ipc`, `--device=dri`, `--share=network` (Servers, sync), `--filesystem=host` (a file indexer must see the user's files; read-write because opening, copying and dropping files act on them). Say why in a comment next to each one. Nothing else.
- **Files:** a desktop file and AppStream metainfo under `packaging/linux/flatpak/`, named after the app id. The desktop file is the existing one with `Exec=locate64-gui %u`, `Icon=io.github.localh0rzd.locate64` and `MimeType=x-scheme-handler/locate64;`, so Flatpak's exported desktop file makes it the `locate64://` handler with no registration step. Icons: the existing SVG and PNGs, installed under the app-id name. The metainfo is minimal but valid (id, name, summary, licence from `Cargo.toml`, launchable). Check it with `appstreamcli validate` or `desktop-file-validate` where available, but don't make the build depend on them.
- **GUI behaviour inside the sandbox** (Rust, test-first at the existing seams, `protocol.rs` / `first_run.rs` / `first_run_app.rs` / `app_icon.rs` and the Settings host):
  - Detect Flatpak from `FLATPAK_ID` (set by `flatpak run`). Read the environment in one place, like `in_appimage()`, and keep a pure function over the passed-in value for tests.
  - **Protocol:** the package's desktop file already handles `locate64://`, so in a Flatpak the first-run window doesn't offer registration, and the Settings protocol toggle is unavailable (the section's existing `available: false` path). Registering would only write into the sandbox's private `XDG_DATA_HOME`.
  - **Schedule:** not offered on first run, like the AppImage (`/app/bin/locate64` doesn't exist on the host when a systemd timer fires). Settings' schedule section follows whatever the AppImage case does today. If that already depends on `in_appimage()`, extend the same check.
  - So in a Flatpak the first-run window doesn't appear at all.
  - **App id:** under Flatpak, `set_app_id` uses `$FLATPAK_ID` (Wayland app id / WM class), so the window matches the exported desktop file and gets its icon. Everywhere else it stays `locate64-gui`.
- **Known limits, documented, not fixed:** the "Open with" list sees only the runtime's applications (the host's `.desktop` files aren't visible), opening a file goes through the OpenURI portal via `xdg-open`, the GUI's thumbnail cache is under `~/.var/app/<id>/cache`, and there's no schedule (use `locate64 schedule install` from the tarball, or the static CLI).

### AppImage in the container

- Same pinned `appimagetool` 1.9.0 and type2 runtime as `release.yml`, fetched with `ADD --checksum=sha256:...` using the same hashes. Keep the two in sync and say so in both places.
- `APPIMAGE_EXTRACT_AND_RUN=1` (already set by the script), so there's no FUSE in the build.

### Container stages

- A new stage `package-linux` (on `rust:1.100.0-bookworm` or `debian:bookworm-slim`, before the final `FROM runtime`) installs `flatpak` from bookworm's apt (pin the package version, as `nsis=3.08-*` is pinned), adds appimagetool and the runtime, copies `locate64` from `build-musl` and `locate64-gui` from `build-gui`, and runs `scripts/package-linux-gui.sh` with tag = `LOCATE64_VERSION`, else `0.0.0-<LOCATE64_COMMIT>` (as `build-installer` does).
- `artifacts` exports `locate64`, `locate64-gui`, and the three packages from `package-linux`. Changing a packaging file must not invalidate the cargo stages (copy only what the stage needs, after the binaries).
- The wrappers (`.sh` and `.ps1`) need no new option. Update their help text to list the new files. `--windows` is unchanged.

### Release workflow

- `gui-linux` installs `flatpak` from apt (ubuntu-22.04) and uploads the `.flatpak` with the other two (the script already writes it into `out/`).
- `gui-linux-smoke` gains a Flatpak check. Install `flatpak`, add Flathub as a **user** remote, install `org.freedesktop.Platform//26.08` and the bundle with `--user`, then run `scripts/smoke-flatpak.sh`. CI runs are off for now (2c330d7), so write the job but don't expect it to have run.

### Smoke test

- `scripts/smoke-flatpak.sh path/to/x.flatpak` installs the bundle into a **private** installation (`FLATPAK_USER_DIR=<scratch>`, so the user's real Flatpak installation is never touched), using a runtime already installed system-wide or in that private dir. It checks:
  - `flatpak run <id> --version` prints `locate64-gui ...`;
  - `flatpak run --command=locate64 <id> --version` prints the commit;
  - the installed metadata has exactly the finish-args above;
  - the exported desktop file has `MimeType=x-scheme-handler/locate64;`.

  It uninstalls and removes its scratch dir on exit. Opening a window isn't required. If a display is easy to provide (see the nested-Xwayland note in the agent memory), do it, but it's optional.
- This machine has `flatpak` 1.16 and `org.freedesktop.Platform//26.08` installed system-wide, so the smoke test can run here without downloading the runtime. It has no `xvfb-run` and no `ostree` CLI.

### Docs

- `README.md` Building section: the container's Linux outputs now include the tarball, the AppImage and the `.flatpak`. Update the "Not built" line.
- `docs/deployment.md` GUI packages: a row for `locate64-gui-<tag>-x86_64.flatpak`, how to install it (`flatpak install --user ./locate64-gui-...flatpak`, which pulls the runtime from Flathub), the permissions it has and why, and the known limits above.
- `docs/environment.md`: `FLATPAK_ID` (read by the GUI) and any new packaging variable.
- `CHANGELOG.md`: one line.

## Acceptance

- [x] `scripts/package-linux-gui.sh BIN_DIR TAG OUT` writes the tarball, the AppImage and `locate64-gui-TAG-x86_64.flatpak`, and fails clearly without `flatpak` on PATH.
- [x] `docker buildx build --platform linux/amd64 --target artifacts --output type=local,dest=dist/container .` writes `locate64`, `locate64-gui`, the tarball, the AppImage and the `.flatpak`, and nothing else.
- [x] `docker buildx build .` (no `--target`) still produces the same Server image, and `scripts/docker-smoke.sh` passes.
- [x] `scripts/smoke-flatpak.sh` passes on the container's `.flatpak` on this machine, in a private installation.
- [x] The container's AppImage runs `--version` (`APPIMAGE_EXTRACT_AND_RUN=1`) and carries `usr/bin/locate64`.
- [x] Rust: under `FLATPAK_ID` the first run offers nothing, the Settings protocol section is unavailable, and the app id is the Flatpak id. Tests at the seams, and the full suite passes.
- [x] A second container build after a change to `packaging/linux/flatpak/*` reuses the cargo stages (no Rust rebuild).
- [ ] `release.yml` `gui-linux` uploads the `.flatpak`, and `gui-linux-smoke` runs the Flatpak smoke test (not run: CI is off).
- [x] Docs as above.
- [ ] Hand check (ready-for-human): install the `.flatpak` on a real desktop. The window opens with its icon, an Update of a home folder works, and a `locate64://` link opens the app.

## Comments

- 2026-12-17, implementer: built everything in the ticket. `flatpak build-finish` validates icons under bubblewrap, which `docker buildx build` forbids (`bwrap: Creating new namespace failed`) and which has no switch, so (as agreed with the coordinator) `scripts/package-linux-gui.sh` writes the `[Context]` finish-args and copies `files/share/{applications,metainfo,icons}` into `export/` by hand, the same way inside and outside Docker; `build-export` validates too but has `--disable-sandbox`, which is used. Compared with what `build-finish` produced on this host (flatpak 1.16): the same exports and metadata, except that `build-finish` also listed `x11` in `sockets`, which `fallback-x11` makes unnecessary, so it is left out (exactly the five finish-args of the ticket). Verified: container `artifacts` exports exactly `locate64`, `locate64-gui`, the tarball, the AppImage (`APPIMAGE_EXTRACT_AND_RUN=1 ... --version` prints `locate64-gui 0.1.0`; `usr/bin/locate64` present) and the `.flatpak`; `scripts/smoke-flatpak.sh` passes on the container's `.flatpak` in a private FLATPAK_USER_DIR (the real CLI prints `locate64 0.1.0 (commit abc1234, x86_64-unknown-linux-musl)`); after changing a file in `packaging/linux/flatpak/` a second container build reused `build-gui` and `build-musl` (CACHED, no `Compiling`); `docker build .` default target plus `scripts/docker-smoke.sh` passes; `cargo test -p locate64-gui` passes (1180 integration tests). Not verified: release.yml (CI is off; YAML parses), the hand check on a real desktop, opening a window from the Flatpak. Unrelated: `locate64-server` `web_preview::the_preview_pane_renders_each_kind_of_fixture_in_a_browser` fails on a rerun alone with `FAIL zzphoto.png: Thumbnails view loads lazy images from the thumbnail endpoint` / `timed out waiting for a larger bucket` (no server or web code was touched).

- 2026-12-17, implementer, review fixes: stale `build-finish` wording removed (the script says build-export and build-bundle only); `release.yml` smoke step comment now says the script installs into the runner's user installation (`FLATPAK_USER_DIR`, where the runtime is) and uninstalls afterwards, `smoke-flatpak.sh` documents the same, and the unused `desktop-file-utils` is gone from the smoke job; `install_hicolor_pngs` takes an icon name and serves the Flatpak too; `$FLATPAK_ID` is read only by `protocol::this_flatpak_id()` (used by `in_flatpak()` and `set_app_id()`), and `protocol_registration_available(os_can, in_flatpak)` takes the bool; the app-id test moved to `tests/app_icon.rs`; the metainfo has a `<developer>` (`appstreamcli validate --no-net` clean apart from one pedantic note). **Decision (approved by the coordinator): in a Flatpak, Settings' schedule section is unavailable too** (`schedule_runner` returns `None` under `in_flatpak()`), because `/app/bin/locate64` does not exist on the host when a timer fires. No test for it: `schedule_runner` is private to the `locate64-gui` binary crate and builds on `current_exe()`, so there is no seam; the first-run side shares `in_flatpak()` and is covered through `FirstRun::protocol_handled_by_package`. Re-ran: `cargo check`, full `cargo test -p locate64-gui` (passes), `bash -n` on the scripts, and `package-linux-gui.sh` plus `smoke-flatpak.sh` outside Docker (fake appimagetool, GUI debug binary and a stub CLI), with and without a caller-supplied `FLATPAK_USER_DIR`; both pass.

