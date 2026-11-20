# 08: Deployment documentation

**What to build:** Docs for Docker volumes and Published paths, base path hosting, trusted proxies and the trusted auth header (with a warning about exposing the port), proxy settings, the self-signed certificate (where the fingerprint is printed, how clients pin it), and a hardened bare-metal systemd unit (`DynamicUser=`, `ProtectSystem=strict`, `ReadOnlyPaths=` for Roots, `StateDirectory=`) (stories 28–29, 31–32).

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] Each listed topic has a section; commands and snippets in it are copied from the tested examples
- [ ] The systemd unit passes `systemd-analyze verify` in CI

## Comments

- The >= 30 s Docker stop-timeout documentation stays with this ticket (04 only left a note in the Dockerfile header).

- TODO (from server/11, header auth): the proxy must always set or clear the trusted header (`LOCATE64_TRUSTED_HEADER`) on every route; otherwise a client-supplied header passes through and impersonates any User, including the Admin. When header auth is on, narrow `LOCATE64_TRUSTED_PROXIES` to the proxy's own network: the image default `172.16.0.0/12` covers every Docker bridge and the docker-proxy gateway, so clients of a published port look trusted and can forge the header and `X-Forwarded-For`. Never publish the container port directly while header auth is on. The header value `admin` maps to the Admin, and names match case-sensitively. An empty `LOCATE64_TRUSTED_PROXIES` variable counts as unset, so the seed file decides (with no file key, nobody is trusted); a whitespace-only variable or `trusted_proxies = ""` trusts nobody. In Docker the image default `172.16.0.0/12` overrides a seed-file key, so narrow the list with the variable, not the file.
- TODO (from server/11): header-authenticated unsafe requests (POST, PATCH, DELETE) must carry the `x-locate64-csrf` header with any non-empty value, as cookie sessions do. Document this for non-browser clients behind forward-auth; bearer-token requests are exempt.
