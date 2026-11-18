# One Rust core, compiled natively and to WASM

The CLI, GUI, Server and the web app's Local search all need the same Index format, query engine, Transforms and chunk sync. We write that once as a Rust crate. It compiles to small native binaries and to wasm32, so the browser runs the exact same search code on a Synced index.

## Considered Options

- **Go**: easy cross-compilation, but large WASM output and weak native GUI options.
- **C++/Qt**: mature GUI, but the web path would need a second implementation of the core.
- **Zig/C**: lean, but too much would have to be built from scratch.
