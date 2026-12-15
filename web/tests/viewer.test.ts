import { describe, expect, it } from "vitest";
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
