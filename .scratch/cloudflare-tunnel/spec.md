# Spec: Cloudflare Tunnel

Status: ready-for-agent

Vocabulary follows CONTEXT.md (new term: **Tunnel**). Decided in a grilling session on 2026-12-14; the main trade-offs are in ADR 0018. "Cloudflare Access" is always written in full: an **Access rule** is something else here.

## Problem Statement

A Server at home or in an office is reachable only on the local network. To open its web UI from outside, the Admin has to open a port in the firewall or router, or set up a VPN or a public reverse proxy. Many cannot (no public address, no router access) or do not want to.

## Solution

The Admin creates a tunnel in Cloudflare's dashboard, gives the Server its token, and sets the Public URL. The Server starts `cloudflared`, which opens the connection outward, so no incoming port is needed. The web UI is then at a fixed `https` address on the Admin's own domain. Optionally, Cloudflare Access stands in front of it and also signs people in to locate64.

## User Stories

1. As an Admin, I want one token setting to make the web UI reachable from outside, so that I need not touch my firewall.
2. As an Admin using Docker, I want cloudflared already in the image, so that I run one container.
3. As an Admin on bare metal, I want the Server to find my installed cloudflared and run it as part of the Service.
4. As an Admin, I want a broken Tunnel to leave the Server working on the LAN, and to see in the log and in Settings what is wrong.
5. As an Admin, I want the Tunnel to stay closed until I have a password, so that the first-run setup is never on the internet.
6. As an Admin, I want rate limits and audit records to show the visitor's address, not cloudflared's.
7. As an Admin, I want Cloudflare Access as an optional gate that the Server checks itself, so that a mistake in the dashboard does not expose it.
8. As a User, I want to be signed in to locate64 by Cloudflare Access, so that I do not sign in twice.
9. As the Admin, I want to sign in with my locate64 password through the Tunnel even when Cloudflare Access names me as another User.
10. As a User, I want "Sign out" to really sign me out.

## Implementation Decisions

**Settings.** Seed file or environment only; none can be changed in the web UI. Each key is the variable's name without the prefix, in lower case.

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_TUNNEL_TOKEN` | none | The tunnel token; setting it turns the Tunnel on. A secret: shown only as set/unset |
| `LOCATE64_TUNNEL_BIND` | `127.0.0.1:26465` | The tunnel port. Loopback addresses only; anything else is a start error |
| `LOCATE64_CLOUDFLARED_PATH` | `cloudflared` | The program: a name looked up on `PATH`, or a path (as for ffmpeg) |
| `LOCATE64_CLOUDFLARE_ACCESS_TEAM` | none | The team domain, e.g. `example.cloudflareaccess.com`; turns Cloudflare Access on |
| `LOCATE64_CLOUDFLARE_ACCESS_AUD` | none | The application's audience tag. Team and audience must be set together, else a start error |
| `LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE` | `false` | Create a User on first sign-in instead of treating them as unknown |

Without a token nothing changes: no extra port, no process. Cloudflare Access settings without a token log a warning and do nothing.

**Tunnel port.** A second listener, plain HTTP, serving the same app under the same base path. Requests on it are marked by the listener they came in on, never by a header. On it:
- the client address is `CF-Connecting-IP` when it holds exactly one valid address, else the peer's. `X-Forwarded-For` and `LOCATE64_TRUSTED_PROXIES` play no part;
- the trusted auth header is ignored, always;
- every cookie carries `Secure`.

The normal port ignores all Cloudflare headers.

**cloudflared.** Run as `tunnel run` with its self-update off and JSON logs, if the version supports them. The token goes through the child's environment, never the command line or a log; the child gets no other Server secrets. It starts when the Admin has a password and the tunnel port is listening; if there is no password yet, the log says the Tunnel waits for it and it starts right after the password is set, with no restart. If the program is missing, exits or the tunnel port is taken, the Server keeps running, logs an error and tries again after growing delays (1 s doubling to 5 min, reset after 10 min of running). On shutdown cloudflared is stopped within the shutdown grace, then killed. It must not outlive a Server that was killed (Linux: parent-death signal or the Service's cgroup; Windows: Job Object). Its warnings and errors appear in the Server's log.

**Status.** One state, `off`, `waiting_for_admin_password`, `connecting`, `connected` or `failed` (with the last error and the next retry), at the Admin-only `GET /api/v1/admin/tunnel`. Settings, Server shows it read-only, with a warning when the Public URL is unset. Start-up logs the same warning.

**Cloudflare Access.** With it on, every request on the tunnel port, static files and public endpoints included, needs a valid `Cf-Access-Jwt-Assertion`: RS256, signed by a key from `https://<team>/cdn-cgi/access/certs`, `iss` = `https://<team>`, `aud` containing the audience tag, `exp` and `nbf` checked with the existing leeway. Otherwise the answer is 403 `cloudflare_access_required`. Keys are cached and fetched again as OIDC does it (an unknown key id forces a fetch, rate limited). When no usable keys can be had, the tunnel port refuses; the normal port is unaffected. Cookies named `CF_Authorization` are not read.

Who the request is, once past the gate:
1. a bearer token, as today (a bad one is 401);
2. a valid locate64 session;
3. the User whose name equals the token's `email` claim, matched like the OIDC claim. Never the Admin, never a disabled User. Unknown Users are created when auto-create is on;
4. the Guest when guest access is on, else 401, which shows the sign-in page.

An expired or invalid session cookie does not block step 3, unlike elsewhere; without a User from step 3 it is a 401, never the Guest. A User from step 3 is an ambient credential, so unsafe requests need the CSRF header. Audit records name how they signed in.

**Signing out.** `GET /api/v1/user` says whether the User comes from a session or from Cloudflare Access. With a session, "Sign out" ends it and the page comes back as whoever Cloudflare Access names, if anyone. With Cloudflare Access, "Sign out" removes this browser's local data as today and goes to `/cdn-cgi/access/logout` at the root of the host. An extra menu item, "Sign in as another user", opens the normal sign-in page.

**Image.** Both images (plain and `-ffmpeg`) hold a pinned cloudflared release with a SHA-256 per architecture, its licence text and source reference, as ffmpeg does.

## Testing Decisions

- Server tests at the API, with the injectable clock. A stand-in `cloudflared` program records its arguments and environment and can exit, hang or ignore the stop signal. Cloudflare Access tokens are signed with test keys and the key set is served by the test, as in the OIDC tests.
- The image tests only run the real cloudflared's version command, since CI has no Cloudflare account.
- One check by hand with a real tunnel (ticket 09).

## Out of Scope

- Quick tunnels (`trycloudflare.com`): the address changes and event streams do not work. The docs say so.
- The desktop app and CLI through Cloudflare Access (service tokens). Without Cloudflare Access they can use the Public URL like any other address.
- Editing Tunnel settings in the web UI, creating the tunnel through Cloudflare's API, other tunnel providers.
- TCP, SSH or WARP routes.

## Further Notes

Facts checked in Cloudflare's docs and source on 2026-12-14:
- A token tunnel's local address is set in Cloudflare's dashboard ("Service URL"), so the Admin types `http://localhost:26465` there.
- cloudflared's source lists `text/event-stream` and `application/x-ndjson` as flushed at once; its docs mention only the first. Not tested.
- Cloudflare answers 524 after 125 s without a byte. Event streams send a keepalive every 15 s; a streaming search sends none while it finds nothing.
- `--token-file` needs cloudflared 2025.4.0, `--output json` 2025.6.1. Versions are supported for a year.
- A readiness address on cloudflared's metrics port is not in the docs; ticket 02 settles how to see "connected".
