# 05: Web app: open as the Guest, and the Admin's guest-access settings

**What to build:** At start the web host reads `server-info` and `/api/v1/user`. As the Guest with `guest_has_access`, it opens the search window, rendering the guest header and User menu (Sign in and language only) from ticket 04's model. Without access it shows the sign-in page as it does today. It fills the Server name from `server-info.name`, closing that half of search-window/17's open checkbox. A 429 shows the model's message. The settings page renders the Guest's reduced sections and the Admin's "Guest access" switch with its locked state and hint, and the Guest at the top of the Access-rules picker. No `style=` markup (CSP). See spec stories 1, 5, 6, 8, 9 and 14.

**Blocked by:** 03, 04

**Status:** ready-for-agent

- [ ] Guest with access lands on search; Guest without access lands on sign-in (jsdom)
- [ ] Signing in from the guest header switches to the User's own view without a reload loop
- [ ] The Server name comes from `server-info`
- [ ] The Admin can switch guest access and edit the Guest's rules from the settings page
- [ ] A 429 shows "Too many searches, try again in N s"
