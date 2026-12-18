// The Thumbnails grid: the tiles always fill the row, so a size between two that
// change how many tiles a row holds would only leave unused room at the right of
// every row. On a phone the slider offers only those sizes.

/** The model's bounds of the thumbnail size (`MIN_THUMBNAIL_SIZE`, `MAX_THUMBNAIL_SIZE` in locate64-core). */
export const THUMB_MIN = 48;
export const THUMB_MAX = 320;
/** A tile's cell is its square picture plus 8px each side. */
export const CELL_EXTRA = 16;
/** Below the picture: two lines of name, inside the tile's padding. */
export const TILE_EXTRA_H = 48;
/** How far below a column count's widest cell the kept size sits, so a few pixels less width (a scrollbar, a rounding) keep the count. */
const SLACK = 4;

/** How many tiles of `size` fit side by side in `width`. */
export function tilesPerRow(width: number, size: number): number {
  return Math.max(1, Math.floor(width / (size + CELL_EXTRA)));
}

/** The picture size at which `perRow` tiles fill `width` (to less than a pixel a column). */
export function filledSize(width: number, perRow: number): number {
  return Math.max(1, Math.floor(width / perRow) - CELL_EXTRA);
}

/**
 * The fewest and most tiles a row of a phone's results `width` wide may hold: from THUMB_MIN to THUMB_MAX,
 * and no row taller than the results' `height` (a phone on its side), unless even the most would be.
 */
function columnRange(width: number, height: number): [number, number] {
  const most = tilesPerRow(width, THUMB_MIN);
  let fewest = tilesPerRow(width, THUMB_MAX);
  while (fewest < most && filledSize(width, fewest) + TILE_EXTRA_H > height) fewest++;
  return [fewest, most];
}

/** The column counts the slider offers, fewest first. */
export function columnSteps(width: number, height = Infinity): number[] {
  const [fewest, most] = columnRange(width, height);
  return Array.from({ length: most - fewest + 1 }, (_, i) => fewest + i);
}

/** How many tiles a phone's row holds for the kept size, inside the counts the slider offers. */
export function phoneColumns(width: number, height: number, size: number): number {
  const [fewest, most] = columnRange(width, height);
  return Math.min(most, Math.max(fewest, tilesPerRow(width, size)));
}

/** The size to keep for `perRow` columns in `width`: one that gives that many, the largest with some slack. */
export function sizeForColumns(width: number, perRow: number): number {
  const size = Math.floor(width / perRow) - SLACK - CELL_EXTRA;
  return Math.min(THUMB_MAX, Math.max(THUMB_MIN, size));
}

/** The results box, as Results measured it last: the toolbar's slider and the phone's in the View menu step by it. Zero until Results is shown. */
export const resultsBox = $state({ width: 0, height: 0 });
