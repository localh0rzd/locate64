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
- The CSP allows same-origin scripts, styles, images, media (the Preview pane's
  `<audio>` and `<video>`), fonts and `connect-src` plus `'wasm-unsafe-eval'`;
  no inline scripts or styles. Workers need no directive of their own: pdf.js's
  worker is a same-origin file under `assets/`, and `worker-src` falls back to
  `script-src 'self'`.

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

Pages: while the Admin has no password (`server-info.setup_required`) the
sign-in page is replaced by the setup page (`src/components/Setup.svelte`: the
one-time setup token and the new password, which signs in as the Admin; "Sign in
instead" leads to the sign-in page, which offers the way back). The search
window at the base, the settings page at `settings` below
it (a client route; the Server serves `index.html` for it). The User menu's
"API tokens" and "Saved searches" items open the settings page, at those
sections; its Back button and its Saved searches link return to the search
window. `src/lib/settings-host.ts` executes the settings model's commands
(see below), `src/components/Settings.svelte` renders its view.

Layout: `src/lib/host.ts` executes the model's commands (timers, Server search
with NDJSON and AbortController, SSE, clipboard, downloads, `locate64://`
links, localStorage for view settings, History and local Saved searches);
`src/lib/search.ts` and `ndjson.ts` are the Server search; `platform.ts`
builds `Platform`; `messages.ts` is the text table for the model's message ids
(there are no shared Fluent catalogs yet); `src/components/` only render the
`ViewState` and forward input as events. Nothing in Svelte sorts, derives
chips or decides what is enabled.

Keys: one window-level handler (`Search.svelte`) sends every key press to the model, wherever the page's focus is, except those of a text field of its own (the chip value, the sign-in fields, the language select) and Enter/Space on a button (`Host.pressKey`). The model owns what the keys mean: the History highlight (`view.history_highlight`), Tab on a suggestion, and a printable key the Query field did not get (the page's focus was elsewhere, reported as `KeyPressedOutsideQueryField`), which it types into the Query. The page stops the browser's own handling
only when `claims_key` says the model took the key. After every view the page moves its focus to the region `view.focus` names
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

## Synced indexes in the browser (export-sync/10)

`src/lib/local/` syncs a Server Database into the browser's origin-private
file system (OPFS) and searches it there.

- **Worker** (`worker.ts`): a dedicated Worker holds the wasm `SyncEngine`, the
  Chunk store over OPFS sync access handles, and the Synced indexes. It starts
  by probing that the browser hands out sync access handles (`probe.ts`), then
  loads the wasm; otherwise it tells the page it is `unavailable`. The page
  talks to it only through `client.ts` (`LocalClient`, typed requests,
  `protocol.ts`); `controller.ts` (`LocalSearch`) turns the model's sync and
  local-search commands into calls and the answers into model events.
- **Layout**: `locate64-sync/<h(server)>/<h(user)>/<h(database)>/chunks/<hash>`
  for Chunks and `.../state.<seq>` for the saved state (Chunk list, ETag, last
  synced), where `h` is a hash of the name. Chunks are written and verified
  first, then the state, then unreferenced Chunks are collected; a tab killed
  anywhere leaves the previous state with its Chunks or the new one with all of
  its.
- **Tabs**: Web Locks (shared per User, exclusive per Database, exclusive for a
  wipe) keep tabs from touching the same files; a BroadcastChannel
  (`locate64-sync`) tells other tabs of a wipe or a discard. Sign-out deletes
  the User's data (bounded: a stuck Worker is ended and the page deletes the
  files itself). Nothing is read from or put into the HTTP cache.
