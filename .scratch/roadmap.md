# Roadmap: fastest path to a working Server and desktop GUI

Cross-feature build order. Pick tickets top to bottom; each one's own `Blocked by:` still holds (this order respects them). Ticket files keep their numbers; only the order changes.

"GUI" here means the Slint desktop app (`locate64-gui`). The Svelte web app (search-window/17) comes after milestone 4.

**Growing tickets.** search-window/16 and settings-window/16 say they "can start on 01 and grow alongside". Each listed pass of them renders only what the model provides so far. The ticket keeps `Status: ready-for-agent` until its last pass, and each pass appends a note under `## Comments` saying what it now renders.

## Milestone 1: first desktop GUI over a local Index

1. server/01: Server walking skeleton (in progress)
2. search-window/01: model walking skeleton (type, debounce, local Hits)
3. **search-window/16, pass 1**: create `locate64-gui`. A Slint window with the Query field and results table over the local Databases from the existing Config. No chips, sidebar or Preview yet.

Result: `locate64 update` + the GUI gives a usable local search window.

## Milestone 2: a Server you can actually run

4. server/02: first run, idempotent seeding, `LOCATE64_*` env vars
5. server/03: sessions, API tokens, CSRF, rate limiting
6. server/04: Access rules enforced in search
7. server/06: paged search
8. server/05: Databases list and admin API
9. server/08: scheduler and manual Updates

Result: a self-hosted Server that starts from a seed file, indexes on a schedule and answers authenticated paged searches over plain HTTP (behind a reverse proxy for TLS).

## Milestone 3: GUI talks to the Server

10. settings-window/01: settings model walking skeleton
11. settings-window/06: add Server, sign in, keychain token
12. search-window/06: Server search on pause/Enter, merged with local Hits
13. search-window/09: Sources sidebar and health
14. **search-window/16, pass 2**: render Server Hits, Source column, sidebar
15. **settings-window/16, pass 1**: Settings window with the Servers section

Result: the desktop GUI searches local Databases and a Server together.

## Milestone 4: GUI you can live in

16. search-window/02: status bar and Query errors
17. search-window/03: column sort
18. search-window/04: filter chips
19. search-window/10: match highlight and Folded marker
20. search-window/11: selection and Action bar
21. desktop-integration/01: open, reveal, copy (Linux)
22. **search-window/16, pass 3**: status bar, sorting, chips, highlight, Action bar
23. settings-window/02: config lifecycle
24. settings-window/03: Databases and Roots
25. **settings-window/16, pass 2**: Databases section
26. desktop-integration/03: existence checks
27. search-window/05: autocomplete and history

## Milestone 5: deployable Server

28. server/07: Streaming mode
29. search-window/07: streaming mode in the window
30. search-window/12: keyboard model (needs 07 and 11)
31. server/13: TLS, self-signed first run, base path, graceful shutdown
32. packaging-deployment/04: Docker image and healthcheck
33. packaging-deployment/05: PUID/PGID
34. packaging-deployment/01: `locate64 schedule` for systemd

## Milestone 6 (MVP): a working Server and web app

Decided 2026-11-30: the MVP is the self-hosted Server plus the Svelte web app, searching the Server only. Local search in the browser (export-sync, OPFS, Synced indexes) is out of the MVP. The desktop GUI stays as built, and the GUI polish, Windows/macOS work and native packaging tickets are not part of the MVP.

35. content-access/12: bound 7z header sizes (the Server opens archives it is given)
36. search-window/19: Query dates in the searcher's time zone (core, so web clients get it too)
37. server/18: the Server serves the web app (embedded bundle, SPA fallback, base path, cache and CSP headers); can start with a placeholder `index.html`
38. search-window/17: `locate64-wasm` and the Svelte search window, Server search only (`Platform.local_search` false; see its "MVP scope")
39. settings-window/12: web settings inputs, without "Search locally"
40. settings-window/17: Svelte settings page, including the Admin sections (Users, Access rules, Databases, tokens, sign-in links)
41. update-control/07: web Update controls and progress (an Admin starts and stops Updates from the browser)
42. packaging-deployment/07: Traefik, Caddy and nginx examples with streaming tests
43. packaging-deployment/08: deployment documentation
44. packaging-deployment/10: GHCR publishing

Optional in the MVP: content-access/07 (web Preview and thumbnails).

Result: `docker run` a Server, open its URL, sign in, search and administer it from the browser.

**Done first** (decided 2026-12-03): search-window/23, a finished Local Update refreshes the Hits on screen. It came before the remaining guest-access tickets.

First after the MVP: guest access (`.scratch/guest-access/`, decided 2026-12-01). The order is 01 → 02, 03 → 04 → 05, 06 → 07.

**Web UI redesign and Web links** (planned 2026-12-06 from the web UI prototype, variant A; `.scratch/web-ui-redesign/`, `.scratch/web-links/`). After guest access, in this order:

1. web-ui-redesign/01: query-field order and jumping-band fixes (already in the working tree; review and commit first)
2. web-ui-redesign/02, 03, 06: settings categories; own effective rules; folder browse (independent of each other)
3. web-links/01 → 02 → 03
4. web-ui-redesign/04, 05: "What you can search"; web Settings dialog
5. web-links/04: Web link actions and settings category
6. web-ui-redesign/07: add-folder wizard, then 08: search window like the desktop
7. web-links/06, then web-links/05 and web-ui-redesign/09 (desktop), web-links/07 (docs)

Then: search-window/20 and settings-window/23 ("Search locally" on the web), once export-sync/01–10 are done.

## After that

Everything else in blocker order, roughly: the rest of server (09, 10, 11, 12, 14, 15), folder-size/09–12, the rest of search-window (08, 13, 14, 15, 16 final, 17), settings-window, desktop-integration, export-sync, content-access, packaging-deployment.

## Cloudflare Tunnel

Planned 2026-12-14 (`.scratch/cloudflare-tunnel/`, ADR 0018), not yet placed in the order above: 01 → 02, 03 → 04 (needs 03), 05, 06, 07 (need 02) → 08 → 09 (by hand, needs a Cloudflare account and a domain). Start after server/23.

## Update control

`.scratch/update-control/`: 01 → 02, 03, 04 (independent of each other) → 05 → 06; 07 needs 03, 04, search-window/17 and settings-window/17.
