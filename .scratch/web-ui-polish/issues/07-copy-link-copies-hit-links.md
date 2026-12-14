# 07: Copy link copies Hit links (web)

**What to build:** In the web UI, Copy link (context menu, Action bar and Preview) copies a Hit link for each selected Hit, one per line: `<origin>/open?db=…&path=…`, percent-encoded, where origin is the Public URL if set, else the browser's address with the app's base path. It no longer copies `locate64://` links (`locateLink` is no longer used for copying). The core's `CopyLink` command carries what the host needs to build the link; the host only formats and copies it through the helper from 02. See spec, Hit link.

**Blocked by:** 02, 05, 06

**Status:** done

- [x] Tests: with and without a Public URL, behind a base path, several Hits, awkward characters in the path
- [x] A copied link opened in another browser lands on the Hit (06)
- [x] Works from the context menu, the Action bar and the Preview

## Comments

- 2026-12-10, orchestrator: built. Web Copy link copies `<origin>/open?db=..&path=..` per selected Hit (Public URL from `/api/v1/version`, cached in `PublicUrlCache`, refreshed on `config_changed`/settings and on event-stream reopen; else the base address). Wasm round-trip test pins that core `HitLink::parse` reads the links back. Hand check pending: paste a copied link into another browser and land on the Hit.

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed: a link copied in one browser, opened in a fresh profile, asks to sign in and then shows exactly that Hit, selected, with its Preview. Done.
