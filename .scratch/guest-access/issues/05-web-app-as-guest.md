# 05: Web app: open as the Guest, and the Admin's guest-access settings

**What to build:** At start the web host reads `server-info` and `/api/v1/user`. As the Guest with `guest_has_access`, it opens the search window, rendering the guest header and User menu (Sign in and language only) from ticket 04's model. Without access it shows the sign-in page as it does today. It fills the Server name from `server-info.name`, closing that half of search-window/17's open checkbox. A 429 shows the model's message. The settings page renders the Guest's reduced sections and the Admin's "Guest access" switch with its locked state and hint, and the Guest at the top of the Access-rules picker. No `style=` markup (CSP). See spec stories 1, 5, 6, 8, 9 and 14.

**Blocked by:** 03, 04

**Status:** done

- [x] Guest with access lands on search; Guest without access lands on sign-in (jsdom)
- [x] Signing in from the guest header switches to the User's own view without a reload loop
- [x] The Server name comes from `server-info`
- [x] The Admin can switch guest access and edit the Guest's rules from the settings page
- [x] A 429 shows "Too many searches, try again in N s"

## Notes from ticket 04

- `web/src/lib/types.ts` mirrors only what the build needed: the other new view fields and the `GuestAccess` action/outcome variants are missing, as are the labels for Sign in and "Guest" in `messages.ts`.
- Send `ServerSearchRateLimited` for both 429 codes (`rate_limited` and `too_many_searches`), and `ServerSearchUnauthorized` for a 401.
- Web History is under one localStorage key (`web/src/lib/storage.ts`), so a signed-out User's local History shows to the Guest in the same browser. Decide and fix here.

## Comments

2026-12-03, implementer. Decisions (from the orchestrator) and what was built:

- **Web History and local Saved searches are per principal.** The Guest has its own localStorage keys (`locate64:<base>:guest:history`, `...:guest:saved-searches`); a signed-in User keeps the keys they had, so nothing is migrated. Theme, language, view settings and Remap rules stay shared. `LocalState.as(viewer)` picks the keys; tests cover both directions and the sign-in / sign-out switch (`web/tests/storage.test.ts`, `web/tests/guest.test.ts`).
- **429 and 401.** A search answered 429 (either `rate_limited` or `too_many_searches`) sends `ServerSearchRateLimited` with `Retry-After` (rounded up, at least 1 s); a 401 sends `ServerSearchUnauthorized`. A 401 ends the session for both principals on every path (search, Preview, event stream, Saved searches): `signedOut()`, the sign-in page. (Review S1: the first version kept the Guest's window on a search 401; one behaviour is simpler and the model event is still sent.)
- **Nothing decided in Svelte.** The header ("Guest", menu), settings sections, the switch (locked, hint) and the Access-rules principals all come from the model's view. No change to core was needed. The only host choices: skip the account Saved-searches request for the Guest (it would 401), and read `server-info.guest_has_access` to fill `AdminOutcome::GuestAccess.has_access` after the switch's GET and PUT.
- **Sign in / sign out.** The Guest's Sign in drops the window (nothing of it stays on screen) and shows the sign-in page; a successful sign-in is one boot. `open()` clears the old view before building the next window.
- After a User signs out the sign-in page is shown, as today, because it is the safe result of an explicit sign-out (a re-boot would silently show the Guest instead).

2026-12-03, implementer, review fixes:

- **Principal carried across a resync (P1).** The Query a `resync` carries is stored with the viewer and username and run only when the new session matches; it is cleared when the window is dropped, on sign-out and on Sign in.
- **Session changed in another tab (P3).** The Host compares `/api/v1/user` (guest flag, username) with who the window was opened for, on every event-stream retry, on every stream `open` after the first, and when the page becomes visible or focused. A change closes the window and boots again without the Query (the new window is opened for the new identity, so no loop); a 401 is the sign-in page; an unreachable Server keeps the window.
- **Access rules picker (P2/S3).** Options are keyed and valued by one principal string (`guest`, `user:<name>`), so a reloaded User list cannot shift the selection.
- **Preview 429 (P4).** The pane shows "Too many requests, try again in N s" (en/de, web messages like the other preview reasons). Thumbnails keep failing quietly on a 429.
- **Sign in button (P5)**, **401 from `/databases` is the sign-in page (P6)**, `own` switches after the old window is torn down (P7), one `fetchServerInfo` and `retryAfterSeconds` in `http.ts` (S2).
- Known limits: the sign-in page has no way back to the Guest except a reload. When a session is ended on the Server side, the browser keeps its HttpOnly cookie, so requests stay 401 and even a reload does not reach the Guest; that needs a Server change.

2026-12-03, hand check in a browser against a running Server: the Guest's window, search, Preview, the Guest's Access rules, the locked switch, sign-in and sign-out work. Found and fixed: removing the window while the Query field had focus logged an uncaught TypeError (`QueryBlurred` sent to a Host that was already dropped). There is no test for it, because jsdom does not blur a focused field it removes; it was checked in the browser before and after.
