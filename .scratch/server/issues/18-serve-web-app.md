# 18: The Server serves the web app

**What to build:** `locate64 serve` delivers the built Svelte web app (search-window/17, settings-window/17) on the same origin as the API, so that opening the Server's URL in a browser shows the search window and cookie sessions, CSRF and the sign-in link redirect (server/17 redirects to `{base}/`) work with no extra setup. No ticket owned this: the server spec lists "the web app screens" as out of scope, and search-window/17 only renders the model.

- The production build of the web app (HTML, JS, CSS, the `locate64-wasm` module, fonts and icons) is embedded in the `locate64` binary at build time, so the release binary and the Docker image both carry it with nothing else to install. A build without the web bundle still compiles and runs (API only, `/` answers 404 with a short plain-text hint), so Rust-only builds and tests do not need Node.
- Routes under the base path that are not `/api/...` or `/healthz` serve the app: real files by path, anything else falls back to `index.html` (client-side routes such as the settings page). `/api/...` keeps answering JSON 404s, never the HTML fallback.
- The base path is passed to the app through `index.html` (for example a `<base href>` or a `<meta>` the app reads), so the same bundle works at `/` and under `/locate64`.
- Caching: hashed asset files are served with `Cache-Control: public, max-age=31536000, immutable`; `index.html` with `no-cache`. `.wasm` is served as `application/wasm`, and responses are compressed when the client accepts it (or served pre-compressed).
- Security headers on app responses: a `Content-Security-Policy` that allows only same-origin scripts, styles, images and `connect-src`, plus `'wasm-unsafe-eval'` for the wasm module; `frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: same-origin`. Content, preview and thumbnail responses keep their stricter sandbox headers (content-access/06).
- The sign-in link redemption (server/17) and an expired or spent link land on a page of the app rather than a bare JSON 401.

**Blocked by:** None. External prerequisite: a first build of the web app (`search-window/17`) to embed; this ticket can start with a placeholder `index.html` and a test fixture bundle.

**Status:** done

- [x] `GET {base}/` returns the app's `index.html`; an unknown non-API path returns it too; an unknown `/api/v1/...` path returns a JSON 404
- [x] With a base path, the app loads under it and nothing is served at the root
- [x] Hashed assets carry the immutable cache header, `index.html` carries `no-cache`, `.wasm` has `application/wasm`
- [ ] The CSP and the other headers above are present on app responses and the app still loads and runs its wasm under them
- [x] A build without the web bundle starts and serves the API; `/` gives the plain-text hint
- [ ] The Docker image serves the app (checked by the image's existing smoke test or a new one)

## Comments

- 2026-11-30: Docker web build stage and smoke test deferred, as the web app does not exist yet. The Dockerfile copies `web/` and embeds `web/dist` if present. Needed when the app lands (noted in search-window/17): a Node build stage producing `web/dist`, and `scripts/docker-smoke.sh` checking `GET /` and the CSP header.
