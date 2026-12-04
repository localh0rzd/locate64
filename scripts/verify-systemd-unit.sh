#!/usr/bin/env bash
# Checks the systemd units with `systemd-analyze verify`:
#  - examples/systemd/locate64-server.service, the hand-written example;
#  - the unit that `locate64 service install --dry-run` renders (also with
#    --group), taken from the built binary.
# The example's ExecStart points at /usr/local/bin/locate64, which need not exist
# here, so that check runs on a copy that points at a stub executable instead;
# nothing else is changed. The rendered unit's ExecStart is a copy of the
# binary in a scratch directory.
#
#   scripts/verify-systemd-unit.sh [path/to/locate64]   (default target/debug/locate64)
set -euo pipefail

cd "$(dirname "$0")/.."
bin="${1:-target/debug/locate64}"
[ -x "$bin" ] || { echo "no locate64 binary at $bin (cargo build -p locate64-cli)" >&2; exit 1; }
bin="$(realpath "$bin")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# verify exits 0 for a unit with unknown or malformed settings and only prints
# a warning, so any output counts as a failure.
verify() {
  local out status=0
  out="$(systemd-analyze verify "$1" 2>&1)" || status=$?
  if [ -n "$out" ] || [ "$status" -ne 0 ]; then
    printf '%s\n' "$out" >&2
    return 1
  fi
  echo "systemd-analyze verify: ok ($2)"
}

printf '#!/bin/sh\nexit 0\n' > "$work/locate64"
chmod +x "$work/locate64"
unit=examples/systemd/locate64-server.service
grep -q '^ExecStart=/usr/local/bin/locate64 ' "$unit" \
  || { echo "ExecStart of $unit changed; update this script" >&2; exit 1; }
sed "s|^ExecStart=/usr/local/bin/locate64 |ExecStart=$work/locate64 |" "$unit" \
  > "$work/locate64-server.service"
verify "$work/locate64-server.service" "$unit"

# The rendered unit: --dry-run prints "# <path>" then the file's text, for the
# unit and then the starter seed file. The unit is what lies between those two
# headers (with --root, so both headers start with $work).
mkdir "$work/render" "$work/rendered"
cp "$bin" "$work/render/locate64"
for flags in "" "--group root"; do
  # shellcheck disable=SC2086
  "$work/render/locate64" service --root "$work/render" install --dry-run $flags \
    > "$work/dry-run.txt"
  unit_header="# $work/render/etc/systemd/system/locate64-server.service"
  seed_header="# $work/render/etc/locate64/seed.toml"
  awk -v u="$unit_header" -v s="$seed_header" \
    '$0 == u { on = 1; next } $0 == s { on = 0 } on' \
    "$work/dry-run.txt" > "$work/rendered/locate64-server.service"
  grep -q '^ExecStart=' "$work/rendered/locate64-server.service" \
    || { echo "no unit found in the dry-run output" >&2; cat "$work/dry-run.txt" >&2; exit 1; }
  verify "$work/rendered/locate64-server.service" "service install --dry-run $flags"
done
