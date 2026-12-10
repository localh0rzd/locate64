# 13: Servers signed in to or removed after startup work without a restart

**What to build:** Signing in to a Server, Continue as guest, signing out or removing a Server updates the running app: its Sources (via `ServerSearcher` add/remove), update watcher and targets, sync services, account Saved searches and TLS pin (no longer captured once at startup; the OnceLocks in `update_host.rs` and `sync_host.rs` give way to services that can add and drop Servers). A Server signed in at startup with nothing marked synced has no sync service yet (`start_sync_services` skips it), so its first mark (picked up live by ticket 12 only for Servers that have a service) needs one created on the config change. A Server unreachable at startup lists all its Databases once it answers. As a fallback the window rechecks each Server's Databases on focus and every 60 s. See spec, Live state.

**Blocked by:** 12

**Status:** ready-for-agent

- [ ] GUI tests against a test Server: sign in after start → its Databases show and search; remove → they go; Server down at start then up → all its Databases show
- [ ] A changed TLS pin is used by the next request without a restart
- [ ] Hand check against a running Server
- [ ] A Server signed in with no Database marked synced: marking one in Settings or the config file starts its sync service without a restart
