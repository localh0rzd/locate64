# 02: First run, idempotent seeding and environment variables

**What to build:** First-run and configuration behaviour (stories 1–6, 13–16). On first run without a seeded Admin password, the Server creates the Admin and prints a one-time setup token; an endpoint lets the holder set the Admin password exactly once. Seeding from TOML is an idempotent reconcile: applying the same file twice changes nothing, and entities it defines are updated to match. Every setting has a `LOCATE64_*` environment variable. Invalid config (bad Root, unknown Transform, invalid rule) fails startup with a clear error.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] No Admin password configured → setup token printed; setting the password works once and then the token is rejected
- [ ] An Admin password from seed or env works without a setup step
- [ ] Applying the same seed twice leaves state unchanged; editing a seeded entity updates it
- [ ] Environment variables override or replace the seed file for each setting
- [ ] Invalid config stops startup with an error naming the entity and the problem
- [ ] The Admin can search every Database regardless of Access rules
