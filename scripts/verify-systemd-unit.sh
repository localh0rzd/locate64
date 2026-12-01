#!/usr/bin/env bash
# Checks examples/systemd/locate64-server.service with `systemd-analyze verify`.
# The unit's ExecStart points at /usr/local/bin/locate64, which need not exist
# here, so the check runs on a copy that points at a stub executable instead;
# nothing else is changed.
#
#   scripts/verify-systemd-unit.sh
set -euo pipefail

cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

printf '#!/bin/sh\nexit 0\n' > "$work/locate64"
chmod +x "$work/locate64"
unit=examples/systemd/locate64-server.service
grep -q '^ExecStart=/usr/local/bin/locate64 ' "$unit" \
  || { echo "ExecStart of $unit changed; update this script" >&2; exit 1; }
sed "s|^ExecStart=/usr/local/bin/locate64 |ExecStart=$work/locate64 |" "$unit" \
  > "$work/locate64-server.service"
# verify exits 0 for a unit with unknown or malformed settings and only prints
# a warning, so any output counts as a failure.
out="$(systemd-analyze verify "$work/locate64-server.service" 2>&1)" || status=$?
if [ -n "$out" ] || [ "${status:-0}" -ne 0 ]; then
  printf '%s\n' "$out" >&2
  exit 1
fi
echo "systemd-analyze verify: ok"
