import { describe, expect, it } from "vitest";
import { automaticWidths, cleanWidths, draggedWidth, fittedWidths, MIN_DRAGGED, MIN_NAME, MIN_PATH, trackCss } from "../src/lib/column-widths";
import type { WidthKey } from "../src/lib/column-widths";

const KEYS: WidthKey[] = ["name", "path", "size", "modified"];
const sum = (a: number[]) => a.reduce((x, y) => x + y, 0);
const fit = (available: number, dragged: Record<string, number>, keys: WidthKey[] = KEYS, wide = true) =>
  fittedWidths({ available, keys, dragged, wide });

describe("the automatic layout", () => {
  const ALL: WidthKey[] = ["name", "path", "size", "modified", "created", "ext", "type", "flags"];

  it("is the CSS tracks as they were before", () => {
    expect(trackCss(["name", "path", "size", "modified"], true)).toBe("minmax(96px, 4fr) minmax(72px, 5fr) minmax(64px, 88px) minmax(88px, 176px)");
    expect(trackCss(["name", "path", "size", "modified", "ext", "source"], false)).toBe(
      "minmax(96px, 4fr) minmax(72px, 5fr) minmax(64px, 88px) minmax(72px, 1.6fr) minmax(40px, 1fr) minmax(40px, 1.7fr)",
    );
  });

  it("is computed as the grid resolves the tracks (measured in Chrome)", () => {
    const rows = automaticWidths(1005.2, ALL, true);
    [188.3, 235.4, 88, 176, 176, 47.1, 47.1, 47.1].forEach((w, i) => expect(rows[i]).toBeCloseTo(w, 0));
    const header = automaticWidths(1019.2, ALL, true);
    [193.1, 241.4, 88, 176, 176, 48.3, 48.3, 48.3].forEach((w, i) => expect(header[i]).toBeCloseTo(w, 0));
  });

  it("lets the capped columns grow before the shares get more, and keeps the floors when too narrow", () => {
    // 400 - 88 (Size at its cap) = 312 for the two shares
    const [name, path, size] = automaticWidths(400, ["name", "path", "size"], true);
    expect([name, path, size]).toEqual([(312 * 4) / 9, (312 * 5) / 9, 88]);
    expect(automaticWidths(100, ["name", "path", "size"], true)).toEqual([96, 72, 64]);
  });

  it("fixing any one column at its automatic width changes no other, at any window width", () => {
    const some: WidthKey[] = ["name", "path", "size", "modified", "ext", "type", "flags", "source"];
    for (const [available, wide] of [[560, false], [800, false], [1600, true]] as const) {
      for (const keys of [["name", "path", "size", "modified"] as WidthKey[], some, ALL]) {
        const auto = automaticWidths(available, keys, wide);
        keys.forEach((key, i) => {
          const widths = fittedWidths({ available, keys, dragged: { [key]: auto[i] }, wide });
          widths.forEach((w, j) => expect(w).toBeCloseTo(auto[j]!, 6));
        });
      }
    }
  });
});

