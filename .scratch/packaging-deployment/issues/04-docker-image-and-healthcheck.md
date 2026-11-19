# 04: Docker image and `locate64 healthcheck`

**What to build:** Multi-stage Dockerfile cross-compiling musl binaries for amd64 and arm64 onto `gcr.io/distroless/static`, with image defaults `LOCATE64_TLS=off`, `LOCATE64_TRUSTED_PROXIES=172.16.0.0/12`, optional `LOCATE64_BASE_PATH`, `/config` volume, running as `nonroot` by default. Add `locate64 healthcheck [--url]` (honours base path and TLS env, exits 0/1) and use it in `HEALTHCHECK`. Document a ≥ 30 s stop timeout (stories 14–15, 17–19, 21–22).

**Blocked by:** None; external prerequisite: `.scratch/server/issues/13` (TLS, base path, graceful shutdown)

**Status:** ready-for-agent

- [ ] CI smoke test: with a read-only fixture Root and seed env, the container becomes healthy, sign-in and search work over HTTP
- [ ] `/config` contents persist across a restart
- [ ] `docker stop` exits cleanly within the timeout
- [ ] Both architectures build without emulation
- [ ] `healthcheck` exits 0 when up and 1 when not, including under a base path
