# 11: Trusted auth header from trusted proxies

**What to build:** Forward-auth support (stories 24–26). When configured, a named header (e.g. `Remote-User`) identifies the User, but only if the peer address is in the trusted-proxy list (default for Docker `172.16.0.0/12`). Unknown header Users are created on first sign-in if the Admin allowed it, otherwise refused. Access rules apply to them as to any User.

**Blocked by:** 04

**Status:** done

- [ ] The header from a trusted proxy address authenticates the User
- [ ] The same header from any other address is ignored (request treated as unauthenticated)
- [ ] Auto-creation on first sign-in works when enabled and is refused when disabled
- [ ] Header Users are subject to their Access rules
- [ ] The sign-in rate limiter (from 03) keys addresses on the client address resolved through trusted proxies, not the proxy's peer IP, and groups IPv6 addresses by /64

## Comments

- TODO (from packaging-deployment/04): the Docker image sets `LOCATE64_TRUSTED_PROXIES=172.16.0.0/12` as its default and relies on the Server reading that variable; the Server does not read it yet.
- Resolved (server/11): the Server now reads `LOCATE64_TRUSTED_PROXIES` (seed key `trusted_proxies`, comma-separated addresses and CIDR ranges). The Docker default `172.16.0.0/12` alone does not turn header auth on; that also needs `LOCATE64_TRUSTED_HEADER` (`trusted_header`). Auto-creation is `LOCATE64_TRUSTED_HEADER_AUTO_CREATE` (`trusted_header_auto_create`).
