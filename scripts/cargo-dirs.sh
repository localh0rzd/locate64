#!/bin/sh
# Splits the shared ticket build directory so that rebuilds don't wear the SSD.
#
# Dependency artifacts stay on disk in $BUILD (cargo's build-dir) and are
# reused across tickets and reboots. locate64's own packages, the incremental
# caches and the test scratch dir are symlinked into the RAM-backed /tmp, and
# the final binaries (cargo's target-dir) go there too, so the artifacts that
# change on every edit never reach the disk.
#
# Idempotent. Run it before building, and again after a reboot (which empties
# /tmp; cargo then fails on the dangling links until it is re-run). Prints the
# environment to build with.
set -eu
BUILD=${LOCATE64_BUILD_DIR:-$HOME/.cache/locate64-tickets/target}
RAM=${LOCATE64_RAM_DIR:-/tmp/locate64-cargo}

link() { # $1: a path relative to $BUILD that should live under $RAM
    dst="$RAM/build/$1"
    src="$BUILD/$1"
    mkdir -p "$dst" "$(dirname "$src")"
    if [ -L "$src" ]; then
        [ "$(readlink "$src")" = "$dst" ] && return
        rm "$src"
    elif [ -e "$src" ]; then
        rm -rf "$src"
    fi
    ln -s "$dst" "$src"
}

for profile in debug release wasm32-wasip1/debug wasm32-wasip1/release \
    wasm32-unknown-unknown/debug wasm32-unknown-unknown/release; do
    link "$profile/incremental"
    for crate in locate64-core locate64-cli locate64-server locate64-gui locate64-wasm; do
        link "$profile/build/$crate"
    done
done
link tmp
mkdir -p "$RAM/target"

echo "CARGO_BUILD_BUILD_DIR=$BUILD CARGO_TARGET_DIR=$RAM/target"
