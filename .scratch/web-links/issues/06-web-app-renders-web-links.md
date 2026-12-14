# 06: Web app renders Web links

**What to build:** The Svelte app renders the same as ticket 05 from the wasm model: globe column, Open in browser (`window.open(url, "_blank", "noopener")`), Copy link (`navigator.clipboard`) and the Web links settings category, executing the Server calls with the cookie session and CSRF header. `web/src/lib/types.ts` mirrors the new view fields and commands. No `style=` markup (CSP). If web-ui-redesign/05 has landed, the category sits in the Settings dialog; otherwise on the settings page.

**Blocked by:** 04, 02 (03 for own links)

**Status:** done

- [x] jsdom: Open in browser calls `window.open` with the address; Copy link writes it
- [x] jsdom: a Hit without a link shows neither action
- [x] Hand check against a running Server with a copyparty-style link

## Comments

- 2026-12-09: implemented, reviewed and committed; only the hand check against a running Server is left (ready-for-human). Globe on linked Hits (list and thumbnails), Open in browser (`window.open(url, "_blank", "noopener")`, http(s) only), Copy web link, and the Web links category in the Settings dialog (Admin list, own list, "Try a path"), with `invalid_web_links` field errors mapped onto rows. Also executes the model's `AddWebLink` ("Add a web link for me…" on a folder): the dialog opens at Web links with a focused own row for the folder. As with Open and Download, the web Preview has no action buttons; Open in browser and Copy web link sit in the Action bar and the row menu.

- 2026-12-09, orchestrator (cross-ticket review): the web Preview now has "Copy web link" beside "Open in browser" (`ActionInvoked: CopyWebLink`, same gating), per story 7. The earlier note that "the web Preview has no action buttons" no longer applies since web-ui-redesign/08.

- 2026-12-14, orchestrator: hand check by an agent in a Chromium browser pane against a running Server (2026-12-14), as the Guest and as the Admin: globe on each linked Hit, "Open in browser" from the row menu calls `window.open` with the mapped, percent-encoded address (recorded by a stand-in, nothing was opened), the button is in the Action bar and the Preview too. "Copy web link" was seen but not clicked. Done.
