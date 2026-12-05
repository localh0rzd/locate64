#!/bin/sh
# Builds the web client into web/dist (locate64-wasm, then the Svelte app).
# Build it before build-server.sh, which embeds it in the binary.
#
# Needs Node, npm and what scripts/build-wasm.sh needs; set WASM_BINDGEN to use
# a wasm-bindgen CLI that is not on PATH.
set -eu
cd "$(dirname "$0")/../web"

# `npm ci` rewrites all of node_modules, so run it only when the lock file is
# newer than the last install.
if [ ! -f node_modules/.package-lock.json ] ||
    [ -n "$(find package-lock.json -newer node_modules/.package-lock.json)" ]; then
    npm ci
fi
npm run build
echo "Web client: $(pwd)/dist"
