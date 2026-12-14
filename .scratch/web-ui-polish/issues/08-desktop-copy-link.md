# 08: Desktop GUI: Copy link for Server Hits

**What to build:** The desktop GUI's search window offers Copy link for Hits from a Server (not for local Hits). It copies the same Hit link as the web UI (07): origin is the Server's Public URL from `GET /api/v1/version` if set, else the Server address the GUI is connected to. With Hits from several Servers selected, each link uses its own Server. See spec, Hit link.

**Blocked by:** 05, 07

**Status:** done

- [x] Core test: the action is offered only when every selected Hit comes from a Server
- [x] The link matches what the web UI copies for the same Hit
- [x] Hand check: the copied link opens the Hit in a browser

## Comments

- 2026-12-10, orchestrator: built. Native Copy link is offered only when every selected Hit is a Server Hit; `CopyHitLinks` carries each Hit's Server and `HitLink`; the GUI asks the Servers for their Public URL in parallel per copy (else the connected address) and drops a copy a newer one overtook. `HitLink::to_url` and the web `hitLink` share `tests/hit_link_vectors.json`. Hand check pending: a copied link opens the Hit in a browser.

- 2026-12-13, status check: the code has landed; only the hand check is left. An agent can do it, so the status stays ready-for-agent.

- 2026-12-14, orchestrator: hand check passed: Copy link in the desktop window on a Server Hit; the link opened in Chromium lands on that Hit, selected, with its Preview. Done.
