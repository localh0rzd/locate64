import { describe, expect, it } from "vitest";
import { scrollHint } from "../src/lib/scroll-hint";

/** A scroller `client` wide showing `content`, scrolled to `left`. */
function scroller(content: number, client: number, left = 0) {
  const node = document.createElement("div");
  Object.defineProperty(node, "scrollWidth", { configurable: true, get: () => content });
  Object.defineProperty(node, "clientWidth", { configurable: true, get: () => client });
  Object.defineProperty(node, "scrollLeft", { configurable: true, writable: true, value: left });
  return node;
}

describe("scrollHint", () => {
  it("marks nothing while everything fits, or only a rounding fraction is hidden", () => {
    for (const node of [scroller(300, 300), scroller(300.6, 300)]) {
      scrollHint(node);
      expect(node.dataset.more).toBeUndefined();
    }
  });

  it("marks the end at the start, both sides in between and the start at the end", () => {
    const node = scroller(400, 300);
    scrollHint(node);
    expect(node.dataset.more).toBe("end");
    node.scrollLeft = 40;
    node.dispatchEvent(new Event("scroll"));
    expect(node.dataset.more).toBe("start end");
    node.scrollLeft = 100;
    node.dispatchEvent(new Event("scroll"));
    expect(node.dataset.more).toBe("start");
  });

  it("reads a right-to-left scroller's negative scroll position", () => {
    const node = scroller(400, 300, -100);
    scrollHint(node);
    expect(node.dataset.more).toBe("start");
  });
});
