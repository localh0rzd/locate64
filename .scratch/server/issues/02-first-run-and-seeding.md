# 02: First run, idempotent seeding and environment variables

**What to build:** First-run and configuration behaviour (stories 1–6, 13–16). On first run without a seeded Admin password, the Server creates the Admin and prints a one-time setup token; an endpoint lets the holder set the Admin password exactly once. Seeding from TOML is an idempotent reconcile: applying the same file twice changes nothing, and entities it defines are updated to match. Every setting has a `LOCATE64_*` environment variable. Invalid config (bad Root, unknown Transform, invalid rule) fails startup with a clear error.

**Blocked by:** 01

**Status:** done

- [x] No Admin password configured → setup token printed; setting the password works once and then the token is rejected
- [x] An Admin password from seed or env works without a setup step
- [x] Applying the same seed twice leaves state unchanged; editing a seeded entity updates it
- [x] Environment variables override or replace the seed file for each setting
- [x] Invalid config stops startup with an error naming the entity and the problem
- [x] The Admin can search every Database regardless of Access rules

## Comments

- Done. Seed file keys: `data_dir`, `bind`, `admin_password` plus core `[databases.<name>]`. Env: `LOCATE64_DATA_DIR`, `LOCATE64_BIND`, `LOCATE64_ADMIN_PASSWORD`, `LOCATE64_DATABASES`, and per Database `LOCATE64_DATABASE_<NAME>_{ROOTS,EXCLUDE,TRANSFORM,ONE_FILESYSTEM}`; empty values count as unset. `locate64 serve [--config seed.toml]` runs the Server, defaulting to `<data dir>/locate64/server`. State store has `PRAGMA user_version` migrations. "Invalid rule" validation and seeding Users, Access rules and schedules are deferred to 04 and 08 (noted there). Admin bypass of restricting rules is only trivially tested until 04.
