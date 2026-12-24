# Web app

The Svelte app runs the shared Rust search and Settings models via WASM and is
embedded in the Server binary. See the [build instructions](../README.md#building-from-source).

## Development

Node 22.13+ (or 24+), the `wasm32-unknown-unknown` Rust target and the
`wasm-bindgen` CLI matching `Cargo.lock` are required (currently 0.2.130).

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
cd web
npm ci
npm run build   # WASM and Vite -> web/dist
npm run check   # Svelte and TypeScript
npm test        # Vitest; requires generated WASM
npm run dev     # Vite; proxy /api to the Server, or use the embedded bundle
```

`npm run wasm` rebuilds the WASM only. `npm run build:app` rebuilds Vite only.
`WASM_BINDGEN` overrides the executable path. The [environment reference](../docs/environment.md)
lists all build, test and runtime settings.

## Server bundle contract

- `crates/locate64-server/build.rs` embeds `web/dist` when it contains
  `index.html`. Set `LOCATE64_WEB_DIST` to override the directory. Without a
  bundle the Server serves the API only. Rebuild the Server after building
  the web app; touch `build.rs` if Cargo misses a newly created directory.
- `%LOCATE64_BASE_HREF%` is replaced with the Server's base path and trailing
  slash. Vite uses relative asset URLs and resolves API requests against
  `document.baseURI`. Assets are hashed and served immutable, other files
  `no-cache`; missing assets are 404. Non-API routes serve `index.html`.
- CSP allows same-origin resources and `'wasm-unsafe-eval'`. Vite disables
  inlining and the modulepreload polyfill. Dynamic sizes use CSSOM style
  directives. pdf.js's worker is bundled on the same origin.
- `server-info.setup_required` controls first-run setup; `/settings` and
  `/sign-in-link-invalid` are client-side routes.

## Client architecture

`src/lib/host.ts` executes search commands (timers, JSON/NDJSON search, SSE,
clipboard, downloads and persistence); `settings-host.ts` does the same for
Settings. Svelte components render `ViewState` and dispatch events. `platform.ts`
provides browser capabilities and time zone; `messages.ts` contains the message
catalog. The mobile breakpoint is 640px (one Sources or Preview sheet).

Keyboard handling is delegated to the model except input controls and standard
button activation. `claims_key` determines when browser defaults are suppressed.
The rendered focus follows the model's Query, results or sidebar region.

## Synced indexes in the browser

`src/lib/local/worker.ts` runs the WASM `SyncEngine` in a dedicated Worker,
using OPFS sync access handles. `probe.ts` detects availability; `client.ts`
and `controller.ts` expose typed requests and translate model commands.

Chunks and state are isolated per Server, User and Database under
`locate64-sync/<h(server)>/<h(user)>/<h(db)>/`. Chunks are verified before
committing `state.<seq>`; unreferenced Chunks are collected afterwards.
Web Locks serialize conflicting operations, and a BroadcastChannel coordinates
wipes and discards across tabs. Signing out clears that User's browser data.

## The WASM search model

```js
import init, { SearchWindowModel } from "./lib/wasm/locate64_wasm.js";
await init();
const model = new SearchWindowModel(
  JSON.stringify([{ id: "media", server: "srv", display_name: "Media" }]),
  JSON.stringify({ web: true, server_name: "Home", time_zone: "Europe/Berlin" }),
);
const commands = JSON.parse(model.dispatch(JSON.stringify({ QueryChanged: "report" })));
const view = JSON.parse(model.view());
```

- Constructor accepts Sources (`id`, `server`, optional `display_name`) and
  core's optional Platform fields (`macos`, `web`, `local_search`,
  `content_permission`, `metered_connection`, `server_name`, `language`,
  `can_copy_files`, `can_drag_out`, `time_zone`, `history_limit`). Web Sources
  require a Server. Use `local_search` for Synced indexes.
- `dispatch(eventJson)` returns commands; `view()` returns current state;
  `claims_key(keyPressedEventJson)` reports whether the model takes a key.
  Invalid JSON or events throw without changing the model.
- The host derives `time_zone` from the browser and `content_permission` from
  the Database list. When session checks refresh the list, send
  `ContentPermissionChanged` if needed. The Server still enforces each Hit's
  permission. Reboot the model after sign-in/out to refresh Sources.
- Row and Preview display fields and `elapsed_text` are preformatted by WASM;
  `thumbnail_bucket` is 128, 256 or 512.

Wire types live in core's `search_window/wire.rs`. Views and columns are
lowercase strings; times are Unix seconds; ranges are `[start,end]` pairs.
The model uses serde's tagged variants, e.g. `"EnterPressed"` or
`{"QueryChanged":"abc"}`. `SourceId` is a string, a Hit follows the Server
API, sort is `"ranked"` or `{"key":"size","direction":"asc"}`, and messages
are `{id,args}` objects. Timers and the current time are supplied by the host.

## The settings model in the browser

```js
const model = new SettingsWindowModel(
  JSON.stringify({ web: true, remap_servers: ["https://h.example"], os_language: "de-AT" }),
);
const first = JSON.parse(model.drain_commands());
const commands = JSON.parse(model.dispatch(JSON.stringify({ ThemeChosen: "Dark" })));
const view = JSON.parse(model.view());
```

The constructor also accepts `admin_servers` and settings Platform fields.
`drain_commands()` retrieves initial commands once, then `dispatch` and `view`
follow the search-model contract. The `json` feature enables serde for
Settings types, including `Secret` (plain string in Admin requests) and
`Fingerprint` (`AA:BB:..`). Remap rules have `from` and `to`; listed API tokens
have `id`, `name`, `created`.

- `locate64:<base path>:preferences` stores theme (`System`, `Light`, `Dark`)
  and History limit (default 100, 0 to disable). The `language` key stores
  `en`/`de` or is absent to follow the browser. `StorePreferences` owns these.
- `remap:<Server URL>` stores Remap rules. Settings forwards changes to the
  search model. `StoreHistory` persists the whole History; `ClearHistory`
  removes it. `GET`/`DELETE api/v1/tokens[/{id}]` handles API tokens.
- Users manage appearance, History, local sync, Remap/Web links, API tokens
  and Saved searches in Settings. Admins also manage Databases and Users,
  Access rules, Guest access, Public URL, Tunnel status and Update history.
  Configuration-file-managed settings are read-only or labeled as such.

## Update control

Admin Database rows offer Update now and Stop. The shared model determines
when Stop needs confirmation. `POST`/`DELETE api/v1/admin/databases/{name}/update`
trigger or stop Updates with the CSRF header. SSE Update events feed search and
Settings; the shared `UpdateEnds` deduplicates completion notices.

**Show all…** in the Update history fetches
`GET api/v1/admin/databases/{name}/errors` and hands the bytes to the WASM
`ErrorListModel`. The dialog renders only the visible rows.

## Preview pane

`GET api/v1/databases/{db}/preview` provides descriptors for text (literal),
images, audio/video (HTTP range requests), archive listings, folders and PDFs.
Downloads append `download=1` to the content URL. `PdfViewer.svelte` renders
one page at a time with the bundled `pdfjs-dist` worker. Standard fonts, CMaps
and extra WASM decoders are omitted, so some PDFs have limited rendering.

## Tests

```sh
LOCATE64_REQUIRE_WEB_DIST=1 cargo test -p locate64-server --test integration web_app
LOCATE64_REQUIRE_BROWSER=1 LOCATE64_REQUIRE_WEB_DIST=1 cargo test -p locate64-server --test integration web_preview
```

Browser tests use `tests/browser/cdp.mjs` and real headless Chrome. Configure
`LOCATE64_CHROME` to select the browser; video checks require ffmpeg with
libvpx. Missing prerequisites skip tests unless `LOCATE64_REQUIRE_BROWSER`
is set. OPFS tests use the WASM module and fake storage; `local-sync.mjs`
exercises the real browser Worker against a Server.

### Checking the Preview by hand

From the repository root, use an isolated fixture directory:

```sh
S=$(mktemp -d /tmp/locate64-XXXXXX)
scripts/preview-fixtures.sh "$S/fixtures"
LOCATE64_DATA_DIR="$S/state" LOCATE64_RUNTIME_DIR="$S/run" \
  LOCATE64_TLS=off LOCATE64_BIND=127.0.0.1:18765 \
  LOCATE64_DATABASES=main LOCATE64_DATABASE_MAIN_ROOTS="$S/fixtures=/pub" \
  cargo run -p locate64-cli -- serve
```

Open <http://127.0.0.1:18765>, complete the Admin setup and run an Update from
Settings. Search the fixture names (e.g. `markup`, `photo`, `paper`, `tone`,
`clip`, `bundle`, `folder`, `binary`, `page`, `utf16`). To exercise restricted
previews, sign in as a User granted `metadata` only.
