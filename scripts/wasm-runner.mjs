#!/usr/bin/env -S node --no-warnings
// Cargo runner for wasm32-wasip1: runs a test or bench binary under Node's
// built-in WASI (no wasmtime needed). Usage: wasm-runner.mjs <file.wasm> [args...]
// The current directory (or $LOCATE64_WASM_PREOPEN) is preopened as "/" so a
// binary can read input files, e.g. an Index written natively: with
// LOCATE64_WASM_PREOPEN=/tmp/x, the guest reads "/index.l64" from /tmp/x.
// This is NOT a sandbox: the guest gets read and write access to that whole
// directory, so run only code you trust.
import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";

const [wasmPath, ...args] = process.argv.slice(2);
const wasi = new WASI({
  version: "preview1",
  args: [wasmPath, ...args],
  env: process.env,
  preopens: { "/": process.env.LOCATE64_WASM_PREOPEN ?? process.cwd() },
  returnOnExit: true,
});
const module = await WebAssembly.compile(readFileSync(wasmPath));
const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
process.exitCode = wasi.start(instance);
