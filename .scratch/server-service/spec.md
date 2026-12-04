# Spec: The Server as a Service

Status: ready-for-agent

Vocabulary follows CONTEXT.md (**Server**, **Service**, **Root**, **Database**, **Update**, **User**, Admin). The default port follows ADR-0014. The Server spec (`.scratch/server/`) owns the Server's runtime (settings resolution, TLS, `/healthz`, the setup token, graceful shutdown). The packaging-deployment spec owns `locate64 schedule`, the Docker image, the examples and the deployment docs; this spec changes some of those, as listed. That spec's non-goal "a Windows service or system-wide daemon for local Updates" is about local Updates and still holds: a Service is a Server, not a timer for `locate64 update`.

Roadmap: after milestone 6 (MVP).

## Problem Statement

On a Linux box I can run the Server under systemd, but only by copying the example unit from the docs, editing paths and Roots by hand and working out where the settings go. On Windows I can't run it unattended at all: `locate64 serve` lives in a console window, stops when I sign out, and has nowhere to log when no console is attached. I want the Server to start at boot and stop cleanly with the machine on both systems, installed with one command. By default it should be reachable only from this machine, on a port that won't clash with whatever dev server I already have on 8080.

## Solution

- **`locate64 service install|remove|status`**: a CLI subcommand, shaped like `locate64 schedule`, that registers the Server as a Service. On Linux it writes and enables a hardened systemd system unit. On Windows it registers a Windows service with the Service Control Manager (SCM) that runs as the virtual account `NT SERVICE\locate64-server`. Both need root or Administrator rights.
- **One settings file:** the Service reads `seed.toml` and nothing else (`/etc/locate64/seed.toml` on Linux, `%ProgramData%\locate64\seed.toml` on Windows). Install creates a starter seed file when there is none. The data directory is `/var/lib/locate64` on Linux and `%ProgramData%\locate64\` on Windows, readable only by the Service account (plus SYSTEM and Administrators on Windows).
- **Localhost by default, on a new port:** the Server's built-in default `bind` becomes `127.0.0.1:26464` everywhere (ADR-0014). Limiting a Service to this machine means a loopback `bind`, and that is also the default.
- **First run:** install starts the Service, waits until it answers its healthcheck and prints the one-time Admin setup token from the Service's log.
- **Windows runtime:** `serve` can run under the SCM. It stops gracefully on a stop or system shutdown request, logs to `serve.log` in the data directory, and writes start and fatal-error events to the Windows Event Log.

## User Stories

### Installing

1. As a Linux admin, I want `sudo locate64 service install`, so that the Server runs at boot without me writing a systemd unit.
2. As a Windows admin, I want `locate64 service install` from an elevated prompt, so that the Server runs at boot without `sc.exe` or NSSM.
3. As an admin, I want install to start the Service immediately and enable it at boot, so that one command leaves a running Server.
4. As an admin, I want install to fail with a clear message when it isn't run as root or Administrator, so that I know to elevate instead of reading a permission error from systemd or the SCM.
5. As an admin, I want `--dry-run` to print the unit or service definition and the starter seed file without writing or registering anything, so that I can review it first.
6. As a Linux admin, I want the unit to use the same hardening as the documented example (`DynamicUser=`, `ProtectSystem=strict`, `StateDirectory=` with mode 0700, `UMask=0077`, no capabilities, and the rest), so that installing by command is as safe as installing by hand.
7. As a Linux admin, I want the unit's `ExecStart` to point at the absolute path of the binary I ran, so that the Service runs the version I just installed.
8. As an admin, I want install to refuse when the Service account cannot read and execute the binary (for example a binary under my home directory or a per-user Scoop folder), naming the path and suggesting a machine-wide location, so that the Service doesn't fail at boot for a reason I can't see.
9. As a Windows admin, I want the service named `locate64-server` (the same name as the Linux unit), set to start automatically and restarted by the SCM after a failure, so that it behaves like `Restart=on-failure` on Linux.
10. As a Windows admin, I want the Service to run as `NT SERVICE\locate64-server`, so that it has no more rights than it needs and I can grant it read access to Roots by name.

### Settings and data

11. As an admin, I want all of the Service's settings in one `seed.toml`, so that there is exactly one place to edit.
12. As an admin, I want install to create a starter seed file with the chosen `bind` and no Databases when none exists, so that the Service starts and I add Databases afterwards.
13. As an admin, I want install to leave an existing seed file untouched, so that reinstalling never loses my settings.
14. As an admin, I want `--bind` with an existing seed file to be refused, with a message pointing at the seed file's `bind`, so that a flag never silently disagrees with the file.
15. As an admin, I want `--config` and `--data-dir` to override the default locations, so that I can keep the Service's files elsewhere.
16. As an admin, I want the seed file and the data directory readable only by the Service account (and on Windows also SYSTEM and Administrators), so that OIDC secrets, the user store and the TLS private key stay private.
17. As a Windows admin, I want install to remove the inherited read access for Users on `%ProgramData%\locate64\`, so that other accounts on the machine can't read it.

### Localhost and the port

18. As an admin, I want the Service to listen on `127.0.0.1:26464` by default, so that only this machine can reach it until I decide otherwise.
19. As an admin, I want `--bind 0.0.0.0:26464` (or any address) at install time, so that I can open the Service to my LAN when I mean to.
20. As a developer, I want the default port not to be 8080, so that the Server doesn't clash with the dev server I already run.
21. As a Docker user, I want the image, its healthcheck and the compose and proxy examples to use 26464 too, so that the documented port and the real one agree.
22. As an existing user with an explicit `bind`, I want nothing to change, so that the new default doesn't move my Server.
23. As an existing user who relied on the old default, I want the release notes to say the port moved, so that I know why my bookmark broke.

### Roots

24. As a Linux admin, I want the Service to be able to read Roots that an Admin adds later in the web settings, so that I don't have to reinstall when Roots change.
25. As a Linux admin, I want `--group <name>` to give the Service a supplementary group, so that it can read a private tree that group can read.
26. As a Linux admin, I want home directories visible to the Service read-only (`ProtectHome=read-only`), so that a Root under `/home` works when its file permissions allow.
27. As a Windows admin, I want to grant `NT SERVICE\locate64-server` read access to a private folder, so that it can be a Root.
28. As an admin, I want a Root the Service cannot read to show up as an Update error naming the path, so that I know which permission to fix.

### First run

29. As an admin, I want install to wait until the Service answers its healthcheck, so that "installed" means "running".
30. As an admin, I want install to print the one-time Admin setup token from the Service's log, so that I can set the Admin password without digging through the journal or a log file.
31. As an admin, I want install to print the exact `journalctl` command or `serve.log` path when it can't find the token, so that I can still get it.
32. As an admin, I want install to say so when the Admin already has a password, so that I'm not left waiting for a token that will never come.
33. As an admin, I want install to fail with the Service's last log lines when it doesn't come up in time, so that I see why it failed to start.
34. As an admin, I want install to print the Server's URL (scheme, address, port and base path), so that I know where to open it.

### Reinstalling and upgrading

35. As an admin, I want running install again to rewrite the unit or service definition from the new flags and restart the Service, so that changing a flag is just running it again.
36. As an admin, I want reinstalling after replacing the binary to be the upgrade path, so that upgrading is one command.
37. As an admin, I want reinstall to report what changed in the definition, so that I can see what it did.

### Status and removal

38. As an admin, I want `locate64 service status` to show whether the Service is installed, whether it is running and enabled at boot, its URL, the binary, the seed file and the data directory, so that I can check it at a glance.
39. As an admin, I want `status` to work without elevation where the OS allows it, so that checking doesn't need root.
40. As an admin, I want `locate64 service remove` to stop and unregister the Service, so that uninstalling is one command.
41. As an admin, I want remove to keep the data directory and the seed file and print their paths, so that I don't lose my Indexes and users by accident and know what to delete by hand.
42. As an admin, I want remove to be a no-op when nothing is installed, so that scripts can call it safely.

### Running under the SCM

43. As a Windows admin, I want stopping the Service (from `services.msc`, `sc stop` or a system shutdown) to let requests and Updates finish within the shutdown grace, as SIGTERM does on Linux, so that a stop never leaves a half-written Index.
44. As a Windows admin, I want the Service to report start-pending, running, stop-pending and stopped to the SCM, so that `services.msc` shows the truth.
45. As a Windows admin, I want the Server's messages in `serve.log` in the data directory, so that I can read what a Service without a console printed.
46. As a Windows admin, I want start and fatal-error messages in the Windows Event Log, so that a failure shown in `services.msc` has an explanation in Event Viewer.
47. As a Linux admin, I want the Server's messages in the systemd journal, so that `journalctl -u` shows them.

### Docs

48. As an admin, I want the deployment docs to describe `locate64 service` first and the hand-written unit second, with the same layout (`seed.toml`, `/var/lib/locate64`), so that the docs and the command agree.
49. As a Windows admin, I want the docs to cover granting `NT SERVICE\locate64-server` access to a Root and where `serve.log` lives, so that I can operate the Service.

## Implementation Decisions

- **New CLI subcommand `service`** with actions `install`, `remove` and `status`, beside `schedule`. Install flags: `--bind`, `--config`, `--data-dir`, `--group` (Linux only), `--dry-run`. Hidden test flags: `--root DIR` (prefixes every path the command writes or reads: `/etc`, the unit directory, the state directory and the Windows `%ProgramData%` folder) and `--name` (the unit or service name, so a test never touches a real Service). This follows `schedule`'s hidden `--home` and `--backend`.
- **Backend trait like `Scheduler`:** one backend per OS service manager with `render` (the `(path, contents)` pairs and registration parameters `install` would create), `install`, `remove` and `status`, under the same contract: `install` writes exactly what `render` returns, so `--dry-run` shows what `install` creates. Two backends: systemd (Linux) and SCM (Windows). Elsewhere `service` fails with "not supported on this platform".
- **systemd backend:** writes a system unit (named `locate64-server.service`, matching the existing example and its `LoadCredential=` paths) to the system unit directory, runs `systemctl daemon-reload`, then `enable --now` (or `restart` on reinstall). The unit is rendered from the hardened example with these changes: `ExecStart` is the absolute binary path plus `serve --config <seed> --data-dir <data>`; the `EnvironmentFile=` and `ReadOnlyPaths=` lines are dropped; `ProtectHome=read-only` replaces `ProtectHome=yes`; `SupplementaryGroups=` is added when `--group` is given. The commented `LoadCredential=` TLS lines stay as guidance.
  - **Amendment (03):** the seed file is root-only, so the unit passes it as a credential: `LoadCredential=seed.toml:<seed>` and `ExecStart=<exe> serve --config %d/seed.toml --data-dir <data>`. `--data-dir` must be below `/var/lib/` (rendered as `StateDirectory=<relative path>`); other values are refused. The unit also drops `Environment=LOCATE64_DATA_DIR=`. It requires systemd 248 or newer (`%d` in `ExecStart=`); ticket 08's docs must say so. `status` reads the binary, seed file and data directory from the installed definition (the unit file, or the SCM image path for ticket 06), not from the service manager's live state.
- **SCM backend:** registers the service through the SCM API with start type automatic, account `NT SERVICE\locate64-server`, recovery actions to restart on failure, and an image path of the absolute binary plus `serve --windows-service --config <seed> --data-dir <data>`. Install sets the ACLs on the data directory and the seed file (`NT SERVICE\locate64-server`, SYSTEM, Administrators; inheritance from `%ProgramData%` removed) and registers an Event Log source for the Service.
  - **Amendment (06):** the ACL and starter-seed work was done in ticket 06, not 07 (the default seed and the data directory share `%ProgramData%\locate64`, so `serve.log` with the setup token and the user store would otherwise be readable by Users). Install checks that an existing data directory or seed file is owned by Administrators or SYSTEM (a non-admin could have created it) and refuses otherwise, then sets owner Administrators and a protected DACL: the data directory gives `NT SERVICE\<name>` modify, the seed file and a seed directory that install creates give it read, SYSTEM and Administrators full control on all. A seed directory that already exists elsewhere is left alone (only the file is protected). `--dry-run` prints these access rules and the starter seed. The service also gets a pre-shutdown timeout of the shutdown grace plus 20 s, and accepts stop, pre-shutdown and shutdown requests. The binary readability check and the first-run output stay in ticket 07. Install also refuses reparse points (junctions, symbolic links) on the data directory, the seed file and their ancestors, a seed file with more than one hard link, and anything below a pre-existing data directory that is a reparse point or has an untrusted owner (trusted: Administrators, SYSTEM, the Service's account and the installing user); it creates the Service demand-start and switches it to automatic only after the access rights and the starter seed have succeeded (a failed fresh install deletes the Service). The pre-shutdown timeout is set from `shutdown_grace_seconds` at install time, so a change to that setting reaches it only after a reinstall (the starter seed says so). Entries inside an adopted data directory that carry their own explicit or protected DACL keep it; install does not refuse them.
- **`serve --windows-service` (hidden):** hands control to the SCM dispatcher, reports the service states, and maps stop and system-shutdown requests to the same graceful shutdown that SIGTERM and Ctrl-C trigger today. In this mode the Server's operational log (the setup token and other messages that now go to stderr) goes to `serve.log` in the data directory, handled the same way as the existing `update.log`, and start and fatal errors also go to the Event Log. The stop-signal wait in `serve` becomes one stop source among several, rather than a function per platform.
- **Binary readability check:** before registering, install checks that the Service account can read and execute the binary. On Linux that means the dynamic user, which can read only what "other" may read, plus `--group`. On Windows it means `NT SERVICE\locate64-server` or the Users group. If the check fails, install refuses and names the path.
- **Starter seed file:** created only when the seed file is missing. It contains `bind` (from `--bind` or the default) and comments pointing at the documented settings, and has mode 0600 or the Windows ACL. `--bind` with an existing seed file is an error. Settings resolution is unchanged: environment variables still override the seed file, and the Service definition sets none.
- **First-run wait:** after starting, install polls the Server's `/healthz` the way `locate64 healthcheck` does: same address, scheme, base path and certificate handling, resolved from the same seed file. The timeout is 30 seconds. Then it reads the setup-token line from the Service's log since that start (on Linux `journalctl -u <unit>`, on Windows `serve.log`). If the Admin already has a password, it says so instead. On a timeout it prints the last log lines and exits non-zero.
  - **Amendment (04):** the Server logs `Admin password is already set; no setup step needed` when the Admin has a password, which is how "already set up" is read from the log. The journal can lag behind `/healthz`, so a log without either line is re-read for up to 2 s. A hidden `install --wait-seconds N` (default 30; 0 skips the whole first-run step) sets the timeout, for tests.
  - **Amendment (05):** a hidden `install --check-binary PATH` makes the binary readability check examine PATH instead of the running binary, so tests don't depend on where cargo put it. It is accepted only together with `--root` (refused otherwise), so it cannot skip the check on a real install. `--group` renders `SupplementaryGroups=` and is refused on the Windows backend.
- **Default port:** the built-in `bind` default becomes `127.0.0.1:26464` (ADR-0014). The same change applies to the Dockerfile (`EXPOSE` and the healthcheck), every compose and proxy example, the systemd example, the docs, the README, the smoke and proxy scripts and the tests that name 8080.
- **Status:** on Linux it uses `systemctl show` for the fields; on Windows, the SCM query API. It reports installed or not, running or stopped, enabled at boot, URL, binary, seed file and data directory. It doesn't need elevation where the OS lets a normal user query.
- **Remove:** stops, disables and deletes the unit (then `daemon-reload`), or stops and deletes the Windows service and its Event Log source. It keeps the data directory and seed file and prints both paths. If nothing is installed it does nothing and exits 0.
- **Docs:** `docs/deployment.md` gains a "Run as a Service" section for both OSes, puts `locate64 service install` ahead of the hand-written unit, and moves the example unit to the `seed.toml` layout. That section also covers granting a Root to `NT SERVICE\locate64-server` and `--group` on Linux.

## Testing Decisions

- **Good tests here exercise the `locate64` binary from outside.** They check the files it writes (contents and mode), the OS commands it calls, and what it prints, never internal functions. This is the seam `tests/schedule.rs` already uses.
- **CLI tests on Linux (main seam):** `locate64 service` with `--root` and `--name` pointed at temporary directories, and a fake `systemctl` and `journalctl` first on `PATH`. The fakes record their arguments, answer `show`, and print a setup-token line or the "already set up" case. A local `/healthz` stub or a real `serve` stands in for the healthcheck. Cases:
  - `--dry-run` writes nothing and prints the unit and the starter seed;
  - install writes the unit, creates the seed file at 0600 and calls `daemon-reload` and `enable --now`;
  - the setup token is printed, and the fallback hint is printed when no token is found;
  - `--group` adds `SupplementaryGroups=`;
  - `--bind` with an existing seed file fails;
  - a second install rewrites the unit, keeps the seed file, restarts the Service and reports the change;
  - a binary in an unreadable location is refused;
  - non-root is refused (via an injected "is elevated" answer, or by running as a non-root user in CI);
  - `remove` keeps the data and seed file, prints their paths and is a no-op the second time;
  - `status` prints the fields.
- **Rendered unit verification:** the existing CI `systemd-unit` job also runs `systemd-analyze verify` on the unit that `service install --dry-run` renders, not only on the hand-written example.
- **Windows SCM test, opt-in with `LOCATE64_TEST_WINDOWS_SERVICE=1` and set on the Windows CI runner (which has Administrator rights):** with a test-specific `--name`, a temporary `--config` and `--data-dir`, and a free port, it runs:
  - install, the Service answering `/healthz` and the setup token printed;
  - `status` showing it running;
  - `icacls` showing the data directory restricted to the Service account, SYSTEM and Administrators;
  - a graceful stop through the SCM, with `serve.log` showing the shutdown message;
  - `remove`, after which the service is gone and the data directory is still there.

  It sweeps leftovers from an earlier killed run first, following `tests/schedule_windows.rs`.
- **Default port:** the Server's settings-resolution tests assert the new default. The Docker smoke script and the proxy tests run against 26464.
- **No real systemd system test:** installing a system unit needs root and changes the CI machine. The fake-`systemctl` tests plus `systemd-analyze verify` cover the Linux side.

## Out of Scope

- launchd (macOS) and FreeBSD rc.d Services.
- A GUI, installer or Settings-window offer to install the Service. The CLI is the only entry point.
- A `--purge` option on remove.
- A separate "local only" switch that overrides `bind`, or rejecting non-loopback peers behind a proxy.
- Running a Service as the installing user (a systemd user unit, or a Windows service under the user's own account).
- Writing `ReadOnlyPaths=` per Root from the seed file.
- A Windows service or system timer for local Updates (`locate64 schedule` stays per-user).
- Log rotation beyond what `update.log` already gets.

## Further Notes

- Both the Linux unit and the Windows service are named `locate64-server`, after the existing example and docs. On Windows the virtual account follows from the service name: `NT SERVICE\locate64-server`.
- The binary-readability check (story 8) was not discussed during the grilling. It was added here because `DynamicUser=` and `NT SERVICE\locate64-server` cannot read most per-user install locations, so without it install would succeed and the Service would fail at boot.
- Story 14 (refuse `--bind` with an existing seed file) follows from "settings live only in `seed.toml`" and "install leaves an existing seed file alone".
- The default-port change touches the packaging-deployment and server areas but has no ticket there. It belongs to this feature and should be a ticket of its own, because it is independent of the Service work.
