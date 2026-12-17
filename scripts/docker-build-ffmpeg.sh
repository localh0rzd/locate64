#!/usr/bin/env bash
# Build the -ffmpeg locate64 image (the Dockerfile's `ffmpeg` target, which adds
# ffmpeg for video thumbnails) as locate64:ffmpeg.
#
#   scripts/docker-build-ffmpeg.sh [extra docker buildx build arguments...]
#
# Any extra arguments are passed to `docker buildx build`, for example
# `--platform linux/amd64,linux/arm64` or `--no-cache`.
set -euo pipefail

cd "$(dirname "$0")/.."
exec docker buildx build --target ffmpeg -t locate64:ffmpeg "$@" .