describe("fittedWidths", () => {
  it("with Name and Path free, they share what the fixed columns leave, 4 to 5", () => {
    // size 88 + modified 176 are fixed: 1000 - 264 = 736 left
    const [name, path, size, modified] = fit(1000, { size: 88 });
    expect([size, modified]).toEqual([88, 176]);
    expect(name).toBeCloseTo((736 * 4) / 9);
    expect(path).toBeCloseTo((736 * 5) / 9);
  });

  it("a dragged column keeps its width and the others give way", () => {
    const [name, path, size, modified] = fit(1000, { size: 200 });
    expect(size).toBe(200);
    expect(modified).toBe(176);
    expect(name + path).toBeCloseTo(1000 - 200 - 176);
  });

  it("a dragged Name keeps its width and Path takes the rest, down to its minimum", () => {
    expect(fit(1000, { name: 300 }).slice(0, 2)).toEqual([300, 1000 - 300 - 88 - 176]);
    expect(fit(1000, { name: 664 }).slice(0, 2)).toEqual([664, MIN_PATH]);
  });

  it("a dragged Path keeps its width and Name takes the rest, down to its minimum", () => {
    expect(fit(1000, { path: 300 }).slice(0, 2)).toEqual([1000 - 300 - 88 - 176, 300]);
    expect(fit(1000, { path: 640 }).slice(0, 2)).toEqual([MIN_NAME, 640]);
  });

  it("with both dragged, both keep their widths and the row may stay short of the window", () => {
    expect(fit(1500, { name: 300, path: 400 }).slice(0, 2)).toEqual([300, 400]);
  });

  it("Source and the optional columns have their own widths", () => {
    const keys: WidthKey[] = ["name", "path", "size", "modified", "ext", "flags", "source"];
    const w = fit(1400, { ext: 150, source: 220 }, keys);
    expect(w.slice(4, 5)).toEqual([150]);
    expect(w[5]).toBeCloseTo(automaticWidths(1400, keys, true)[5]!);
    expect(w[6]).toBe(220);
    expect(sum(w)).toBeCloseTo(1400);
  });

  it("too narrow: every column shrinks in proportion", () => {
    // 96 + 72 (the minimums) + 300 + 176 = 644 wanted, 500 there
    const narrow = fit(500, { size: 300 });
    [96, 72, 300, 176].forEach((w, i) => expect(narrow[i]).toBeCloseTo((w * 500) / 644));
    expect(sum(narrow)).toBeCloseTo(500);
  });

  it("a dragged column that is not shown does not count", () => {
    expect(fit(1000, { ext: 400 })).toEqual(fit(1000, {}));
  });

  it("narrow windows prefer shorter dates", () => {
    const narrow = fittedWidths({ available: 700, keys: KEYS, dragged: { size: 88 }, wide: false });
    expect(narrow[3]).toBeCloseTo(automaticWidths(700, KEYS, false)[3]!);
    expect(narrow[3]).toBeLessThan(176);
  });
});

describe("draggedWidth", () => {
  const drag = (key: WidthKey, wanted: number, dragged: Record<string, number> = {}, available = 1000) =>
    draggedWidth({ available, keys: KEYS, dragged, wide: true, key, wanted });

  it("follows the pointer", () => {
    expect(drag("size", 150)).toBe(150);
  });

  it("never goes below the column's minimum", () => {
    expect(drag("size", 5)).toBe(MIN_DRAGGED);
    expect(drag("name", 5)).toBe(MIN_NAME);
    expect(drag("path", 5)).toBe(MIN_PATH);
  });

  it("never takes the room of the others: Name and Path keep their minimums, the rest their widths", () => {
    expect(drag("size", 5000)).toBe(1000 - MIN_NAME - MIN_PATH - 176);
    expect(drag("name", 5000, { size: 100 })).toBe(1000 - MIN_PATH - 100 - 176);
  });

  it("a dragged Path is not squeezed below its own width by dragging Name", () => {
    expect(drag("name", 5000, { path: 300 })).toBe(1000 - 300 - 88 - 176);
  });

  it("keeps the minimum when the window is too narrow for everything", () => {
    expect(drag("size", 500, {}, 100)).toBe(MIN_DRAGGED);
  });
});

describe("cleanWidths", () => {
  it("keeps finite positive numbers by column name and drops everything else", () => {
    expect(cleanWidths({ name: 200, path: -1, size: 0, modified: "9", ext: null, type: Infinity, flags: NaN, bogus: 50, source: 120.5 })).toEqual({
      name: 200,
      source: 120.5,
    });
  });

  it("is empty for anything that is not an object", () => {
    for (const bad of [null, 5, "x", [1, 2], undefined]) expect(cleanWidths(bad)).toEqual({});
  });
});
