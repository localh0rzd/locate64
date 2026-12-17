#!/usr/bin/env bash
# Builds locate64 in a container, so the machine needs only Docker (or Podman
# with buildx-compatible `docker`), no Rust, Node or C compiler. Writes, for
# x86_64 Linux, the static musl `locate64` (CLI and Server, web app embedded)
# and the glibc `locate64-gui` to the output folder, plus the Linux GUI packages
# `locate64-gui-<version>-x86_64-linux.tar.gz`, `locate64-gui-<version>-x86_64.AppImage`
# and `locate64-gui-<version>-x86_64.flatpak` (version 0.0.0-<commit>, or
# $LOCATE64_VERSION if set); with --windows, the x86_64
# Windows `locate64.exe`, `locate64-gui.exe` and the unsigned installer
# `locate64-gui-<version>-x86_64-setup.exe` instead.
#
#   scripts/build-in-container.sh [--test] [--windows] [--out DIR]
#
#   --test     run the test suites first (the `test` target); export nothing
#              if one fails
#   --windows  export the x86_64 Windows `locate64.exe`, `locate64-gui.exe`
#              and the unsigned installer (cross-built with cargo-xwin, the
#              installer with makensis; version 0.0.0-<commit>, or
#              $LOCATE64_VERSION if set) INSTEAD of the Linux files; run the
#              script twice to get both into one folder. The build downloads
#              the Microsoft CRT and Windows SDK under Microsoft's licence
#              terms (see the Dockerfile and README). --test still runs only
#              the Linux tests.
#   --out DIR  output folder (default: dist/container/ at the repo root)
#
# The commit shown by `locate64 --version` is `git rev-parse --short HEAD`, with
# `-dirty` appended when the working tree has uncommitted changes.
set -euo pipefail

caller="$(pwd)"
cd "$(dirname "$0")/.."
root="$(pwd)"
out="$root/dist/container"
run_tests=0
target=artifacts
while [ $# -gt 0 ]; do
  case "$1" in
    --test) run_tests=1 ;;
    --windows) target=artifacts-windows ;;
    --out)
      [ $# -ge 2 ] || { echo "build-in-container: --out needs a folder" >&2; exit 2; }
      case "$2" in /*) out="$2" ;; *) out="$caller/$2" ;; esac; shift ;;
    -h|--help) sed -n '2,27p' "$0"; exit 0 ;;
    *) echo "build-in-container: unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

commit="unknown"
if git rev-parse --git-dir >/dev/null 2>&1; then
  commit="$(git rev-parse --short HEAD)"
  if [ -n "$(git status --porcelain)" ]; then
    commit="$commit-dirty"
  fi
fi
echo "build-in-container: commit $commit"

common=(--platform linux/amd64 --build-arg "LOCATE64_COMMIT=$commit")
[ -z "${LOCATE64_VERSION:-}" ] || common+=(--build-arg "LOCATE64_VERSION=$LOCATE64_VERSION")

if [ "$run_tests" = 1 ]; then
  docker buildx build "${common[@]}" --target test "$root"
fi
mkdir -p "$out"
docker buildx build "${common[@]}" --target "$target" --output "type=local,dest=$out" "$root"
echo "build-in-container: wrote $out"
