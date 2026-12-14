# 23: Web page for the first Admin password

**What to build:** While the Admin has no password, the web app shows a setup page instead of the sign-in page, so nobody has to call `POST /api/v1/setup/admin-password` with curl. The holder of the one-time setup token pastes it, chooses a password, and is signed in as the Admin. The setup token stays required: without it the first stranger to reach a fresh Server could take it over. The endpoint itself does not change.

**Blocked by:** 02, 18 (both done).

**Status:** done

- [x] `GET /api/v1/server-info` has a boolean `setup_required`: true exactly while the Admin has no password (ask the store, not only the token slot); false right after the password is set, with no restart. The token itself never appears in it
- [x] Wherever the web app would show the sign-in page (a first load, a Guest's "Sign in", a Hit link that needs a sign-in, a sign-out), it shows the setup page while `setup_required` is true. A Guest who can see a Database still gets the search window first. An older Server without the field, or a failed read, gives the sign-in page
- [x] The setup page has: a title, a sentence saying where the token is (the Server's log, the line `Admin setup token (one-time): ...`; the newest line counts), the Admin's fixed user name (as read-only text that password managers pick up: `autocomplete="username"`), the token field (`autocomplete="off"`), the password and its repetition (`autocomplete="new-password"`), and a submit button. English and German texts in `messages.ts`
- [x] Passwords that differ are refused in the page, with no request sent; white space around a pasted token is dropped; the password is sent as typed; a second submit while one runs does nothing
- [x] Success signs in as the Admin with the chosen password and opens the window through the same path as a normal sign-in (a Hit link in the address is followed). If only that sign-in fails, the sign-in page is shown, not the setup page
- [x] A refused token (403 `invalid_setup_token`) says that the token is wrong or no longer valid and to use the newest one in the log, and keeps what was typed. Any other failure (network, 5xx) has its own text
- [x] "Sign in instead" leads to the normal sign-in page, for Users who already have a password, and that page offers the way back while setup is still required
- [x] The token and password are never put in a URL, in localStorage or in the console
- [x] Focus rule (native-ui-overhaul/11) holds
- [x] Docs: `docs/deployment.md` ("The first Admin" and the Service section), `README.md` if its text is wrong now, `web/README.md` (Pages), and a `CHANGELOG.md` entry. The API call stays documented as the alternative
- [x] Tests: server (`tests/first_run.rs`: the field before and after, seeded password), web (vitest with the real `App.svelte` where the existing guest tests do that)

## Comments

2026-12-14 (implementer): Done. `server-info.setup_required` from `store.admin_has_password()`; `Setup.svelte`; every route to the sign-in page (boot, Hit link, Guest "Sign in", sign-out) re-reads server-info, so a sign-out after the setup shows the sign-in page. Tests: `tests/first_run.rs` (2), `web/tests/guest.test.ts` (14). The focus rule has no new element that appears on focus. The page was checked by hand in a real browser (setup, mismatch, wrong token, Sign in instead and back, success): it works. The review fixes (setup in flight guarded, stale sign-in failure cleared, sign-out notice on the setup page, 5 s limit on the server-info read, re-read after a refused token, waiting text) came after that check.
- 2026-12-14, orchestrator: the waiting line's inline `style` (refused by the Server's CSP) is a class in `app.css` now.
