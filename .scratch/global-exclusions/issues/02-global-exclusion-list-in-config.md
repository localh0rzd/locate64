# 02: Global exclusion list and per-Root opt-out in `config.toml`

**What to build:** A top-level `exclude = [...]` in `config.toml` that applies to every Root of every Database, plus a per-Root `global_exclude` boolean (default `true`). When it is `false`, the Root uses only its own Exclusions. The Root's effective matcher combines both lists and is compiled with the function from 01. Invalid patterns in the global list are a `ConfigError` that names the pattern and says it is in the global list. Update `config.toml` examples and docs.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] A global pattern excludes paths in every Root of every Database
- [ ] Global and Root patterns both apply to a Root
- [ ] `global_exclude = false` on a Root ignores the global list but keeps the Root's own patterns
- [ ] Omitting `global_exclude` means `true`
- [ ] An invalid global pattern fails `Config::parse` with an error naming it
- [ ] Tested through `Config::parse` and Update → search
