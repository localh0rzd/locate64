# 13: Servers signed in to or removed after startup work without a restart

**What to build:** Signing in to a Server, Continue as guest, signing out or removing a Server updates the running app: its Sources (via `ServerSearcher` add/remove), update watcher and targets, sync coordinators, account Saved searches and TLS pin (no longer captured once at startup; the OnceLocks in `update_host.rs` and `sync_host.rs` give way to services that can add and drop Servers). A Server signed in at startup with nothing marked synced has no sync coordinator yet (`start_sync_services` skips it), so its first mark (picked up live by ticket 12 only for Servers that have a service) needs a coordinator created on the config change. A Server unreachable at startup lists all its Databases once it answers. As a fallback the window rechecks each Server's Databases on focus and every 60 s. See spec, Live state.

**Blocked by:** 12

**Status:** done

- [x] GUI tests against a test Server: sign in after start → its Databases show and search; remove → they go; Server down at start then up → all its Databases show
- [x] A changed TLS pin is used by the next request without a restart
- [x] Hand check against a running Server
- [x] A Server signed in with no Database marked synced: marking one in Settings or the config file starts its sync coordinator without a restart

## Comments

- Server side: `ServerSearcher::apply_config` (kept Servers by URL and token; a new or re-signed-in one is asked for its Databases, a gone one dropped), `refresh_databases` now clears "unreachable" so a Server down at start lists all its Databases once it answers (the window's `Answered` for an unreachable Server triggers the read). One shared `Arc<HttpTransport>` with `set_pins` (the OnceLock-style capture is gone); `LiveConfig` reports `servers` and `pins`. `UpdateService::set_servers` adds and ends per-Server watchers; `sync_host::follow_servers` creates, keeps and retires sync coordinators (the `SERVICES` OnceLock is a replaceable slot; a retired one never installs, attaches or announces, and its transfer fails at its next request or when one that was running is answered, so it writes nothing; the only gap is the instant between the last answer and the write, which core's `sync_stored` offers no hook for), including the first mark under a Server that had none.
- Fallback: a 60 s timer and a new `window-focus-gained` callback in `main.slint` read every Server's Databases again.
- A removed Server (or one switched to guest) gets an empty `SavedSearchesLoaded` for its account store, before `ServerDatabasesChanged`. `LiveConfig::changed` decides what to follow (`Follow`, with a pending flag for a config that does not parse); `Probes` runs the Server probes one at a time on the newest parsed config (tested: sign-in then a first mark before the probe returns); a Server down with nothing marked is kept (no Sources) and listed once it answers (retried on focus and the 60 s tick). A strict parse failure keeps the Server change pending for the next valid text.
- An account Saved searches answer carries the connection that gave it (`ServerSearcher::saved_searches_of` -> `ConnId`); the host drops it on the UI thread unless `keeps_account` (same, non-guest connection still kept). A user with no Databases keeps their Saved searches (core model has no rule dropping them). `reload_account_searches` is the one place that loads or empties an account's list; a Server that was down and answers again reloads it. `connections()` returns `KeptConnection{url, token, username}`; `follow_servers` skips a Server whose config user differs from its kept connection: it retires that Server's current coordinator at once and creates the new one when its probe lands. `apply_config` keeps a connection only when token and username both match; a listed non-guest Server's account list is emptied first, then loaded.
- Not tested: the `main.rs` wiring (the thread hand-over, empty Saved searches dispatch, focus debounce); covered by the hand check.
- Hand check pending: against a running Server, sign in / continue as guest / sign out / remove in Settings, stop and start the Server, edit a TLS pin and a first synced mark by hand; also focus-triggered refresh (untested outside the build).

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed against running Servers: Databases created and removed on the Server appear and go within 2 s; a stopped Server shows red with its Synced index searched, and recovers; a wrong TLS pin in the file is refused and the right one works again; sign in, continue as guest, sign out and remove in Settings change the Sources at once; a first synced mark by hand syncs. "Sync now" needs a restart after marking: 18. The focus refresh could not be told apart from the 2 s poll. Done.
