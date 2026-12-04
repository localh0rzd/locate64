# 06: Windows: `serve --windows-service` and a minimal SCM backend

**What to build:** On Windows, `locate64 service install|remove|status` registers, removes and reports the Server as a Windows service named `locate64-server`, through the Service Control Manager (SCM) API. The service runs as the virtual account `NT SERVICE\locate64-server`, starts automatically, is restarted by the SCM after a failure, and has an image path of the absolute binary plus `serve --windows-service --config <seed> --data-dir <data>` (defaults under `%ProgramData%\locate64\`). The hidden `serve --windows-service` mode hands control to the SCM dispatcher and reports start-pending, running, stop-pending and stopped. A stop request or system shutdown becomes a stop source (from ticket 02) that triggers the same graceful shutdown as SIGTERM. The Server's log goes to `serve.log` in the data directory (handled like `update.log`), and start and fatal errors are also written to the Windows Event Log under a source that install registers and remove deletes. Install refuses without Administrator rights. Remove stops and deletes the service, keeps the data directory and seed file and prints their paths; status works without elevation (stories 2–4, 9–10, 43–46).

**Blocked by:** 02, 03

**Status:** ready-for-agent

- [ ] Opt-in test through the binary against the real SCM (`LOCATE64_TEST_WINDOWS_SERVICE=1`, set on the Windows CI runner), with a test-specific `--name`, temporary config and data directories and a free port: install → `/healthz` answers → status shows running → stop through the SCM → `serve.log` shows the graceful shutdown → remove → the service is gone and the data directory remains
- [ ] The test sweeps services a killed earlier run left behind, following the Windows schedule test
- [ ] A start failure appears in the Event Log
- [ ] Non-elevated install is refused with a clear message
- [ ] `--dry-run` prints the service parameters without registering anything
