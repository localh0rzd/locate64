# 01: Default port 26464

**What to build:** A Server started without a `bind` setting listens on `127.0.0.1:26464` instead of `127.0.0.1:8080` (ADR-0014). Everything that names the old default moves with it: the built-in default and its error message, the CLI help, the Docker image (`EXPOSE` and the healthcheck), the compose and proxy examples, the systemd example, the README, `docs/deployment.md`, the smoke and proxy scripts, and the tests. A seed file or `LOCATE64_BIND` that names a port keeps that port. Add a release-note entry saying the default port moved (stories 18, 20–23).

**Blocked by:** None (can start immediately)

**Status:** done

- [x] The Server's settings-resolution tests assert that the default `bind` is `127.0.0.1:26464`
- [x] An explicit `bind` or `LOCATE64_BIND` is unaffected (test)
- [x] No reference to port 8080 is left in code, examples, scripts or docs, apart from the release note and places where 8080 is not this Server's port
- [x] The Docker smoke script and the proxy tests pass against 26464
- [x] The CI `systemd-unit` job still passes
- [x] The release notes mention the new default port

## Comments

- Implementer (Windows): default `bind` and its error message in `seed.rs` now 26464; tests `the_default_bind_is_loopback_port_26464`, `an_explicit_bind_keeps_its_port` and the bad-bind message check in `crates/locate64-server/tests/first_run.rs`. Dockerfile, examples, README, deployment.md, smoke and proxy scripts, CLI help moved to 26464. Release note: carried in a new `CHANGELOG.md` under `## Unreleased` (docs/deployment.md "Releases" says the tagger copies it into the release notes); the workflow is unchanged. Left at 8080 on purpose: the proxy examples' `LOCATE64_PROXY_PORT` default (the proxy's published port, not the Server's) and the GUI tests' `nas:8080` fixtures (a remote host). Not run here (Linux/Docker only): Docker smoke script, proxy tests, CI `systemd-unit` job, so those two checkboxes stay unticked.
- 2026-12-05, orchestrator (Linux, Ubuntu x86_64): `scripts/verify-systemd-unit.sh` (what the CI `systemd-unit` job runs) passes. The Docker smoke and proxy tests are still to run (they need a fresh image build).
- 2026-12-05, orchestrator (Linux): rebuilt `locate64:smoke` and `locate64:smoke-ffmpeg` (amd64) from this tree; the image exposes 26464 and its healthcheck passes. `scripts/docker-smoke.sh`, `scripts/docker-smoke-ffmpeg.sh` and `scripts/proxy-tests.sh` (Traefik, Caddy, nginx) all pass. Closed.
