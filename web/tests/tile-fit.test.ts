import { describe, expect, it } from "vitest";
import { CELL_EXTRA, columnSteps, filledSize, phoneColumns, sizeForColumns, THUMB_MAX, THUMB_MIN, TILE_EXTRA_H, tilesPerRow } from "../src/lib/tile-fit.svelte";

describe("phone thumbnails fill the row", () => {
  for (const width of [320, 360, 375, 390, 412, 430]) {
    it(`offers only sizes that fill a ${width}px row, one per column count`, () => {
      const steps = columnSteps(width);
      // fewest columns (largest tiles) first, every count between the extremes once
      expect(steps[0]).toBe(1);
      expect(steps.at(-1)).toBe(Math.floor(width / (THUMB_MIN + CELL_EXTRA)));
      expect(steps).toEqual(Array.from({ length: steps.length }, (_, i) => i + 1));
      for (const n of steps) {
        const size = sizeForColumns(width, n);
        expect(size).toBeGreaterThanOrEqual(THUMB_MIN);
        expect(size).toBeLessThanOrEqual(THUMB_MAX);
        // the kept size gives that many columns, even a few pixels narrower (a scrollbar, a rounding) unless it is the smallest
        expect(tilesPerRow(width, size)).toBe(n);
        if (size > THUMB_MIN) expect(tilesPerRow(width - 3, size)).toBe(n);
        // and the tiles drawn for them leave less than a pixel a column unused
        const used = n * (filledSize(width, n) + CELL_EXTRA);
        expect(width - used).toBeGreaterThanOrEqual(0);
        expect(width - used).toBeLessThan(n);
      }
    });
  }

  it("fills the row whatever size was kept (an old setting, a rotated phone)", () => {
    for (let size = THUMB_MIN; size <= THUMB_MAX; size++) {
      const n = tilesPerRow(375, size);
      expect(375 - n * (filledSize(375, n) + CELL_EXTRA)).toBeLessThan(n);
    }
  });

  it("in landscape, offers no row of tiles taller than the results", () => {
    // a phone on its side: 821px wide, 180px of results under the bars
    const steps = columnSteps(821, 180);
    expect(steps.at(-1)).toBe(tilesPerRow(821, THUMB_MIN));
    for (const n of steps) expect(filledSize(821, n) + TILE_EXTRA_H).toBeLessThanOrEqual(180);
    // one column fewer would not fit
    expect(filledSize(821, steps[0]! - 1) + TILE_EXTRA_H).toBeGreaterThan(180);
    // a size kept in portrait (one tile a row) shows the largest row that fits
    expect(phoneColumns(821, 180, THUMB_MAX)).toBe(steps[0]);
    expect(phoneColumns(821, 180, THUMB_MIN)).toBe(steps.at(-1));
  });
});
