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
