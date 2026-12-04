#!/usr/bin/env bash
# Builds the per-user Windows installer with Inno Setup.
#   scripts/build-windows-installer.sh BIN_DIR VERSION OUT_DIR
# BIN_DIR holds locate64-gui.exe and locate64.exe. Prints the installer's path.
set -euo pipefail
bin_dir="${1:?BIN_DIR}"; version="${2:?VERSION}"; out_dir="${3:?OUT_DIR}"
here="$(cd "$(dirname "$0")/.." && pwd)"

iscc="$(command -v iscc || command -v ISCC || true)"
if [ -z "$iscc" ]; then
  for dir in "${LOCALAPPDATA:-}/Programs/Inno Setup 6" "${ProgramFiles:-}/Inno Setup 6" "/c/Program Files (x86)/Inno Setup 6"; do
    [ -x "$dir/ISCC.exe" ] && iscc="$dir/ISCC.exe" && break
  done
fi
[ -n "$iscc" ] || { echo "Inno Setup (ISCC.exe) not found: install it (choco install innosetup)" >&2; exit 1; }

mkdir -p "$out_dir"
# Inno Setup wants absolute Windows paths (cygpath -aw: it resolves relative ones
# against the script's directory otherwise).
win() { cygpath -aw "$1"; }
MSYS2_ARG_CONV_EXCL='*' "$iscc" /Qp \
  "/DAppVersion=$version" "/DBinDir=$(win "$bin_dir")" "/DOutputDir=$(win "$out_dir")" \
  "$(win "$here/packaging/windows/locate64.iss")"
ls "$out_dir"/locate64-gui-"$version"-x86_64-setup.exe
