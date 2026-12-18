#!/usr/bin/env bash
# Starts the AppImage on a virtual display and checks that it stays up, that it
# carries the locate64 CLI beside the GUI, and that it registers itself (not
# its temporary mount) as the locate64:// handler. State lives in a scratch dir.
#   scripts/smoke-appimage.sh path/to/locate64-gui-X-x86_64.AppImage
set -euo pipefail
image="$(realpath "${1:?AppImage}")"
scratch="$(mktemp -d)"; trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch"/{home,data,config,cache,run}
chmod 700 "$scratch/run"
export HOME="$scratch/home" XDG_DATA_HOME="$scratch/data" XDG_CONFIG_HOME="$scratch/config" \
  XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run" \
  APPIMAGE_EXTRACT_AND_RUN=1
unset XDG_CURRENT_DESKTOP

# 1. The binary starts and reports its version.
timeout 60 "$image" --version | tee "$scratch/version"
grep -q '^locate64-gui ' "$scratch/version"

# 2. The window opens on a virtual display and stays up (timeout 124: still running).
set +e
timeout 8 xvfb-run -a "$image"
code=$?
set -e
[ "$code" -eq 124 ] || { echo "the GUI exited early with $code" >&2; exit 1; }
echo "ok: the GUI stayed up for 8 s on a virtual display"

# 2b. It wrote the desktop entry its windows take their name and icon from.
named="$XDG_DATA_HOME/applications/locate64-gui.desktop"
grep -qx 'Name=locate64' "$named"
[ -s "$(sed -n 's/^Icon=//p' "$named")" ] || { echo "the entry's icon is missing" >&2; exit 1; }
echo "ok: the desktop entry names the app and its icon"

# 3. Protocol registration names the AppImage file, not the mount inside it.
timeout 60 "$image" --register-protocol
entry="$XDG_DATA_HOME/applications/locate64-gui-url.desktop"
grep -F "Exec=\"$image\" %u" "$entry" || { echo "wrong Exec line:" >&2; cat "$entry" >&2; exit 1; }
timeout 60 "$image" --unregister-protocol
[ ! -e "$entry" ] || { echo "the entry was not removed" >&2; exit 1; }
echo "ok: appimage smoke test passed"
