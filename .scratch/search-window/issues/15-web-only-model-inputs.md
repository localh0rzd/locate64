# 15: Web-only behaviour: search locally, metered connections, header

**What to build:** For the web platform input, the model exposes a header (Server name, User menu with API tokens, account Saved searches, sign out, and a language picker) and a per-Database "search locally" toggle. Turning it on first shows the Export size and asks for confirmation before emitting a sync command. With a metered-connection input, sync is never started automatically. Once a Database is synced, it switches to as-you-type local search like native.

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] "Search locally" shows Export size and only emits a sync command after confirmation
- [ ] A metered connection never produces an automatic sync command
- [ ] After sync, that Database uses the ~150 ms local debounce path
- [ ] Header items are present for web and absent for native (where they live in each Server's ⋯ menu)
