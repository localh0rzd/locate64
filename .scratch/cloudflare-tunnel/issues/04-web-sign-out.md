# 04: Web: signing out and switching user behind Cloudflare Access

**What to build:** The User menu behaves as spec "Signing out" says, and the page copes with a Cloudflare Access session that ends while it is open. See stories 9 and 10.

**Blocked by:** 03

**Status:** ready-for-agent

- [ ] Signed in by Cloudflare Access, "Sign out" removes this browser's local data as today, then goes to `/cdn-cgi/access/logout` at the host's root, also with a base path
- [ ] Signed in by a session, "Sign out" ends it; the page then shows the User Cloudflare Access names, else the Guest or sign-in page as today
- [ ] "Sign in as another user" shows only for a User signed in by Cloudflare Access and opens the sign-in page; signing in there as the Admin works, and one can go back without signing in
- [ ] When Cloudflare Access expires, its redirect makes requests and the event stream fail: the page offers to reload (which leads to Cloudflare's login) instead of showing the Server as down for good
- [ ] The web app manifest and the service or search Worker load behind Cloudflare Access (they may be fetched without cookies)
- [ ] English and German texts; the focus rule (native-ui-overhaul/11) holds
- [ ] Nothing changes without Cloudflare Access
