# 02: The web header shows who is signed in

**What to build:** The web UI never says who is signed in: the header has only an "Account ▾" menu. Show the signed-in User's name.

- **Where:** the web header's User menu button shows the name instead of the bare "Account" label (e.g. `a ▾`), with the localized "Account" kept as its accessible name / tooltip (e.g. `aria-label` "Account: a"). Long names are cut with an ellipsis (CSS), never wrapping the header. The Guest keeps today's "Guest" badge and menu.
- **Model:** the name comes through the core's web `Header` (`crates/locate64-core/src/search_window/web.rs`), e.g. a new `user: Option<String>` field, filled from what the web host already reads from `GET /api/v1/me` (`username`), so the Svelte header stays a plain view of the model (rebuild the wasm, see `scripts/build-wasm.sh`). Native windows are unchanged.
- **The Admin through the admin group:** such a sign-in is the User `admin`, which says nothing about which provider account it was. The Server remembers, with a browser session started by an admin-group OIDC sign-in, the provider account's `preferred_username` (else its `sub`), and `GET /api/v1/me` returns it as `"oidc_account"` (absent otherwise). The header then shows `admin (a)`. Stored with the session (same table as the ID token from 01, its own column), dropped with it; the value is shown escaped as text only.
- Admin signed in with the password: `admin`.
- No new strings beyond what the `aria-label`/tooltip needs; any new string goes into every language of the message catalog.

**Blocked by:** 01

**Status:** done

- [x] Core: web `Header` carries the User's name when signed in, `None` for the Guest (core unit test)
- [x] Server: `/api/v1/me` returns `oidc_account` for an admin-group OIDC browser session (stub provider test), and not for a password session or an ordinary OIDC User
- [x] Web: header button shows the name, `admin (a)` for an admin-group session, Guest unchanged (web unit/component test)
- [x] Long name does not wrap or widen the header beyond its row (CSS ellipsis; checked in the web test or by hand and noted)

## Comments

There is no `/api/v1/me` route: the web host reads `GET /api/v1/user`, so `oidc_account` went on that endpoint.
