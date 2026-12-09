import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import MenuBar from "../src/components/MenuBar.svelte";
import { clamp } from "../src/lib/clamp";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const rect = (left: number, top: number, width: number, height: number) =>
  ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON: () => ({}) }) as DOMRect;

/** How far the action moved a popup: [dx, dy] in pixels (the stylesheet parser may drop a zero second part). */
function shift(node: HTMLElement): [number, number] {
  const m = /translate\((-?[\d.]+)px(?:, (-?[\d.]+)px)?\)/.exec(node.style.transform);
  return m ? [Number(m[1]), Number(m[2] ?? 0)] : [0, 0];
}

/** A popup `box` that hangs from `anchor`, in a window of `width` x `height`. */
function popup(box: DOMRect, anchor: DOMRect, width = 1000, height = 700) {
  vi.stubGlobal("innerWidth", width);
  Object.defineProperty(document.documentElement, "clientWidth", { value: width, configurable: true });
  vi.stubGlobal("innerHeight", height);
  const parent = document.createElement("div");
  const node = document.createElement("ul");
  parent.append(node);
  document.body.append(parent);
  parent.getBoundingClientRect = () => anchor;
  node.getBoundingClientRect = () => {
    // a shifted popup reports where it now is
    const [dx, dy] = shift(node);
    return rect(box.left + dx, box.top + dy, box.width, box.height);
  };
  const action = clamp(node);
  return { node, action };
}

describe("a menu is kept inside the window", () => {
  it("leaves a popup that fits where it is", () => {
    const { node } = popup(rect(100, 40, 160, 100), rect(100, 10, 60, 30));
    expect(shift(node)).toEqual([0, 0]);
  });

  it("shifts a popup that would run past the right edge back in", () => {
    const { node } = popup(rect(900, 40, 200, 100), rect(900, 10, 60, 30));
    expect(shift(node)).toEqual([-104, 0]);
  });

  it("shifts a popup that would run past the left edge back in", () => {
    const { node } = popup(rect(-30, 40, 160, 100), rect(-30, 10, 60, 30));
    expect(shift(node)).toEqual([34, 0]);
  });

  it("opens a popup that would run past the bottom above its anchor, not over it", () => {
    // the anchor is 30px high at y=640; the popup (100px) hangs below it and would end at 770 in a 700px window
    const { node } = popup(rect(100, 670, 160, 100), rect(100, 640, 60, 30));
    expect(shift(node)).toEqual([0, -130]);
  });

  it("meets the anchor's top edge with its own bottom edge, whatever gap it hung below", () => {
    // anchor 640..670, the popup (100px) starts 10px under it at 680 and would end at 780
    const { node } = popup(rect(100, 680, 160, 100), rect(100, 640, 60, 30));
    expect(shift(node)).toEqual([0, -140]);
  });

  it("moves a context menu inside a large container up just far enough, without flipping it", () => {
    // the container (its parent) spans the window: the menu at the pointer is inside it, not under it
    const { node } = popup(rect(100, 650, 160, 100), rect(0, 0, 1000, 700));
    expect(shift(node)).toEqual([0, -54]);
  });

  it("is fitted again when the popup grows", () => {
    let observed: (() => void) | undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          observed = callback;
        }
        observe() {}
        disconnect() {}
      },
    );
    const state = { box: rect(100, 40, 160, 100) };
    vi.stubGlobal("innerWidth", 1000);
    vi.stubGlobal("innerHeight", 700);
    const parent = document.createElement("div");
    const node = document.createElement("ul");
    parent.append(node);
    document.body.append(parent);
    parent.getBoundingClientRect = () => rect(100, 10, 60, 30);
    node.getBoundingClientRect = () => {
      const [dx, dy] = shift(node);
      return rect(state.box.left + dx, state.box.top + dy, state.box.width, state.box.height);
    };
    clamp(node);
    expect(shift(node)).toEqual([0, 0]);
    // the list lengthens past the bottom edge
    state.box = rect(100, 40, 160, 700);
    observed!();
    expect(shift(node)[1]).toBeLessThan(0);
  });

  it("keeps a popup taller than the room inside the top edge", () => {
    const { node } = popup(rect(100, 100, 160, 900), rect(100, 70, 60, 30), 1000, 700);
    expect(shift(node)).toEqual([0, -96]);
  });

  it("follows a resize of the window", () => {
    const { node } = popup(rect(900, 40, 200, 100), rect(900, 10, 60, 30));
    node.style.transform = "";
    window.dispatchEvent(new Event("resize"));
    expect(shift(node)).toEqual([-104, 0]);
  });
});

describe("the menu bar's popups", () => {
  it("shifts the open Tools menu in from the right edge of a narrow window", async () => {
    vi.stubGlobal("innerWidth", 300);
    Object.defineProperty(document.documentElement, "clientWidth", { value: 300, configurable: true });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("menu-popup") ? rect(260, 30, 120, 60) : rect(0, 0, 10, 10);
    });
    render(MenuBar, { send: () => {} });
    await fireEvent.click(screen.getByRole("button", { name: "Tools" }));
    expect(shift(document.querySelector<HTMLElement>(".menu-popup")!)).toEqual([-84, 0]);
  });
});
