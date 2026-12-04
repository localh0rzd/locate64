#!/usr/bin/env bash
# Authenticode-signs the given files when a certificate is configured
# (SIGN_PFX_BASE64: the .pfx, base64; SIGN_PFX_PASSWORD), otherwise skips with a
# warning (packaging-deployment/13: no certificates yet). Exits 0 when skipped.
#   scripts/sign-windows.sh FILE...
set -euo pipefail
if [ -z "${SIGN_PFX_BASE64:-}" ]; then
  echo "::warning::no signing certificate configured (SIGN_PFX_BASE64): $* left unsigned"
  exit 0
fi
signtool="$(ls /c/Program\ Files\ \(x86\)/Windows\ Kits/10/bin/*/x64/signtool.exe 2>/dev/null | sort | tail -n 1)"
[ -n "$signtool" ] || { echo "signtool.exe not found" >&2; exit 1; }
pfx="$(mktemp)"; trap 'rm -f "$pfx"' EXIT
printf '%s' "$SIGN_PFX_BASE64" | base64 -d > "$pfx"
for f in "$@"; do
  MSYS2_ARG_CONV_EXCL='*' "$signtool" sign /fd SHA256 /f "$(cygpath -w "$pfx")" /p "${SIGN_PFX_PASSWORD:-}" \
    /tr http://timestamp.digicert.com /td SHA256 "$(cygpath -w "$f")"
done
