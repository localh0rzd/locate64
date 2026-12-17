# 05: Web app keeps the Window state in the address hash

**What to build:** In `web/src/App.svelte` (and a small `web/src/lib/` helper for the joining, debouncing and route checks, so they are testable):
- **Writing.** After each view, join the two models' non-empty `window_state` parts with `&`; when the result differs from `location.hash` and the window has been quiet for about 300 ms, write it with `history.replaceState` (keeping pathname and search). Never `pushState` for it.
- **Reading.** On boot, a non-empty hash on the root or `/settings` route is sent to the search-window model as `WindowStateRestored` (instead of `start`'s Query) and, on `/settings`, to the settings model (04). A followed Hit link (`/open?…`) wins: it is followed as today, the address becomes the root path, and the hash is written from then on. A `resync`'s `resume` keeps working.
- **Settings route.** `goTo` pushes `/settings` with the current hash; after closing, the hash is rewritten from the models if it differs.
- **Sign-out.** `signedOut` replaces the address with the root path and no hash. Sign-in redirects already carry the hash; check that an OIDC round trip lands on the restored window.
- **CHANGELOG.** An entry under Unreleased: reloading the web UI keeps the Query, Sources, focused Hit, view, Viewer and Settings category.

No `style=` markup (CSP).

See spec stories 1–12 and "Web app".

**Blocked by:** 03, 04

**Status:** done

- [x] jsdom: typing writes the hash once after a quiet moment, with `replaceState` only
- [x] jsdom with the real model: a boot with a hash restores the Query, Sources, focused Hit, Viewer and the Settings category on `/settings`
- [x] jsdom: a Hit link wins over a hash; afterwards the address is the root path with the new window's hash
- [x] jsdom: sign-out clears the hash; opening and closing Settings keeps it
- [x] Hand check against a running Server: reload on a focused picture in the Viewer, on a phone-sized window, and in Settings › Server

## Comments

- From 04: on boot on `/settings` the web app always sends `WindowStateRestored { state: <hash, possibly empty> }` to the settings model (instead of relying on `SettingsOpened`), and must not also send `SettingsOpened { category: null }` afterwards, since that resets the restored category.
- Implementer: the joining, debounce (`HashWriter`) and route check live in `web/src/lib/window-hash.ts` (unit tests `tests/window-hash.test.ts`); app tests in `tests/window-hash-app.test.ts`. `Host.start` takes `restore`: when set it sends `WindowStateRestored` instead of `QueryChanged`/`EnterPressed`. On `/settings` the settings model gets `WindowStateRestored` (hash or empty) and no `SettingsOpened`.
- Implementer: the hash is restored only for the principal whose window wrote it (`hashOwner`; null on a fresh page load, so an OIDC round trip restores). A resync/session change to another principal ignores it (guest.test.ts's "another principal's Query is not run" contract); sign-out resets the owner. The unmount cleanup cancels a pending write.
- Implementer: opening Settings flushes the writer then pushes `/settings` + `location.hash`; closing by the pushState branch drops the hash and the writer rewrites it from the models. A popstate Forward into `/settings` still sends `SettingsOpened { category: null }` (unchanged). Hand check left to the orchestrator.
- Implementer (review fixes): only an explicit Sign out clears the hash (new `onSignOut` dep of `Host`, called when Sign out is chosen; views stop writing until the next window opens); a 401 keeps it. `onResync` flushes the writer before `boot()`. `HashWriter.update` no longer restarts the timer for an unchanged fragment. `hashOwner` is set after the stale-boot returns. `Principal`/`samePrincipal` in `lib/principal.ts` serve both `resume` and `hashOwner`; one `timers` adapter feeds `HashWriter` and `Host`. Tests added for each, plus another principal after a resync, a Guest signing in, and closing Settings loaded directly at its route. Forward into `/settings` unchanged.
- Tidy-up: after a resync the window is restored from the flushed hash like a reload, so the hash wins over `resume`; `resume` still applies when there is no hash (other routes, empty window). `onSignOut` was renamed `beforeSignOut`.
