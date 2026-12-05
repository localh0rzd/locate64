# 02: The Server prints a startup summary with each setting's source

**What to build:** At startup, at info level, the Server logs one line per resolved setting, each naming where its value came from. This is what tells an admin which Server data directory a running Server uses. To do this, settings resolution (`ServerOptions::resolve_with_data_dir`) has to record each value's source (default, seed file, a named `LOCATE64_…` variable, or a named flag) next to the value.

**Blocked by:** logging/01

**Status:** ready-for-agent

Lines, in this order. Wording follows CONTEXT.md:
- `Server data directory: <path> (from <source>)`
- `Seed file: <path>`, or `Seed file: none`
- `Listening address: …`, `Base path: …` and `TLS: off|self-signed|certificate <path>, key <path>`, each with its source
- `Database <name>:` with its Roots: Scan path and Published path
- Authentication: OIDC issuer and client id, with `client secret: set|unset`; the trusted auth header's name; the trusted proxies; whether Guest access is on
- Update schedules per Database
- Content tools: the ffmpeg and SVG renderer paths, or "not found" (these lines exist already and only need consistent wording)

Secret values (client secret, passwords, any token other than the setup token) are never printed. Only `set` or `unset` is shown.

- [ ] Starting with `--data-dir X` logs `Server data directory: X (from --data-dir)`
- [ ] Starting with `LOCATE64_DATA_DIR=Y` and no flag logs `(from LOCATE64_DATA_DIR)`. With neither, `(default)`
- [ ] The source is right for the bind address, base path and TLS paths when each comes from the seed file, the environment or the default
- [ ] An OIDC `client_secret` from either the seed file or the environment never appears in the output. `client secret: set` does
- [ ] `-q` hides the summary
