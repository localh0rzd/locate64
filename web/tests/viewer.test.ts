import { cleanup, render, waitFor } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import MediaViewer from "../src/components/MediaViewer.svelte";
import type { Row, ViewState } from "../src/lib/types";
import { focusedRow, neighbour, viewerKind } from "../src/lib/viewer";

const row = (name: string, extra: Partial<Row["hit"]> = {}, content_allowed = true) =>
  ({ source: "m", hit: { name, path: `/${name}`, type: "file", ...extra }, content_allowed }) as unknown as Row;

describe("viewerKind", () => {
  it("shows pictures (SVG too) and videos, by the Server's extensions, in any case", () => {
    expect(["a.JPG", "b.png", "c.webp", "d.svg", "e.avif"].map((n) => viewerKind(row(n)))).toEqual(Array(5).fill("image"));
    expect(["a.mp4", "b.MOV", "c.webm", "d.mkv"].map((n) => viewerKind(row(n)))).toEqual(Array(4).fill("video"));
  });

  it("shows nothing for other files, folders, names without a stem, and Hits whose content is not the viewer's to see", () => {
    expect(viewerKind(row("notes.txt"))).toBeNull();
    expect(viewerKind(row("song.mp3"))).toBeNull();
    expect(viewerKind(row("pics.png", { type: "dir" } as Partial<Row["hit"]>))).toBeNull();
    expect(viewerKind(row(".png"))).toBeNull();
    expect(viewerKind(row("a.png", {}, false))).toBeNull();
  });
});

describe("neighbour", () => {
  const rows = [row("a.png"), row("b.txt"), row("c.mp4"), row("d.txt")];
  const view = (focused_row: number | null, rows_start = 0, row_count = rows.length) =>
    ({ rows, rows_start, row_count, focused_row }) as Pick<ViewState, "rows" | "rows_start" | "row_count" | "focused_row">;

  it("skips the Hits it cannot show", () => {
    expect(neighbour(view(0), 1)).toBe(rows[2]);
    expect(neighbour(view(2), -1)).toBe(rows[0]);
    expect(neighbour(view(1), 1)).toBe(rows[2]);
  });

  it("is null at either end", () => {
    expect(neighbour(view(0), -1)).toBeNull();
    expect(neighbour(view(2), 1)).toBeNull();
    expect(neighbour(view(null), 1)).toBeNull();
  });

  it("says beyond when the rows the view holds have none but there are more past them", () => {
    expect(neighbour(view(12, 10, 40), 1)).toBe("beyond");
    expect(neighbour(view(10, 10, 40), -1)).toBe("beyond");
  });

  it("finds the focused row among the rows the view holds", () => {
    expect(focusedRow(view(12, 10, 40))).toBe(rows[2]);
    expect(focusedRow(view(3, 10, 40))).toBeNull();
    expect(focusedRow(view(null))).toBeNull();
  });
});

describe("the Viewer", () => {
  afterEach(cleanup);

  it("keeps the picture while the results coming in bring the same Hit as a new row, and loads another Hit's", async () => {
    const load = vi.fn(async (r: Row) => ({ kind: "image", content_url: `/content${r.hit.path}` }) as any);
    const props = { position: 1, total: 1, canPrevious: false, canNext: false, onstep: () => {}, onclose: () => {}, load, resolve: (u: string) => u };
    const { container, rerender } = render(MediaViewer, { ...props, row: row("a.png") });
    await waitFor(() => expect(container.querySelector("img")).not.toBeNull());
    const img = container.querySelector("img")!;
    img.dispatchEvent(new Event("load"));
    await waitFor(() => expect(img.classList.contains("shown")).toBe(true));
    for (let i = 0; i < 3; i++) await rerender({ ...props, row: row("a.png"), total: 2 + i });
    expect(load).toHaveBeenCalledTimes(1);
    expect(container.querySelector("img")).toBe(img);
    expect(img.classList.contains("shown")).toBe(true);
    await rerender({ ...props, row: row("b.png") });
    expect(load).toHaveBeenCalledTimes(2);
  });

  describe("a swipe across the picture", () => {
    // jsdom has no PointerEvent: a MouseEvent carrying the pointer's fields stands in for one
    const touch = (type: string, x: number, pointerId = 1) =>
      Object.assign(new MouseEvent(type, { bubbles: true, clientX: x, clientY: 100 }), { pointerId, pointerType: "touch" });
    async function swipe(scale: number) {
      vi.stubGlobal("visualViewport", Object.assign(new EventTarget(), { scale }));
      const onstep = vi.fn();
      const load = vi.fn(async (r: Row) => ({ kind: "image", content_url: `/content${r.hit.path}` }) as any);
      const { container } = render(MediaViewer, {
        position: 1, total: 3, canPrevious: true, canNext: true, onstep, onclose: () => {}, load, resolve: (u: string) => u, row: row("a.png"),
      });
      await waitFor(() => expect(container.querySelector("img")).not.toBeNull());
      const img = container.querySelector("img")!;
      img.dispatchEvent(touch("pointerdown", 300));
      img.dispatchEvent(touch("pointerup", 100));
      vi.unstubAllGlobals();
      return onstep;
    }

    it("goes to the next Hit at the page's own scale", async () => {
      expect(await swipe(1)).toHaveBeenCalledWith(1);
    });

    it("only drags the picture around while the page is pinched in", async () => {
      expect(await swipe(2)).not.toHaveBeenCalled();
    });
  });
});
