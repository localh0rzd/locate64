#!/usr/bin/env bash
# Installs the .flatpak into a private Flatpak installation (FLATPAK_USER_DIR in a
# scratch dir, so the user's own installation is never touched) and checks that it
# runs, carries the locate64 CLI, has exactly the permissions it should and exports
# the locate64:// handler. The runtime (org.freedesktop.Platform//26.08) must already
# be installed system-wide or in the installation used. A caller-supplied
# FLATPAK_USER_DIR is used instead of the scratch one: the app is installed into it
# and uninstalled afterwards (the directory itself is left).
#   scripts/smoke-flatpak.sh path/to/locate64-gui-X-x86_64.flatpak
set -euo pipefail
bundle="$(realpath "${1:?flatpak bundle}")"
id=io.github.localh0rzd.locate64
scratch="$(mktemp -d)"
export FLATPAK_USER_DIR="${FLATPAK_USER_DIR:-$scratch/flatpak}"
cleanup() {
  flatpak --user uninstall -y --noninteractive "$id" >/dev/null 2>&1 || true
  rm -rf "$scratch"
}
trap cleanup EXIT

flatpak --user install -y --noninteractive --bundle "$bundle"

# 1. The GUI starts and reports its version; the CLI sits beside it.
flatpak run "$id" --version | tee "$scratch/version"
grep -q '^locate64-gui ' "$scratch/version"
flatpak run --command=locate64 "$id" --version | tee "$scratch/cli"
grep -q '^locate64 [^ ]* (commit ' "$scratch/cli"

# 2. Exactly the intended permissions.
meta="$FLATPAK_USER_DIR/app/$id/x86_64/stable/active/metadata"
want="$scratch/want"; got="$scratch/got"
cat > "$want" <<'WANT'
devices=dri;
filesystems=host;
shared=network;ipc;
sockets=wayland;fallback-x11;
WANT
sed -n '/^\[Context\]$/,/^\[/p' "$meta" | grep -E '^[a-z-]+=' | sort > "$got"
sort -o "$want" "$want"
diff -u "$want" "$got" || { echo "unexpected permissions in $meta" >&2; exit 1; }
sed -n '/^\[Application\]$/,/^\[/p' "$meta" | grep -qx 'command=locate64-gui'

# 3. The exported desktop file handles locate64:// links.
desktop="$FLATPAK_USER_DIR/exports/share/applications/$id.desktop"
grep -qx 'MimeType=x-scheme-handler/locate64;' "$desktop" \
  || { echo "no locate64:// handler in $desktop" >&2; cat "$desktop" >&2; exit 1; }
echo "ok: flatpak smoke test passed"
