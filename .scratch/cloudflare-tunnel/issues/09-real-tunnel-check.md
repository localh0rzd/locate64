# 09: Check with a real tunnel

**What to do:** CI has no Cloudflare account, so one person with an account and a domain follows the new docs and checks the result from outside the network (a phone on mobile data will do). Until this is done, the docs say the Tunnel is untested against Cloudflare itself.

**Blocked by:** 08

**Status:** ready-for-human

- [ ] The web UI opens at the Public URL with no firewall or router change
- [ ] A large streaming search shows its first Hits before it ends
- [ ] Update progress appears live, and a page left open for 10 minutes still gets events
- [ ] The audit log shows the phone's public address
- [ ] Without Cloudflare Access: password sign-in works
- [ ] With it: the email signs in the right User, an unknown email gets the sign-in page, "Sign out" leads to Cloudflare's, and the Admin can sign in through "Sign in as another user"
- [ ] With the Cloudflare Access application deleted in the dashboard, the Public URL answers 403
- [ ] Copied Hit links open from outside
- [ ] With the network unplugged and back, the Tunnel recovers, and the LAN address works throughout

## Comments

### 2026-12-15: facts in docs/deployment.md that nothing has confirmed

Ticket 08's docs state these from memory or from reading source, not from a real tunnel. Confirm each one and correct the docs:

- Cloudflared's outbound port 7844, TCP and UDP.
- The dashboard's menu paths and names: "Zero Trust, Networks, Tunnels", type "Cloudflared", "public hostname", "Application Audience (AUD) Tag", and where the team domain is shown.
- What Cloudflare shows when the tunnel is down (the "tunnel not connected" error page) and for a wrong Service URL (502).
- `/ready` on cloudflared's metrics port with the pinned version 2026.12.0 (ticket 02's open point), so that "connected" is right.
- That cloudflared sends `text/event-stream` and `application/x-ndjson` on at once (read in its source only), and the 125 s / 524 limit for a quiet streaming search.
