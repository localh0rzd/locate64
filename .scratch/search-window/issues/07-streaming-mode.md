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
