# 07: Streaming mode with an anchored view and Cancel

**What to build:** When a Server search switches to NDJSON (ADR-0005), the model consumes header, batch and trailer events. Each batch is inserted in sorted position with the shared comparator. The anchor row (the selected row, else the top visible row, reported by scroll-position events) stays fixed on screen; Hits inserted above it are counted for a "↑ N new above" pill, and activating the pill jumps to the top. The status bar shows Streaming progress and Cancel. Cancel or Esc emits a cancel command, keeps Hits received so far and marks the result incomplete.

**Blocked by:** 03, 06

**Status:** ready-for-agent

- [ ] Batches are inserted in sorted position for both Ranked order and column sorts
- [ ] The selected (or top visible) row keeps its screen position as Hits arrive above it
- [ ] The "N new above" count is correct and resets when jumping to the top
- [ ] Status bar shows Streaming progress and a Cancel action
- [ ] Cancel / Esc emits a cancel command, keeps partial Hits and marks the result incomplete
- [ ] The trailer's totals replace the running count

## Comments

Wire shape from server/07 (full text in `crates/locate64-server/src/stream.rs`): `POST /api/v1/search` answers `application/x-ndjson` when the search outlasts the threshold, else the JSON first page; send `"stream": false` to never get a stream. Lines: `{"type":"header","mode":"stream","sort","direction","index_versions"}`, then `{"type":"hits","hits":[...]}` batches (at most 1,000 Hits, unsorted, each Hit once, same Hit shape as paged mode; the client sorts), then `{"type":"trailer","total","capped","complete","warnings"}`. A stream that ends with no trailer was cut off and must be marked incomplete; Cancel means closing the request (no cancel command on the wire). A Query error arrives as a normal JSON error response, not a stream. A stream has no `result_id`, so there are no later pages. Over the per-User limit the server answers 429 `too_many_searches`: cancel the previous search before starting a new one.
