#!/bin/sh
# Release build of the `locate64` binary (CLI and Server). Arguments are passed
# to cargo, and CARGO_TARGET_DIR is honoured as usual.
#
# The Server embeds web/dist (or LOCATE64_WEB_DIST) as it is at build time: run
# scripts/build-web.sh first, otherwise the Server answers the API only.
set -eu
cd "$(dirname "$0")/.."

if [ ! -f "${LOCATE64_WEB_DIST:-web/dist}/index.html" ]; then
    echo "build-server: no web client built; the Server will answer the API only" >&2
fi
cargo build --release --locked -p locate64-cli "$@"
