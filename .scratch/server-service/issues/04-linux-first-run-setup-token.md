# 04: Linux first run: wait for the healthcheck, print the setup token

**What to build:** After starting the Service, `service install` waits until it answers `/healthz`, the way `locate64 healthcheck` does: same address, scheme, base path and certificate handling, resolved from the same seed file, with a 30-second timeout. Then it prints the Server's URL and one of three things: the one-time Admin setup token, read with `journalctl -u <unit>` from this start onwards; "the Admin is already set up" when the Admin already has a password; or the exact `journalctl` command to run when it can't find the line. On a timeout it prints the Service's last log lines and exits non-zero (stories 29–34).

**Blocked by:** 03

**Status:** ready-for-agent

- [ ] With a fake `journalctl` that prints a setup-token line, install prints the token and the URL (test)
- [ ] With an "already set up" log, install says so and prints no token (test)
- [ ] With no token line, install prints the `journalctl` command (test)
- [ ] When `/healthz` never answers, install exits non-zero within the timeout and shows the last log lines (test)
- [ ] The healthcheck honours TLS, base path and a wildcard `bind` the same way `locate64 healthcheck` does
