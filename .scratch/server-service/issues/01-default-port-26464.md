# 01: Default port 26464

**What to build:** A Server started without a `bind` setting listens on `127.0.0.1:26464` instead of `127.0.0.1:8080` (ADR-0014). Everything that names the old default moves with it: the built-in default and its error message, the CLI help, the Docker image (`EXPOSE` and the healthcheck), the compose and proxy examples, the systemd example, the README, `docs/deployment.md`, the smoke and proxy scripts, and the tests. A seed file or `LOCATE64_BIND` that names a port keeps that port. Add a release-note entry saying the default port moved (stories 18, 20–23).

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] The Server's settings-resolution tests assert that the default `bind` is `127.0.0.1:26464`
- [ ] An explicit `bind` or `LOCATE64_BIND` is unaffected (test)
- [ ] No reference to port 8080 is left in code, examples, scripts or docs, apart from the release note and places where 8080 is not this Server's port
- [ ] The Docker smoke script and the proxy tests pass against 26464
- [ ] The CI `systemd-unit` job still passes
- [ ] The release notes mention the new default port
