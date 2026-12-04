# 14: The Thumbnails view renders thumbnails

**What to build:** The Thumbnails view's tiles show content thumbnails (photos, video frames, PDF pages where the OS has a handler) through the content-access/08 thumbnail policy and Executor, the same backend the Preview pane already uses (`preview.rs` `media_executor`). Today `present.rs` `set_tiles` gives `TilesModel` only an `icon_size`, so tiles show OS file-type icons only.

Requests go only for visible tiles. They are cancelled or deprioritised when a tile scrolls away. A tile shows its icon until the thumbnail arrives, and keeps it when the policy says no (slow or remote file system, cloud placeholder, too large).

**Blocked by:** none (content-access/08, /09, /13 are in place)

**Status:** ready-for-agent

- [ ] Visible tiles request thumbnails through the content-access/08 policy; tiles scrolled out of view do not keep requests alive
- [ ] A tile shows its OS icon until its thumbnail arrives, and keeps the icon when the policy refuses or the backend reports "unavailable"
- [ ] Tests at the policy / presenter seam (fake Executor): requests follow the visible range, results land on the right tile
- [ ] Manual checklist, Windows: photos, videos and PDFs on a local disk show Explorer-like thumbnails in the Thumbnails view (this closes the last open box of content-access/13)

## Comments

- 2026-12-04, orchestrator: found during content-access/13's manual check. The Preview pane shows Explorer-like thumbnails; the Thumbnails view shows icons only. main.slint near line 1559 says "thumbnails are content-access/08", but 08 built the policy and Executor and not the tile wiring.
- 2026-12-04, maintainer: approved for implementation (ready-for-agent).
