#!/usr/bin/env bash
# Build the plain locate64 image (no ffmpeg) from ./Dockerfile as locate64:latest.
#
#   scripts/docker-build.sh [extra docker buildx build arguments...]
#
# Any extra arguments are passed to `docker buildx build`, for example
# `--platform linux/amd64,linux/arm64` or `--no-cache`.
set -euo pipefail

cd "$(dirname "$0")/.."
exec docker buildx build -t locate64:latest "$@" .
