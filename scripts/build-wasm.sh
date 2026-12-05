#!/bin/sh
# Builds locate64-wasm for the browser into web/src/lib/wasm/ (gitignored):
# cargo build for wasm32-unknown-unknown, then `wasm-bindgen --target web`.
#
# The generated JS is an ES module that loads the .wasm with fetch and
# WebAssembly.instantiateStreaming; it has no inline scripts or eval, so it
# fits the Server's CSP (`'wasm-unsafe-eval'` only).
#
# Needs the wasm32-unknown-unknown target (`rustup target add ...`) and the
# wasm-bindgen CLI at exactly the version in Cargo.lock:
#   cargo install wasm-bindgen-cli --version 0.2.130 --locked
# A CLI that is neither on PATH nor in Cargo's bin needs WASM_BINDGEN. Cargo honours
# CARGO_TARGET_DIR / CARGO_BUILD_BUILD_DIR as usual.
set -eu
cd "$(dirname "$0")/.."

wanted=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"$/\1/p;q}' Cargo.lock)
cli=${WASM_BINDGEN:-wasm-bindgen}
# `cargo install` puts it here, which is not on every PATH.
cargo_cli=${CARGO_HOME:-$HOME/.cargo}/bin/wasm-bindgen
if [ -z "${WASM_BINDGEN:-}" ] && ! command -v "$cli" >/dev/null 2>&1 && [ -x "$cargo_cli" ]; then
    cli=$cargo_cli
fi
if ! command -v "$cli" >/dev/null 2>&1; then
    echo "build-wasm: wasm-bindgen CLI not found; run: cargo install wasm-bindgen-cli --version $wanted --locked" >&2
    exit 1
fi
have=$("$cli" --version | sed 's/^wasm-bindgen //')
if [ "$have" != "$wanted" ]; then
    echo "build-wasm: wasm-bindgen CLI is $have but Cargo.lock has $wanted; run: cargo install wasm-bindgen-cli --version $wanted --locked --force" >&2
    exit 1
fi

cargo build -p locate64-wasm --target wasm32-unknown-unknown --release

# Where cargo put the module: ask cargo, so CARGO_TARGET_DIR and
# target-dir config are respected.
metadata=$(cargo metadata --format-version 1 --no-deps)
if command -v jq >/dev/null 2>&1; then
    target_dir=$(printf '%s' "$metadata" | jq -r .target_directory)
elif command -v python3 >/dev/null 2>&1; then
    target_dir=$(printf '%s' "$metadata" | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
else
    echo "build-wasm: needs jq or python3 to read cargo metadata" >&2
    exit 1
fi
out=web/src/lib/wasm
rm -rf "$out"
mkdir -p "$out"
"$cli" --target web --out-dir "$out" --out-name locate64_wasm \
    "$target_dir/wasm32-unknown-unknown/release/locate64_wasm.wasm"
ls -l "$out"
