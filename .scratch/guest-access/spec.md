# Spec: Guest access

Status: ready-for-agent

Vocabulary follows CONTEXT.md (new term: **Guest**). Decided in a grilling session on 2026-12-01. This feature comes right after the MVP on the roadmap.

## Problem Statement

Every request to a Server needs a signed-in User. That suits a private instance, but it rules out a public one: a mirror, a shared media library on a LAN, a demo. On those, the Admin wants anyone who opens the URL to be able to search, without creating accounts or handing out passwords. Today the only workaround is to share one User's password, and that gives everyone that User's tokens, Saved searches and sessions.

## Solution

An Admin can make a Server **guest accessible**. When guest access is on, a request that carries no credentials is served as the **Guest**: a built-in principal that cannot sign in and that has Access rules like any User. The Guest sees exactly what its Access rules grant and nothing more. Until the Admin gives it a rule, it sees nothing. Signing in still works, and a signed-in User gets their own Rule set as before.

Guest access is off by default. It can be set by `LOCATE64_GUEST_ACCESS` (or the seed file), which then locks it, or else by the Admin's switch in the web settings. When guest access is on and the Guest can see at least one Database, the web app opens straight into the search window. The GUI and the CLI can add a Server "as guest". Guests get per-address rate limits that signed-in Users don't have.

## User Stories

1. As an Admin, I want to turn guest access on and off from the web Admin settings, so that I can open my instance to visitors without a restart.
2. As an Admin deploying with Docker, I want `LOCATE64_GUEST_ACCESS=on|off` to set guest access and lock the switch, so that my deployment config is the source of truth.
3. As an Admin, I want the Guest to see nothing until I give it Access rules, so that turning guest access on by mistake exposes nothing.
4. As an Admin, I want to edit the Guest's Access rules exactly like a User's (allow or deny, `metadata` or `content`, a subtree or a whole Database), so that I can make some Databases or folders public and keep the rest private.
5. As an Admin, I want the switch to say "Guest can see nothing yet" while the Guest has no rules, so that I understand why visitors still see the sign-in page.
6. As a visitor, I want to open the Server's URL and search right away, with no account, so that a public instance is usable from any browser.
7. As a visitor, I want to see a Preview, thumbnails and downloads when the Guest has `content`, and none of these otherwise, so that the Admin decides how much is public.
8. As a visitor, I want a "Sign in" button in the header, so that I can switch to my own account when I have one.
9. As a visitor, I want my history and Saved searches kept in this browser, so that the app stays convenient without an account.
10. As a signed-in User on a guest-accessible instance, I want nothing to change for me, so that guest access never narrows or widens my own access.
11. As a GUI user, I want "Continue as guest" when I add a Server that allows guests, so that I can search a public Server without an account.
12. As a CLI user, I want `locate64 remote login URL --guest` and `locate64 remote search --url URL` to work without credentials on a guest-accessible Server, so that I can script searches against it.
13. As an Admin of a public instance, I want per-address limits on guest searches, open streaming searches and content bytes, so that one visitor can't overload the Server.
14. As a visitor who hits a limit, I want a message that says when I can try again, so that I'm not left with a silent failure.
15. As an Admin, I want guest requests to show in the audit log as the Guest with the client address, and rate-limit rejections to be recorded at most once a minute per address, so that the log stays useful and doesn't flood.
16. As an Admin, I want turning guest access off to end guest connections straight away, so that "off" means off.
17. As an Admin behind a forward-auth proxy, I want a request with no auth header to be the Guest only when guest access is on, and a header naming an unknown User to stay a 401, so that a proxy that leaves some paths open behaves predictably.

## Implementation Decisions

