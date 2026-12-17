#!/usr/bin/env bash
# Packages the Linux x86-64 GUI: a tarball with a .desktop file, an AppImage and a Flatpak bundle.
#   scripts/package-linux-gui.sh BIN_DIR TAG OUT_DIR
# BIN_DIR holds the locate64-gui and locate64 binaries (the GUI runs Updates
# with the CLI found next to it, so both ship in every package).
# Writes locate64-gui-TAG-x86_64-linux.tar.gz, locate64-gui-TAG-x86_64.AppImage and
# locate64-gui-TAG-x86_64.flatpak.
# Needs APPIMAGETOOL (path of appimagetool) and APPIMAGE_RUNTIME (path of the
# pinned type2 runtime-x86_64 file, so nothing is downloaded while packaging).
# Needs `flatpak` on PATH (build-export and build-bundle only: no
# flatpak-builder, no sandbox, no runtime installed).
set -euo pipefail
bin_dir="$(cd "${1:?BIN_DIR}" && pwd)"; tag="${2:?TAG}"; out_dir="${3:?OUT_DIR}"
here="$(cd "$(dirname "$0")/.." && pwd)"
pk="$here/packaging/linux"
mkdir -p "$out_dir"; out_dir="$(cd "$out_dir" && pwd)"
command -v flatpak >/dev/null || {
  echo "flatpak is not on PATH: install it (apt-get install flatpak) to build the .flatpak" >&2
  exit 1
}
for f in locate64-gui locate64; do
  [ -x "$bin_dir/$f" ] || { echo "$bin_dir/$f is missing" >&2; exit 1; }
done
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

# The generated PNG sizes of the app icon, into <share dir>/icons/hicolor/<n>x<n>/apps
# under the name $2 (default locate64).
install_hicolor_pngs() {
  local s
  for s in 16 32 48 64 128 256; do
    install -Dm644 "$pk/../icons/locate64-$s.png" "$1/icons/hicolor/${s}x${s}/apps/${2:-locate64}.png"
  done
}

# ---- tarball: a prefix layout, unpack under ~/.local or /opt ----
name="locate64-gui-$tag-x86_64-linux"
root="$work/$name"
install -Dm755 "$bin_dir/locate64-gui" "$root/bin/locate64-gui"
install -Dm755 "$bin_dir/locate64" "$root/bin/locate64"
install -Dm644 "$pk/locate64-gui.desktop" "$root/share/applications/locate64-gui.desktop"
install -Dm644 "$pk/locate64.svg" "$root/share/icons/hicolor/scalable/apps/locate64.svg"
install_hicolor_pngs "$root/share"
cat > "$root/README.txt" <<TXT
locate64 GUI $tag (Linux x86-64)

Run bin/locate64-gui. Keep bin/locate64 next to it: the GUI runs Updates with it.
For a menu entry, copy share/ into ~/.local/share (and bin/ onto your PATH, or
set Exec= in the .desktop file to the full path of locate64-gui).
On first run the GUI offers to register locate64:// links and a nightly Update schedule.
TXT
tar -C "$work" -czf "$out_dir/$name.tar.gz" "$name"

# ---- AppImage ----
appdir="$work/locate64.AppDir"
install -Dm755 "$bin_dir/locate64-gui" "$appdir/usr/bin/locate64-gui"
install -Dm755 "$bin_dir/locate64" "$appdir/usr/bin/locate64"
install -Dm755 "$pk/AppRun" "$appdir/AppRun"
install -Dm644 "$pk/locate64-gui.desktop" "$appdir/locate64-gui.desktop"
install -Dm644 "$pk/locate64.svg" "$appdir/locate64.svg"
install_hicolor_pngs "$appdir/usr/share"
ln -s locate64.svg "$appdir/.DirIcon"
# The runtime comes from the pinned file (--runtime-file); extract-and-run needs no FUSE here.
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "${APPIMAGETOOL:?APPIMAGETOOL}" --no-appstream \
  --runtime-file "${APPIMAGE_RUNTIME:?APPIMAGE_RUNTIME}" \
  "$appdir" "$out_dir/locate64-gui-$tag-x86_64.AppImage"

# ---- Flatpak: the same binaries repackaged, not rebuilt ----
# Pinned in this one place. The runtime is the freedesktop platform: the glibc 2.36
# GUI runs on its newer glibc, and fontconfig, X11, Wayland and xkbcommon are in it.
fp_id=io.github.localh0rzd.locate64
fp_runtime=org.freedesktop.Platform
fp_sdk=org.freedesktop.Sdk
fp_runtime_branch=26.08
fp_branch=stable
fp="$work/flatpak"
install -Dm755 "$bin_dir/locate64-gui" "$fp/files/bin/locate64-gui"
install -Dm755 "$bin_dir/locate64" "$fp/files/bin/locate64"
install -Dm644 "$pk/flatpak/$fp_id.desktop" "$fp/files/share/applications/$fp_id.desktop"
install -Dm644 "$pk/flatpak/$fp_id.metainfo.xml" "$fp/files/share/metainfo/$fp_id.metainfo.xml"
install -Dm644 "$pk/locate64.svg" "$fp/files/share/icons/hicolor/scalable/apps/$fp_id.svg"
install_hicolor_pngs "$fp/files/share" "$fp_id"
# `flatpak build-init` would want the runtime installed, so the metadata is written by hand.
cat > "$fp/metadata" <<META
[Application]
name=$fp_id
runtime=$fp_runtime/x86_64/$fp_runtime_branch
sdk=$fp_sdk/x86_64/$fp_runtime_branch
command=locate64-gui
META
# Permissions, nothing else (finish-args, written into [Context] by hand):
#   wayland, fallback-x11  the window (X11 only where there is no Wayland)
#   ipc                    shared memory X11 needs
#   dri                    GPU rendering of the window
#   network                Servers and sync
#   filesystem=host        a file indexer must see the user's files; read-write because
#                          opening, copying and dropping files act on them
# `flatpak build-finish` (not used) would write this and copy the files into export/, but it
# validates the icons under bubblewrap, which `docker buildx build` does not allow, and has
# no switch to skip that, so both are done here, the same way everywhere (flatpak rewrites
# Exec= when installing). build-export validates too but has --disable-sandbox (our own
# icons, so running the validator unsandboxed is fine).
cat >> "$fp/metadata" <<META

[Context]
shared=network;ipc;
sockets=wayland;fallback-x11;
devices=dri;
filesystems=host;
META
for f in applications/$fp_id.desktop metainfo/$fp_id.metainfo.xml icons; do
  mkdir -p "$fp/export/share/$(dirname "$f")"
  cp -r "$fp/files/share/$f" "$fp/export/share/$(dirname "$f")/"
done
flatpak build-export --disable-sandbox --arch=x86_64 "$work/fp-repo" "$fp" "$fp_branch"
# The runtime repo lets `flatpak install ./x.flatpak` fetch the runtime from Flathub.
flatpak build-bundle --arch=x86_64 \
  --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$work/fp-repo" "$out_dir/locate64-gui-$tag-x86_64.flatpak" "$fp_id" "$fp_branch"
ls -l "$out_dir"
