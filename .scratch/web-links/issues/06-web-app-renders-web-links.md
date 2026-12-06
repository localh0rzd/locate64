# 06: Web app renders Web links

**What to build:** The Svelte app renders the same as ticket 05 from the wasm model: globe column, Open in browser (`window.open(url, "_blank", "noopener")`), Copy link (`navigator.clipboard`) and the Web links settings category, executing the Server calls with the cookie session and CSRF header. `web/src/lib/types.ts` mirrors the new view fields and commands. No `style=` markup (CSP). If web-ui-redesign/05 has landed, the category sits in the Settings dialog; otherwise on the settings page.

**Blocked by:** 04, 02 (03 for own links)

**Status:** ready-for-agent

- [ ] jsdom: Open in browser calls `window.open` with the address; Copy link writes it
- [ ] jsdom: a Hit without a link shows neither action
- [ ] Hand check against a running Server with a copyparty-style link

## Comments
