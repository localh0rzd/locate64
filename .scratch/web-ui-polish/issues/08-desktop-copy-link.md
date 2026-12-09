# 08: Desktop GUI: Copy link for Server Hits

**What to build:** The desktop GUI's search window offers Copy link for Hits from a Server (not for local Hits). It copies the same Hit link as the web UI (07): origin is the Server's Public URL from `GET /api/v1/version` if set, else the Server address the GUI is connected to. With Hits from several Servers selected, each link uses its own Server. See spec, Hit link.

**Blocked by:** 05, 07

**Status:** ready-for-agent

- [ ] Core test: the action is offered only when every selected Hit comes from a Server
- [ ] The link matches what the web UI copies for the same Hit
- [ ] Hand check: the copied link opens the Hit in a browser
