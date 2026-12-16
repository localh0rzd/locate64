#!/usr/bin/env bash
# Builds the per-user Windows installer with NSIS (makensis), on Linux or in Git Bash.
#   scripts/build-windows-installer.sh BIN_DIR VERSION OUT_DIR
# BIN_DIR holds locate64-gui.exe and locate64.exe. Prints the installer's path.
# makensis: `apt install nsis` on Linux/Debian, `choco install nsis` on Windows.
set -euo pipefail
bin_dir="${1:?BIN_DIR}"; version="${2:?VERSION}"; out_dir="${3:?OUT_DIR}"
here="$(cd "$(dirname "$0")/.." && pwd)"

makensis="$(command -v makensis || command -v makensis.exe || true)"
if [ -z "$makensis" ]; then
  for dir in "/c/Program Files (x86)/NSIS" "/c/Program Files/NSIS"; do
    [ -x "$dir/makensis.exe" ] && makensis="$dir/makensis.exe" && break
  done
fi
[ -n "$makensis" ] || { echo "makensis not found: install NSIS (apt install nsis, or choco install nsis)" >&2; exit 1; }

mkdir -p "$out_dir"
# makensis.exe on Windows needs Windows paths (cygpath -aw); elsewhere absolute ones do.
abs() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -aw "$1"; else realpath "$1"; fi
}
MSYS2_ARG_CONV_EXCL='*' "$makensis" -V2 \
  "-DAppVersion=$version" "-DBinDir=$(abs "$bin_dir")" "-DOutputDir=$(abs "$out_dir")" \
  "$(abs "$here/packaging/windows/locate64.nsi")" >&2
ls "$out_dir"/locate64-gui-"$version"-x86_64-setup.exe
