# 07: Copy link copies Hit links (web)

**What to build:** In the web UI, Copy link (context menu, Action bar and Preview) copies a Hit link for each selected Hit, one per line: `<origin>/open?db=…&path=…`, percent-encoded, where origin is the Public URL if set, else the browser's address with the app's base path. It no longer copies `locate64://` links (`locateLink` is no longer used for copying). The core's `CopyLink` command carries what the host needs to build the link; the host only formats and copies it through the helper from 02. See spec, Hit link.

**Blocked by:** 02, 05, 06

**Status:** ready-for-agent

- [ ] Tests: with and without a Public URL, behind a base path, several Hits, awkward characters in the path
- [ ] A copied link opened in another browser lands on the Hit (06)
- [ ] Works from the context menu, the Action bar and the Preview
