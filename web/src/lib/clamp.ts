/** The gap kept between a popup and the window's edge, in pixels. */
const MARGIN = 4;

/**
 * Svelte action: keeps a menu or popover inside the window. A popup that would run past the right or left edge is
 * shifted back in; one that hangs under its anchor (the element it is placed from, its parent) and would run past the
 * bottom opens above the anchor, so it never covers the row or the column header the pointer is on. It is held inside
 * the top edge as a last resort. It is fitted again when the window resizes or the popup itself changes size.
 *
 * A context menu is placed at the pointer inside a large container (the results), not under a small anchor: it does
 * not hang below that container's bottom edge, so it is not flipped but moved up just far enough to fit.
 */
export function clamp(node: HTMLElement) {
  function fit() {
    node.style.transform = "";
    const box = node.getBoundingClientRect();
    const width = document.documentElement.clientWidth || window.innerWidth;
    const height = window.innerHeight;
    let dx = 0;
    let dy = 0;
    if (box.right > width - MARGIN) dx = width - MARGIN - box.right;
    if (box.left + dx < MARGIN) dx = MARGIN - box.left;
    if (box.bottom > height - MARGIN) {
      const anchor = node.parentElement?.getBoundingClientRect();
      const hangsBelow = anchor !== undefined && box.top >= anchor.bottom - 1;
      // above the anchor: the popup's bottom edge meets the anchor's top edge
      const above = hangsBelow ? anchor.top - box.bottom : height - MARGIN - box.bottom;
      dy = box.top + above < MARGIN ? Math.max(MARGIN - box.top, height - MARGIN - box.bottom) : above;
    }
    if (dx !== 0 || dy !== 0) node.style.transform = `translate(${dx}px, ${dy}px)`;
  }
  fit();
  window.addEventListener("resize", fit);
  // a popup that grows (a list that loads, a suggestion list that lengthens) is fitted again
  const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fit);
  observer?.observe(node);
  return {
    destroy() {
      window.removeEventListener("resize", fit);
      observer?.disconnect();
    },
  };
}