- **The Guest is a principal, not a username.** It is stored as a reserved, non-loginable row with a fixed internal id that no username can take, so an existing User called `guest` is unaffected. The UI calls it "Guest". Audit lines record `"user": null, "guest": true` plus the client address.
- **The extractor splits in two.** Endpoints a Guest may use (search, paged search, streaming, events, the Databases list, content, and Exports once they're on the web) take a `Viewer` extractor: an authenticated User, or the Guest when guest access is on and the request has no credentials. All other endpoints keep `AuthUser` and answer 401 to a Guest: tokens, account Saved searches, `/api/v1/user` mutations, setup and admin. Bad credentials (an unknown or expired cookie or token, or a trusted header naming an unknown User with auto-create off) are still 401 and never fall back to the Guest.
- **Rule sets.** The Guest's effective Rule set is computed like a User's and goes through the same checks, ancestor hiding, filtered Exports (ADR 0007) and Rule-set change handling. There is no default grant.
- **Switch.** There is one setting, `guest_access` (bool, default false). `LOCATE64_GUEST_ACCESS` or the seed key `guest_access` wins on every start and marks the setting locked. Otherwise the stored value applies, and Admins change it through `PUT /api/v1/admin/settings/guest-access`. Turning it off closes guest SSE streams and streaming searches straight away; later guest requests get 401.
- **Guest Access rules API.** `/api/v1/guest/rules` and `/api/v1/guest/effective-rules` work the same way as `/api/v1/users/{name}/rules` and `.../effective-rules`. They are Admin only.
- **Discovery.** `GET /api/v1/server-info` is public: `{ "name", "version", "guest_access", "guest_has_access", "sign_in_methods": ["password", "oidc", ...] }`. `guest_has_access` is true when guest access is on and the Guest's Rule set reaches at least one Database. `GET /api/v1/user` answers the Guest with `{ "guest": true }` (and Users with `"guest": false` added). `name` comes from a new `LOCATE64_SERVER_NAME` setting and defaults to the host the request came in on. This also gives search-window/17 the Server-name input it still lacks.
- **Rate limits (Guest only, per address, keyed as sign-in limiting is: an IPv6 /64 counts as one address, `X-Forwarded-For` only from trusted proxies).**
  - `LOCATE64_GUEST_SEARCHES_PER_MINUTE` (default 60): counts new searches, not page fetches.
  - `LOCATE64_GUEST_STREAMS` (default 2): open streaming searches at once.
  - `LOCATE64_GUEST_CONTENT_BYTES_PER_MINUTE` (default 256 MiB): bytes of previews, thumbnails and downloads.

  Over a limit the Server answers 429 with `Retry-After` and code `rate_limited`, and the audit line is recorded at most once a minute per address. A value of `0` disables that limit. The clock is injectable, as it is for sign-in limiting.
- **Web app.** At start it reads `server-info` and `/api/v1/user`. As the Guest, with `guest_has_access`, it opens the search window. The header shows "Guest" and "Sign in", and the User menu has only Sign in and the language picker. History and Saved searches stay in localStorage. Without `guest_has_access` it shows the sign-in page as it does today. A 429 shows "Too many searches, try again in N s". The search-window model treats the Guest as a User without account features: no account Saved searches, no API tokens, no Update controls.
- **Web settings.** For a Guest, the settings page shows only the personal sections stored in the browser. For the Admin, there is a "Guest access" switch with its locked state and the "Guest can see nothing yet" hint, and the Guest is listed first in the Access rules User picker.
- **GUI and CLI.** A Server in the config can be stored with `guest = true` and no token. The GUI's Add Server dialog shows "Continue as guest" when `server-info.guest_access` is true. Settings → Servers offers "Sign in" for a guest Server. `locate64 remote login URL --guest` records such a Server, and `remote search --url URL` without a stored Server tries as the Guest. Certificate pinning on first use is unchanged. Exit code 3 ("sign in again") is used when a guest Server turns guest access off.
- **Turning a Server's guest access off under a client** is a 401 like an expired token. Clients show their existing "sign in again" state.

## Testing Decisions

- **Server**, in the existing API test style with the injectable clock: with guest access off, an anonymous search is a 401; with it on and no rules, the search returns no Hits and the Databases list is empty; with a subtree rule, the Guest sees exactly that subtree and no ancestors. Bad credentials never become the Guest. The env var locks the switch (PUT answers 409 `locked`). Turning access off closes an open guest SSE stream. Token, Saved-search and admin endpoints answer 401 to the Guest. A User named `guest` keeps their own rules. Trusted-header cases: missing header means Guest when on and 401 when off; an unknown User is 401. Each rate limit trips, answers 429 with `Retry-After` and recovers on the clock; signed-in Users are not limited; audit throttling holds.
- **Core models:** event and command tests for the Guest search window (no account features, Sign in present), the settings sections for a Guest, the Admin switch (locked, hint), the Guest in the Access-rules picker, and the Add Server "Continue as guest" path.
- **Web:** jsdom tests for routing: Guest with access goes to search, without access to sign-in, and a 429 shows the message.
- **CLI:** `remote login --guest` writes a token-less Server, and `remote search` against a test Server works as the Guest.
- Follow the SSD-friendly build rules (`scripts/cargo-dirs.sh`, one test binary per crate).

## Out of Scope

- Per-visitor identity for guests: cookies, guest accounts, self-registration.
- CAPTCHAs or other bot detection. The proxy can add these.
- Guest-specific Exports or sync before local search on the web (search-window/20) exists. The Guest's Export works once Exports are reachable from its clients, with no extra design.
- Several guest tiers (for example LAN guests and internet guests). A single Guest with Access rules covers the use cases; trusted-header auth can model the rest.
- Rate limits for signed-in Users.

## Further Notes

- `server-info.name` closes the Server-name half of search-window/17's open checkbox. The `content` Permission half stays open. Guest access does not need it, because a 403 is still the web host's "no".
- docs/deployment.md gets a "Guest access" section, which also warns that a proxy that skips auth on some paths turns those requests into guests.
