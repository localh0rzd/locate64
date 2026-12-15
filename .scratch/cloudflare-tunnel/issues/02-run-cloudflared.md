# 02: Server: start, watch and stop cloudflared

**What to build:** With a tunnel token set, the Server runs cloudflared as spec "cloudflared" says, found through `LOCATE64_CLOUDFLARED_PATH`. It keeps one status value that ticket 05 will show. First find out how the status "connected" can be read from a current cloudflared (its JSON log, or the metrics port bound to loopback) and write the answer under Comments. Ask before downloading the program for that. See stories 1, 3, 4 and 5.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] The child's command line has no token; its environment has the token and only what it needs to run, none of the Server's other secrets
- [ ] Self-update is off
- [ ] Without an Admin password nothing starts and the log says why; setting the password starts it with no restart
- [ ] A missing program or an exit is logged as an error, the Server goes on serving, and it retries after 1 s doubling to 5 min, reset after 10 min of running
- [ ] On shutdown the child gets a stop signal, then is killed at the end of the grace; requests in progress through the Tunnel get the grace too
- [ ] The child does not survive a killed Server on Linux and Windows
- [ ] cloudflared's warnings and errors reach the Server's log; the token never does
- [ ] Tests use a stand-in program, with the injectable clock for the delays
- [ ] The variable is in `docs/environment.md`

## Comments

### 2026-12-15: how to see "connected" (research from docs and source, no download)

Read without downloading cloudflared (the ticket says to ask first, and the user was away):

- **Use the metrics server's `/ready`.** `metrics/metrics.go` registers `/ready` next to `/metrics` and `/healthcheck`. `metrics/readiness.go` answers **200** when at least one edge connection is active, else **503**. The JSON body is `{"status": <code>, "readyConnections": <n>, "connectorId": "<uuid>"}`. `/healthcheck` always says `OK` and only shows that the process is alive. Sources: https://github.com/cloudflare/cloudflared/blob/master/metrics/readiness.go and https://github.com/cloudflare/cloudflared/blob/master/metrics/metrics.go
- **Address.** `--metrics <IP:PORT>` (env `TUNNEL_METRICS`). An explicit address is bound as given, with no fallback to 20241–20245. The Server picks a free loopback port itself (bind `127.0.0.1:0`, read it, close it) and passes `--metrics 127.0.0.1:<port>`, so no log parsing is needed. If that port is taken in the meantime, cloudflared fails, and the normal retry covers it. Source: https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/monitor-tunnels/metrics/
- **Mapping.** `connecting` until `/ready` gives 200 with `readyConnections >= 1`. Then `connected`. Back to `connecting` on 503 while the child runs. Poll every few seconds.
- **JSON logs.** `--output json` (env `TUNNEL_LOG_OUTPUT`) needs 2025.6.1 or later. Each line is one JSON object with a `level`. The text of the "Registered tunnel connection" line was not checked, so status comes from `/ready`, not from the log.
- **Flags.** `tunnel --no-autoupdate --metrics 127.0.0.1:<port> --output json run`, with the token in env `TUNNEL_TOKEN`, never on the command line. On SIGTERM cloudflared drains requests for `--grace-period` (default 30 s), and a second SIGTERM ends the wait. Source: https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/configure-tunnels/cloudflared-parameters/run-parameters/
- **Latest release.** 2026.12.0. Its release notes list SHA-256 values (for ticket 06): `cloudflared-linux-amd64` `55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef`, `cloudflared-linux-arm64` `113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373`. Licence: Apache-2.0.
- **Open.** The `/ready` behaviour was read from `master`, not from a binary. Ticket 06's image test, or ticket 09, confirms it against the pinned version.
