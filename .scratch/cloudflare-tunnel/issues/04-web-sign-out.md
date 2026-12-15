# 04: Web: signing out and switching user behind Cloudflare Access

**What to build:** The User menu behaves as spec "Signing out" says, and the page copes with a Cloudflare Access session that ends while it is open. See stories 9 and 10.

**Blocked by:** 03

**Status:** done

- [x] Signed in by Cloudflare Access, "Sign out" removes this browser's local data as today, then goes to `/cdn-cgi/access/logout` at the host's root, also with a base path
- [x] Signed in by a session, "Sign out" ends it; the page then shows the User Cloudflare Access names, else the Guest or sign-in page as today
- [x] "Sign in as another user" shows only for a User signed in by Cloudflare Access and opens the sign-in page; signing in there as the Admin works, and one can go back without signing in
- [x] When Cloudflare Access expires, its redirect makes requests and the event stream fail: the page offers to reload (which leads to Cloudflare's login) instead of showing the Server as down for good
- [x] The web app manifest and the service or search Worker load behind Cloudflare Access (they may be fetched without cookies)
- [x] English and German texts; the focus rule (native-ui-overhaul/11) holds
- [x] Nothing changes without Cloudflare Access

## Comments

- Searches and other requests show their normal errors until the event stream notices that Cloudflare Access ended; the page then offers the reload. Accepted: not every fetch is wrapped.
- There is no web app manifest yet. A future `<link rel="manifest">` needs `crossorigin="use-credentials"`, since a manifest is fetched without cookies by default. The Worker and the pdf.js worker are same-origin and already get the cookie.
