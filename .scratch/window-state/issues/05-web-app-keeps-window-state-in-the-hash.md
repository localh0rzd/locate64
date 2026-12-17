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

**Status:** ready-for-agent

- [ ] jsdom: typing writes the hash once after a quiet moment, with `replaceState` only
- [ ] jsdom with the real model: a boot with a hash restores the Query, Sources, focused Hit, Viewer and the Settings category on `/settings`
- [ ] jsdom: a Hit link wins over a hash; afterwards the address is the root path with the new window's hash
- [ ] jsdom: sign-out clears the hash; opening and closing Settings keeps it
- [ ] Hand check against a running Server: reload on a focused picture in the Viewer, on a phone-sized window, and in Settings › Server

## Comments

- From 04: on boot on `/settings` the web app always sends `WindowStateRestored { state: <hash, possibly empty> }` to the settings model (instead of relying on `SettingsOpened`), and must not also send `SettingsOpened { category: null }` afterwards, since that resets the restored category.
