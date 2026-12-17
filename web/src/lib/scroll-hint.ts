/** Less than this much hidden past an edge does not count: rounding leaves a fraction of a pixel to scroll. */
const SLACK = 1;

/**
 * Svelte action: marks a sideways scroller with the edges that have content hidden past them, as `data-more`
 * ("start", "end", "start end" or absent), so the stylesheet can hint at it. It is read again when the scroller
 * scrolls, resizes or its content changes.
 */
export function scrollHint(node: HTMLElement) {
  function update() {
    const hidden = node.scrollWidth - node.clientWidth;
    // in a right-to-left scroller scrollLeft runs from 0 down to -hidden
    const scrolled = Math.abs(node.scrollLeft);
    const sides = [scrolled > SLACK ? "start" : "", hidden - scrolled > SLACK ? "end" : ""].filter(Boolean).join(" ");
    if (sides) node.dataset.more = sides;
    else delete node.dataset.more;
  }
  update();
  node.addEventListener("scroll", update, { passive: true });
  const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
  resized?.observe(node);
  const changed = new MutationObserver(() => {
    // the chips' own sizes change with them
    if (resized) for (const child of node.children) resized.observe(child);
    update();
  });
  changed.observe(node, { childList: true, subtree: true, characterData: true });
  if (resized) for (const child of node.children) resized.observe(child);
  return {
    destroy() {
      node.removeEventListener("scroll", update);
      resized?.disconnect();
      changed.disconnect();
    },
  };
}