- **Tests**: `tests/local-*.test.ts` run the real wasm over a fake OPFS
  (`tests/local-support.ts`; needs `npm run wasm`). `tests/browser/local-sync.mjs`
  is a smoke test in a real headless Chrome against a running Server that
  serves the built app: it starts the built Worker, syncs, restores in a new
  Worker, discards and signs out. `crates/locate64-server/tests/web_preview.rs`
  starts it (needs `web/dist` and Chrome; `LOCATE64_REQUIRE_BROWSER=1` and
  `LOCATE64_REQUIRE_WEB_DIST=1` turn a skip into a failure).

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
  `Intl.DateTimeFormat().resolvedOptions().timeZone`, and `content_permission`
  from the Databases list it boots on: `GET api/v1/databases` carries a boolean
  `content` per listed Database (the caller holds the `content` Permission on
  something in it, after the deny rules; the Admin everywhere, the Guest by
  the Guest's own rules). The input is true when any listed Database says so
  (or the list has no `content` field), false otherwise. It is one flag per
  window, so a selection mixing Databases can still get the Server's 403.
  A sign-in or sign-out reboots the window and reads the list again. While the
  window is open, an Admin's rule change publishes no event, so the host
  re-reads the list when it checks the session (the page becomes visible
  again, or the event stream reopens), and sends
  `ContentPermissionChanged(bool)` when the flag differs; a failed read or a
  late answer changes nothing. A grant is therefore seen at the next focus or
  stream reopen, not at once; newly visible Databases still need a boot, and an open Preview does not follow a grant until another Hit is focused. Only Databases that are Sources of the window count, overlapping checks share one read, and a check during a read brings exactly one more.
- `model.dispatch(eventJson) -> commandsJson`: sends one
  `SearchWindowEvent` and returns the `SearchWindowCommand`s it caused, a JSON
  array the host executes (and answers with further events).
- `model.view() -> viewJson`: the current `ViewState`.
- `model.claims_key(keyPressedEventJson) -> bool` (a `KeyPressed` or `KeyPressedOutsideQueryField` event): whether the model acts on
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

## The settings model in the browser

The same module also holds the Settings model (settings-window/17):
`SettingsWindowModel`, over core's `settings_window::SettingsWindow` with no
config file (it starts over an empty one). Same wire conventions as above
(serde defaults on core's types; a unit variant is a string, a variant with
fields `{ "Name": { ... } }`, a newtype variant wraps its value).

```js
const model = new SettingsWindowModel(
  JSON.stringify({ web: true, remap_servers: ["https://h.example"], os_language: "de-AT" }),
);
const first = JSON.parse(model.drain_commands()); // what the model asks on start, once
const commands = JSON.parse(model.dispatch(JSON.stringify({ ThemeChosen: "Dark" })));
const view = JSON.parse(model.view());
```

- `new SettingsWindowModel(platformJson)`: core's settings `Platform` as an
  object, every field optional. The web host passes `web: true`,
  `remap_servers: [<the Server's URL>]` (the origin plus base path, as
  `serverKey`), `os_language` (the browser's `navigator.language`) and
  `admin_servers` (that URL when the User is the Server's Admin).
- `model.drain_commands() -> commandsJson`: the commands `new` queued
  (`LoadPreferences`, `ListOwnTokens`, `LoadRemapRules`); call it once, right
  after the constructor.
- `model.dispatch(eventJson) -> commandsJson` and `model.view() -> viewJson`
  as for the search window; the view is core's settings `ViewState` as is
  (`sections` lists what the page shows: Remap, Appearance, History, ApiTokens,
  SavedSearches, and Admin for an Admin). Errors throw and leave the model
  unchanged.
- Preferences are `StoredPreferences`: `{ "theme": "System" | "Light" | "Dark",
  "language": "en" | "de" | null, "history_limit": number | null }`. A Remap
  rule is `{ "from", "to" }`. A listed token is `{ "id", "name", "created" }`
  (Unix seconds, the Server's `GET /api/v1/tokens` body).
- The serde derives of the settings model sit behind core's `json` feature,
  which only `locate64-wasm` enables. With it a `Secret` (an Admin call's
  password) serializes as its plain string: the host must send it to the
  Server. A `Fingerprint` is its `AA:BB:..` text.
- The model keeps the add-a-rule row of Remap rules (`remap.servers[].new_from`
  / `new_to`, event `RemapNewRuleEdited`); `RemapRuleAdded` empties it when the
  rule is accepted, a refusal keeps the text.

What `settings-host.ts` does for each command: `LoadPreferences` /
`StorePreferences` read and write `locate64:<base path>:preferences`
(theme, History limit; the language is the page's own `language` key);
`LoadRemapRules` / `StoreRemapRules` the `remap:<Server URL>` key;
`ClearHistory` removes the stored History (and the search window loads it
again on return); `ListOwnTokens` / `RevokeOwnToken` are `GET` / `DELETE
api/v1/tokens[/{id}]` on the same origin under the base path (the CSRF header
on the `DELETE`); `LanguageChanged` sets the page language (and the search
window's); the colours in use come from the view
(`appearance.color_scheme`, written to `<html data-scheme>`; the model
resolves "System" against the browser's `prefers-color-scheme`, which the page
sends as `OsColorSchemeChanged`). The Admin sections' commands are
settings-window/17 pass B.

The search window's History is the search model's: `Platform.history_limit`
(the stored Settings limit, absent: the default of 100) and the event
`HistoryLimitChanged(n)` (sent when Settings stores a limit) make the model keep
at most that many Queries (0 keeps none); `StoreHistory { entries }` is the
whole list, most recent first, which the host writes (`AppendHistory`, the
line a native appends, is ignored). The stored Remap rules go to the search
model as `RemapRulesChanged` at start and whenever Settings stores them.

Settings owns the stored language (the `language` key): `StorePreferences`
writes or removes it. The search host's `SetLanguage` only sets the page
language; a pick in the search header is sent to Settings as `LanguageChosen`,
and the language Settings sends the search window is not sent back as a choice,
so "Follow the browser" is not turned into a stored language.

## Update control in the browser (update-control/07)

The Sources sidebar draws `SourceRow.update` (the model's compact line and
flags): a ⋯ menu per Database row with Update now / Stop, only where the model
offers them (an Admin's Server rows; a non-Admin sees the phase and no
controls). "Update all" is local-only (`can_update_all`), so the web app has no
header menu. The menu takes the focus on open, arrows move between items,
Escape closes it. A Stop the model says needs confirmation
(`stop_needs_confirmation`) opens the in-page `StopConfirm` alertdialog (also
used by Server administration), focused on Keep running; Escape keeps the
Update running. `StartUpdate` / `StopUpdate` are `POST` / `DELETE
api/v1/admin/databases/{name}/update` with the CSRF header. As in the GUI, a
start the Server refuses or cannot be reached for is sent back as
`UpdateFinished` (Failed), so the model's notify rule tells the User; a failed
Stop is ignored. The Host's event stream feeds `update_started`,
`update_progress` (phase), `update_detail` and the end events to the search
model, and `onServerEvent` hands them to Settings (`settingsEventFor`:
`ServerUpdateDetailReceived`, `ServerUpdateFinished`; the Settings model has no
phase-only event, so a timer-started Update shows in Server administration at
its first `update_detail` or the next status poll), whose Server
administration Databases list draws the detailed fields. `NotifyUpdate` of
either model becomes an in-page notice; `UpdateEnds` (shared by both hosts)
makes it one notice per Update end.

## Preview pane (content-access/07)

`Preview.svelte` renders the descriptor of `GET api/v1/databases/{db}/preview`:
text in a `<pre>` (text nodes only, never HTML), images in `<img>`, audio and
video in native `<audio controls>` / `<video controls>` (`preload="metadata"`, so
seeking is the browser's own range requests on the content URL), archive
listings as a table (`at least N more` when `remaining_exact` is false), the
folder summary line, and the reason for a `none` (also a 403
`no_content_permission` or 404 `file_missing` from the endpoint). Download is a
plain link to the content URL with `download=1`, offered for everything but
folders and Entries with nothing to read.

PDFs use `pdfjs-dist` (an npm dependency, bundled by Vite; no CDN).
`PdfViewer.svelte` loads it lazily, draws one page at a time into a canvas (no
text or annotation layer, so no pdf.js stylesheet) and starts the worker from
`pdfjs-dist/build/pdf.worker.min.mjs?url`, a hashed same-origin file in
`assets/`. Not bundled, so some PDFs render with fallback fonts or without JPEG
2000 / JBIG2 images: the standard font, CMap and wasm decoder directories of
pdfjs-dist.

The browser smoke test (`tests/browser/smoke.mjs`, driven by
`crates/locate64-server/tests/web_preview.rs`) starts an in-process Server with
fixture files, signs in through the page in headless Chrome over the DevTools
Protocol (`tests/browser/cdp.mjs`, no extra dependency), previews each kind,
and fails on any CSP violation. It needs `web/dist`, `node`, Chrome or Chromium
(`LOCATE64_CHROME`, else one on `PATH` or in a Playwright cache), Node 22+ and,
for the video check, `ffmpeg` with libvpx; without them it passes without
checking anything (the video check alone is left out without ffmpeg) unless
`LOCATE64_REQUIRE_BROWSER` is set, which makes any missing piece a failure:

```sh
LOCATE64_REQUIRE_BROWSER=1 LOCATE64_REQUIRE_WEB_DIST=1 cargo test -p locate64-server --test integration web_preview
```

### Checking the Preview by hand

```sh
S=$(mktemp -d /tmp/locate64-XXXXXX)
scripts/preview-fixtures.sh $S/fixtures
mkdir -p $S/state && XDG_DATA_HOME=$S/data XDG_CONFIG_HOME=$S/config XDG_CACHE_HOME=$S/cache \
  LOCATE64_DATA_DIR=$S/state LOCATE64_RUNTIME_DIR=$S/run LOCATE64_TLS=off \
  LOCATE64_BIND=127.0.0.1:18765 LOCATE64_ADMIN_PASSWORD=preview-pw \
  LOCATE64_DATABASES=main LOCATE64_DATABASE_MAIN_ROOTS=$S/fixtures=/pub \
  timeout 1800 cargo run -p locate64-cli -- serve &
# index the fixtures: sign in as the Admin (cookie jar); the unsafe POST needs the CSRF header
curl -s -c $S/jar -H 'content-type: application/json' -d '{"username":"admin","password":"preview-pw"}' localhost:18765/api/v1/session
curl -s -b $S/jar -H 'x-locate64-csrf: 1' -X POST localhost:18765/api/v1/admin/databases/main/update
```

Then open <http://127.0.0.1:18765/>, sign in as `admin` / `preview-pw` and
search `markup`, `photo`, `paper`, `tone`, `clip`, `bundle`, `folder`, `binary`,
`page`, `utf16` (the Admin has every Permission). For the "No content Permission" line, create
a User with only `metadata` in the web app (Settings, Users), sign in as them
and preview the same Hits.
