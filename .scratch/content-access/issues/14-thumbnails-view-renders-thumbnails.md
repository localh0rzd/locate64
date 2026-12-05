# 14: The Thumbnails view renders thumbnails

**What to build:** The Thumbnails view's tiles show content thumbnails (photos, video frames, PDF pages where the OS has a handler) through the content-access/08 thumbnail policy and Executor, the same backend the Preview pane already uses (`preview.rs` `media_executor`). Today `present.rs` `set_tiles` gives `TilesModel` only an `icon_size`, so tiles show OS file-type icons only.

Requests go only for visible tiles. They are cancelled or deprioritised when a tile scrolls away. A tile shows its icon until the thumbnail arrives, and keeps it when the policy says no (slow or remote file system, cloud placeholder, too large).

**Blocked by:** none (content-access/08, /09, /13 are in place)

**Status:** done

- [x] Visible tiles request thumbnails through the content-access/08 policy; tiles scrolled out of view do not keep requests alive
- [x] A tile shows its OS icon until its thumbnail arrives, and keeps the icon when the policy refuses or the backend reports "unavailable"
- [x] Tests at the policy / presenter seam (fake Executor): requests follow the visible range, results land on the right tile
- [x] Manual checklist, Windows: photos, videos and PDFs on a local disk show Explorer-like thumbnails in the Thumbnails view (this closes the last open box of content-access/13)

## Comments

- 2026-12-04, orchestrator: found during content-access/13's manual check. The Preview pane shows Explorer-like thumbnails; the Thumbnails view shows icons only. main.slint near line 1559 says "thumbnails are content-access/08", but 08 built the policy and Executor and not the tile wiring.
- 2026-12-04, maintainer: approved for implementation (ready-for-agent).
- 2026-12-05, orchestrator: done, after the implementation and two review rounds. The first review led to: the bucket travelling on the job, a named result, a byte-capped LRU `TileStore` keyed on Hit + size + mtime, `row_changed`, and no resubmit of an unchanged list. The second review, plus a bug found by hand, led to the fixes below.
  - **Where:** `src/tile_thumbs.rs` holds the jobs for visible tiles, the newest-wins worker, `make_tile` and `TileStore`. The rest: `views::visible_tiles`; `present.rs` (`set_tiles` picks the bucket from size × scale factor, plus `store_tile_thumb`); the wiring in `main.rs`; and `ui/main.slint`, where `TileData` gains the thumbnail and the grid reports its scroll offset and height.
  - **Source choice, like the Preview pane:**
    - A Server Hit asks its Server first, and only when its name looks like an image, video or PDF. A refusal there is the `content` grant check.
    - If the Server refuses or fails and a Remap rule matches, the tile falls back to the local file through `media_thumbnail`. So the 08 policy's file-system rules apply to every local read.
    - A transport error is not stored, so the tile is asked again later. That Server's remaining jobs in the list are skipped, so a dead Server does not stall the queue.
    - Not done here: the strict 08 rule that a Server Hit with `content` is never read locally. The Preview pane has the same gap, so it is a separate ticket covering both.
  - **By hand (Windows 11 VM, debug build, local `media` folder):**
    - The MP4 shows its (white) first frame, and the PNG and JPG show their pictures. The PDF and the folder keep their icons, as Explorer does on this VM. Tiles scrolled into view load.
    - Bug found and fixed: after a size change the grid showed only the last tile. The ListView's scroll offset was bound two-way to a window property and never clamped. The ListView now owns the offset and clamps it when the content shrinks.
    - Re-checked: shrinking the slider after scrolling shows all 5 tiles, and leaving and re-entering the view opens it at the top.
  - **Tests:** `cargo test -p locate64-gui`: 746 passed, 5 ignored. Clippy with `-D warnings` and `fmt --check` are clean.
