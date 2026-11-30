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

## The app (Svelte + Vite + TypeScript)

Needs Node 22+ (developed on 26), the Rust `wasm32-unknown-unknown` target and
the `wasm-bindgen` CLI (see below).

```sh
cd web
npm ci
npm run build   # scripts/build-wasm.sh, then vite build -> web/dist
npm test        # vitest (jsdom); tests/render.test.ts runs the real model, so it needs `npm run wasm` once
npm run check   # svelte-check
npm run dev     # Vite dev server; run `npm run wasm` first. API calls go to the dev origin, so proxy /api yourself or use the built bundle
```

Layout: `src/lib/host.ts` executes the model's commands (timers, Server search
with NDJSON and AbortController, SSE, clipboard, downloads, `locate64://`
links, localStorage for view settings, History and local Saved searches);
`src/lib/search.ts` and `ndjson.ts` are the Server search; `platform.ts`
builds `Platform`; `messages.ts` is the text table for the model's message ids
(there are no shared Fluent catalogs yet); `src/components/` only render the
`ViewState` and forward input as events. Nothing in Svelte sorts, derives
chips or decides what is enabled.

Keys: one window-level handler (`Search.svelte`) sends every key press to the model, wherever the page's focus is, except those of a text field of its own (the chip value, the sign-in fields, the language select) and Enter/Space on a button (`Host.pressKey`, mirroring native's
`Keyboard::route`: the History highlight and Tab on a suggestion live in the
host, as they do natively), and the page stops the browser's own handling only
when `claims_key` says the model took the key. After every view the page moves its focus to the region `view.focus` names
(Query, results list, sidebar) unless it is already there or in a text field of
its own.

`LOCATE64_REQUIRE_WEB_DIST=1 cargo test -p locate64-server --test integration
web_app` fails instead of skipping when `web/dist` is not built.

The phone layout is a `Platform.phone` input (`(max-width: 640px)`), and
`PhoneLayoutChanged(bool)` when the screen crosses it. The model then shows at
most one sheet (`ViewState.sheet`: Sources or Preview), focuses it, offers no
Details view (`view_modes`) and stores nothing for it; the page only draws that.

Every API call is resolved against `document.baseURI` (the `<base href>` the
Server fills in). `vite.config.ts` builds with `base: "./"`, no modulepreload
polyfill and no inlined assets, so `dist/index.html` has no inline script or
style. Dynamic sizes use `style:` directives (CSSOM), never `style=` markup.

## The model in the browser (`locate64-wasm`)

All search-window behaviour is the Rust model in `locate64-core`; the browser
runs it through `crates/locate64-wasm`. `scripts/build-wasm.sh` builds it into
`web/src/lib/wasm/` (gitignored): `locate64_wasm.js` (an ES module, no inline
script or eval; the CSP needs only `'wasm-unsafe-eval'`) and
`locate64_wasm_bg.wasm`. It needs the `wasm32-unknown-unknown` target and the
`wasm-bindgen` CLI at the version in `Cargo.lock`
(`cargo install wasm-bindgen-cli --version 0.2.130 --locked`).

```js
import init, { SearchWindowModel } from "./lib/wasm/locate64_wasm.js";
await init(); // fetches locate64_wasm_bg.wasm next to the module

const model = new SearchWindowModel(
  JSON.stringify([{ id: "media", server: "srv", display_name: "Media" }]),
  JSON.stringify({ web: true, server_name: "Home", time_zone: "Europe/Berlin" }),
);
const commands = JSON.parse(model.dispatch(JSON.stringify({ QueryChanged: "report" })));
const view = JSON.parse(model.view());
```

- `new SearchWindowModel(sourcesJson, platformJson)`. Sources: an array of
  `{ id, server, display_name? }` (Server Databases only: local Databases are
  native-only, so a Source without `server` is rejected on the web, whatever `local_search` is; on the web
  `local_search` only unlocks Synced indexes of Server Databases). Platform:
  `Platform` from core as an object, every field optional (`macos`, `web`,
  `local_search`, `content_permission`, `metered_connection`, `server_name`,
  `language` as `"en"`/`"de"`, the catalog code, `can_copy_files`, `can_drag_out`, `time_zone`).
  The web host passes `web: true`, leaves `local_search` off (search-window/20
  turns it on) and sets `time_zone` from
  `Intl.DateTimeFormat().resolvedOptions().timeZone`.
- `model.dispatch(eventJson) -> commandsJson`: sends one
  `SearchWindowEvent` and returns the `SearchWindowCommand`s it caused, a JSON
  array the host executes (and answers with further events).
- `model.view() -> viewJson`: the current `ViewState`.
- `model.claims_key(keyPressedEventJson) -> bool`: whether the model acts on
  that key now (ask before `dispatch`). The host calls `preventDefault` only
  for those keys; paste, copy and select-all in the Query field are not
  claimed, Ctrl+L and typing while the results have focus are.
- `view()` adds to core's `ViewState`: each row's `display` (`size`, `ext`,
  `type`, `flags`, the texts native shows), `preview_target.display`,
  `elapsed_text` and `thumbnail_bucket` (128, 256 or 512: what the Server's
  thumbnail endpoint accepts for the Thumbnails size).
- `dispatch`, `view` and `claims_key` throw an `Error` on malformed JSON or an unknown event; the model
  is left unchanged.

`ViewSettings`, `Order`, `ViewMode`, `Column` and a Saved search's `view_settings`
use the shape of core's `search_window/wire.rs` (what the GUI sends the
Server): views and columns are lowercase strings. A `SavedSearch` is that
body (`name`, `query`, `view_settings`) plus `store` and `id`. Times
(`now` of `UpdateFinished` and `ProgressReport`, `UpdateProgress.started`) are
Unix seconds; the host supplies `now` itself (the model reads no clock).
`path_ranges` and Hit match ranges are `[start, end]` pairs.

Other JSON shapes follow serde's defaults on the core types, with Rust field names
(`snake_case`): a unit variant is a string (`"EnterPressed"`), a variant with
fields is `{ "Name": { ...fields } }` (`{ "SourceToggled": { "source": "home",
"checked": false } }`), a newtype variant wraps its value (`{ "QueryChanged":
"abc" }`, `{ "ColumnClicked": "size" }`). A `SourceId` is its string; a Hit is
the Server API's hit object (what `ServerPageReceived.hits` takes, and what
`ViewState.rows[].hit` returns). Sort order is `"ranked"` or
`{ "key": "size", "direction": "asc" }`. A `Message` is `{ id, args }` with `args` an
object (`{ "count": 3 }`) for the host's Fluent catalog. `RunLocalSearch`
leaves out its parsed `Query` (local Databases are native-only, so a web host never receives one). Timers are commands (`ScheduleDebounce`, `ScheduleServerPause`,
`ScheduleHistoryPause`) the host answers after `delay_ms` with the matching
event; the model never reads a clock.
