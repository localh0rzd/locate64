# 08: Deployment documentation

**What to build:** Docs for Docker volumes and Published paths, base path hosting, trusted proxies and the trusted auth header (with a warning about exposing the port), proxy settings, the self-signed certificate (where the fingerprint is printed, how clients pin it), and a hardened bare-metal systemd unit (`DynamicUser=`, `ProtectSystem=strict`, `ReadOnlyPaths=` for Roots, `StateDirectory=`) (stories 28–29, 31–32).

**Blocked by:** 07

**Status:** done

- [x] Each listed topic has a section; commands and snippets in it are copied from the tested examples
- [x] The systemd unit passes `systemd-analyze verify` in CI

## Comments

- The >= 30 s Docker stop-timeout documentation stays with this ticket (04 only left a note in the Dockerfile header).

- TODO (from server/11, header auth): the proxy must always set or clear the trusted header (`LOCATE64_TRUSTED_HEADER`) on every route; otherwise a client-supplied header passes through and impersonates any User, including the Admin. When header auth is on, narrow `LOCATE64_TRUSTED_PROXIES` to the proxy's own network: the image default `172.16.0.0/12` covers every Docker bridge and the docker-proxy gateway, so clients of a published port look trusted and can forge the header and `X-Forwarded-For`. Never publish the container port directly while header auth is on. The header value `admin` maps to the Admin, and names match case-sensitively. An empty `LOCATE64_TRUSTED_PROXIES` variable counts as unset, so the seed file decides (with no file key, nobody is trusted); a whitespace-only variable or `trusted_proxies = ""` trusts nobody. In Docker the image default `172.16.0.0/12` overrides a seed-file key, so narrow the list with the variable, not the file.
- TODO (from server/11): header-authenticated unsafe requests (POST, PATCH, DELETE) must carry the `x-locate64-csrf` header with any non-empty value, as cookie sessions do. Document this for non-browser clients behind forward-auth; bearer-token requests are exempt.
- TODO (from server/12, OIDC): document the OIDC settings (`LOCATE64_OIDC_*`). The redirect URL to register with the provider is `<external URL><base path>/api/v1/oidc/callback` (or the full `LOCATE64_OIDC_REDIRECT_URL`). Only RS256-signed ID tokens are accepted. A provider behind a private CA needs `LOCATE64_OIDC_CA_FILE` (PEM, mounted into the container; the image has no system CA bundle). The issuer and every endpoint it announces must be https unless on a loopback host or `LOCATE64_OIDC_ALLOW_HTTP` is set. Claim choice: `sub` (default) or a verified `email` are safe; `preferred_username` only where users cannot choose it. With the Server run as `--insecure-http` behind a TLS-terminating proxy, the session cookie and the short-lived OIDC binding cookie lack `Secure` (the Server cannot see the HTTPS), as with the built-in sign-in.
- TODO (from server/12, OIDC, more): the global cap on pending logins means an attacker with many source addresses can make `GET /api/v1/oidc/login` answer 429 (password sign-in is unaffected). Do not share the Server's cookie domain with untrusted subdomains: the OIDC binding cookie cannot use the `__Host-` prefix (its path is the callback route), so a sibling subdomain could set it.
- Done (2026-12-01): `docs/deployment.md` (Docker, stop timeout, Databases/Roots/Published paths, base path, reverse proxy, trusted proxies and header auth, CSRF header, OIDC, self-signed certificate, systemd) and `examples/systemd/locate64-server.service`, checked by `scripts/verify-systemd-unit.sh` in the CI `systemd-unit` job. TLS files under `DynamicUser=` go through `LoadCredential=`. `SystemCallFilter`/`MemoryDenyWriteExecute` are left out until checked against ffmpeg; the base-path-through-a-proxy statement comes from the router code, not a test.
