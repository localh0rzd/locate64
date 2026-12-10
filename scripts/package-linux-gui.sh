#!/usr/bin/env bash
# Packages the Linux x86-64 GUI: a tarball with a .desktop file, and an AppImage.
#   scripts/package-linux-gui.sh BIN_DIR TAG OUT_DIR
# BIN_DIR holds the locate64-gui and locate64 binaries (the GUI runs Updates
# with the CLI found next to it, so both ship in every package).
# Writes locate64-gui-TAG-x86_64-linux.tar.gz and locate64-gui-TAG-x86_64.AppImage.
# Needs APPIMAGETOOL (path of appimagetool) and APPIMAGE_RUNTIME (path of the
# pinned type2 runtime-x86_64 file, so nothing is downloaded while packaging).
set -euo pipefail
bin_dir="$(cd "${1:?BIN_DIR}" && pwd)"; tag="${2:?TAG}"; out_dir="${3:?OUT_DIR}"
here="$(cd "$(dirname "$0")/.." && pwd)"
pk="$here/packaging/linux"
mkdir -p "$out_dir"; out_dir="$(cd "$out_dir" && pwd)"
for f in locate64-gui locate64; do
  [ -x "$bin_dir/$f" ] || { echo "$bin_dir/$f is missing" >&2; exit 1; }
done
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT

# The generated PNG sizes of the app icon, into <share dir>/icons/hicolor/<n>x<n>/apps.
install_hicolor_pngs() {
  local s
  for s in 16 32 48 64 128 256; do
    install -Dm644 "$pk/../icons/locate64-$s.png" "$1/icons/hicolor/${s}x${s}/apps/locate64.png"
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
ls -l "$out_dir"
