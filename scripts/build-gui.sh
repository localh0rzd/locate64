#!/bin/sh
# Release build of the desktop app, `locate64-gui`. Arguments are passed to
# cargo, and CARGO_TARGET_DIR is honoured as usual. The app runs Updates with
# the `locate64` binary next to it (see build-server.sh).
set -eu
cd "$(dirname "$0")/.."

cargo build --release --locked -p locate64-gui "$@"
