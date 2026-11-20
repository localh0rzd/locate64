# 08: Deployment documentation

**What to build:** Docs for Docker volumes and Published paths, base path hosting, trusted proxies and the trusted auth header (with a warning about exposing the port), proxy settings, the self-signed certificate (where the fingerprint is printed, how clients pin it), and a hardened bare-metal systemd unit (`DynamicUser=`, `ProtectSystem=strict`, `ReadOnlyPaths=` for Roots, `StateDirectory=`) (stories 28–29, 31–32).

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] Each listed topic has a section; commands and snippets in it are copied from the tested examples
- [ ] The systemd unit passes `systemd-analyze verify` in CI

## Comments

- The >= 30 s Docker stop-timeout documentation stays with this ticket (04 only left a note in the Dockerfile header).
