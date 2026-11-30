# Web app bundle

The Svelte web app (search-window/17) is built into `web/dist/` (Vite's `dist`
output: `index.html`, `assets/` with hashed files, the `locate64-wasm` module).
`crates/locate64-server/build.rs` embeds that directory in the `locate64`
binary when it holds an `index.html`; `LOCATE64_WEB_DIST=<dir>` picks another
directory (absolute, or relative to the repo root). With no bundle the binary
still builds and runs, API only.

Contract with the Server:

- `index.html` contains `%LOCATE64_BASE_HREF%` (for example
  `<base href="%LOCATE64_BASE_HREF%">`); the Server replaces it with the base
  path and a trailing slash (`/` or `/locate64/`). All asset URLs are relative.
- Files under `assets/` are served immutable (give them content hashes);
  everything else is `no-cache`; a missing file under `assets/` is a 404.
- Unknown paths outside `/api` serve `index.html` (client-side routes).
  `/sign-in-link-invalid` is where an expired or spent sign-in link lands.
- The CSP allows same-origin scripts, styles, images, fonts and `connect-src`
  plus `'wasm-unsafe-eval'`; no inline scripts or styles.

While `web/dist` is missing, `build.rs` watches all of `web/` (node_modules
included), so edits there rerun the build script (the crate is rebuilt only if
the embedded list changed).

After first creating `web/dist`, touch `crates/locate64-server/build.rs` if
cargo does not pick it up.
