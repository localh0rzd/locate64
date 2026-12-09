# 02: The Server prints a startup summary with each setting's source

**What to build:** At startup, at info level, the Server logs one line per resolved setting, each naming where its value came from. This is what tells an admin which Server data directory a running Server uses. To do this, settings resolution (`ServerOptions::resolve_with_data_dir`) has to record each value's source (default, seed file, a named `LOCATE64_…` variable, or a named flag) next to the value.

**Blocked by:** logging/01

**Status:** done

Lines, in this order. Wording follows CONTEXT.md:
- `Server data directory: <path> (from <source>)`
- `Seed file: <path>`, or `Seed file: none`
- `Listening address: …`, `Base path: …` and `TLS: off|self-signed|certificate <path>, key <path>`, each with its source
- `Database <name>:` with its Roots: Scan path and Published path
- Authentication: OIDC issuer and client id, with `client secret: set|unset`; the trusted auth header's name; the trusted proxies; whether Guest access is on
- Update schedules per Database
- Content tools: the ffmpeg and SVG renderer paths, or "not found" (these lines exist already and only need consistent wording)

Secret values (client secret, passwords, any token other than the setup token) are never printed. Only `set` or `unset` is shown.

- [x] Starting with `--data-dir X` logs `Server data directory: X (from --data-dir)`
- [x] Starting with `LOCATE64_DATA_DIR=Y` and no flag logs `(from LOCATE64_DATA_DIR)`. With neither, `(default)`
- [x] The source is right for the bind address, base path and TLS paths when each comes from the seed file, the environment or the default
- [x] An OIDC `client_secret` from either the seed file or the environment never appears in the output. `client secret: set` does
- [x] `-q` hides the summary

## Comments

**2026-12-09 (orchestrator):** Done.
- Settings resolution is now `ServerOptions::resolve_from(seed_file, env, data_dir)`, and `resolve_with_data_dir` is gone. It fills `SettingSources` with a `SettingSource` (Default / SeedFile / Env / Flag) for the data dir, bind, base path, tls, tls_cert and tls_key, and the seed file's path. The type is named `SettingSource`, not `Source`, because CONTEXT.md's **Source** is where Hits come from.
- The summary is logged in two parts:
  - `summary::log_settings`, right after seed validation, gives the data dir, seed file, address, base path and TLS. A start that later fails, say on a missing certificate, still says which data directory was used.
  - `summary::log_stored` runs after `store.seed`. It gives each Database with its Roots, then Authentication (with Guest access on/off), then the Update schedules. It reads the store, so Databases, schedules and Guest access set through the API are reported as they really are, not as the seed file says.
- Only the TLS fingerprint line, printed by `tls::acceptor`, sits between the summary and the content-tool lines.
- The content tools now read `ffmpeg: <path>` / `ffmpeg: not found or not working (…)` and `SVG renderer: <path>` / `SVG renderer: not found (…)`.
- `--insecure-http` is reported as the TLS source.
- logging/01's `log filter:` debug event stays separate. Layer-by-layer resolution belongs to logging/03.
