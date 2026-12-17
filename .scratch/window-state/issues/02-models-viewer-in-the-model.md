# 02: Models: the Viewer's open state moves into the search-window model

**What to build:** Today the Viewer is a `let viewer = $state(false)` flag in `web/src/components/Search.svelte`, with its open and close rules in TypeScript (`openViewer`, `closeViewer`, the effect that closes it when the focus leaves Results). Move it into the search-window model:
- events `ViewerOpened` and `ViewerClosed`; view field `viewer_open`;
- the model applies the rules the web app applies now: it opens only on a focused Hit the Viewer can show (`viewerKind` today: decide whether that check moves into core or stays as the host's guard, and note it in Comments), and closes when the focus leaves Results or there is no focused Hit;
- `Search.svelte` renders the Viewer from `view.viewer_open` and sends the events instead of keeping its own flag; previous/next navigation inside the Viewer is unchanged;
- `web/src/lib/types.ts` mirrors the new event and field; the wasm boundary passes them.

No Window state yet. Behaviour in the web UI is unchanged.

See spec story 5 and "The Viewer moves into the model".

**Blocked by:** none

**Status:** done

- [ ] Model: open on a focused Hit, close on `ViewerClosed`, on the focus leaving Results and on the focused Hit going away
- [ ] Model: `ViewerOpened` without a focused Hit (or one the Viewer cannot show) leaves it closed
- [ ] Existing `web/tests/viewer.test.ts` and `app.test.ts` Viewer tests pass against the model-driven Viewer

## Comments

- The viewerKind check moved into core: `ViewerOpened` opens only when `search_window::viewer_shows` (picture, SVG or video by extension, the same kinds as the web's `viewerKind`) holds for a file the viewer may see (`content_allowed`). The model has to decide this itself so that a restored `viewer=1` (ticket on restoring) can open the Viewer without a host. `viewer_shows` is `by_extension(name)` being Image, Svg or Video: `ContentKind` and `by_extension` now live in the ungated `content_kind.rs`, which `content.rs` re-exports, so Rust has one list; the web keeps `viewerKind` only to tell image from video in `MediaViewer`, to pick the Enter key and for stepping past Hits the Viewer cannot show.
- The close rule is in `settle_viewer` (after each event): closed when the Query is empty (start panel) or the focused Hit is no longer among the rows. A Hit that comes back does not reopen it.
