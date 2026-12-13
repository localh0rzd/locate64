import type { Column } from "./types";

/** A Details column whose width can be dragged: a column of the view, or Source (which is not a `Column`). */
export type WidthKey = Column | "source";

/** The widths the user dragged columns to, by column name; a column missing here has its automatic width. */
export type DraggedWidths = Partial<Record<WidthKey, number>>;

export const MIN_NAME = 96;
export const MIN_PATH = 72;
/** The narrowest any other column can be dragged to. */
export const MIN_DRAGGED = 40;

const KEYS: readonly WidthKey[] = ["name", "path", "size", "modified", "created", "ext", "type", "flags", "source"];

/**
 * How the grid sizes a column when nothing is dragged: a floor (`min`) and either a cap (`max`: the column grows
 * to it before any flexible one gets more) or a share (`fr`: the columns with one share what is left).
 * The one table of the CSS tracks and of the pixel widths computed from them.
 */
interface Track {
  min: number;
  max?: number;
  fr?: number;
}

function track(key: WidthKey, wide: boolean): Track {
  switch (key) {
    case "name":
      return { min: MIN_NAME, fr: 4 };
    case "path":
      return { min: MIN_PATH, fr: 5 };
    case "size":
      return { min: 64, max: 88 };
    case "modified":
    case "created":
      return wide ? { min: 88, max: 176 } : { min: 72, fr: 1.6 };
    case "source":
      return { min: MIN_DRAGGED, fr: 1.7 };
    default:
      return { min: MIN_DRAGGED, fr: 1 };
  }
}

/** The narrowest `key` can be dragged to. */
export function minWidth(key: WidthKey): number {
  return key === "name" ? MIN_NAME : key === "path" ? MIN_PATH : MIN_DRAGGED;
}

/** The CSS `grid-template-columns` of the automatic layout: every column may shrink, down to its floor. */
export function trackCss(keys: WidthKey[], wide: boolean): string {
  return keys
    .map((k) => {
      const t = track(k, wide);
      return t.fr !== undefined ? `minmax(${t.min}px, ${t.fr}fr)` : `minmax(${t.min}px, ${t.max}px)`;
    })
    .join(" ");
}

/**
 * The widths the grid gives `trackCss(keys, wide)` in `available` pixels: the columns start at their floors, the
 * ones with a cap grow equally up to it, and the columns with a share split the rest (one that would get less
 * than its floor keeps the floor and the others split what remains). Too narrow, the floors overflow.
 */
export function automaticWidths(available: number, keys: WidthKey[], wide: boolean): number[] {
  const tracks = keys.map((k) => track(k, wide));
  const widths = tracks.map((t) => t.min);
  let free = available - widths.reduce((a, b) => a + b, 0);
  let growing = tracks.flatMap((t, i) => (t.max !== undefined ? [i] : []));
  while (free > 1e-9 && growing.length) {
    const step = Math.min(free / growing.length, ...growing.map((i) => tracks[i]!.max! - widths[i]!));
    for (const i of growing) widths[i]! += step;
    free -= step * growing.length;
    growing = growing.filter((i) => tracks[i]!.max! - widths[i]! > 1e-9);
  }
  let flexible = tracks.flatMap((t, i) => (t.fr !== undefined ? [i] : []));
  let leftover = available - tracks.reduce((sum, t, i) => sum + (t.fr === undefined ? widths[i]! : 0), 0);
  for (;;) {
    const factors = flexible.reduce((sum, i) => sum + tracks[i]!.fr!, 0);
    const below = flexible.filter((i) => (leftover * tracks[i]!.fr!) / factors < tracks[i]!.min);
    if (!below.length || below.length === flexible.length) {
      for (const i of flexible) widths[i] = Math.max(tracks[i]!.min, (leftover * tracks[i]!.fr!) / factors);
      break;
    }
    for (const i of below) leftover -= tracks[i]!.min;
    flexible = flexible.filter((i) => !below.includes(i));
  }
  return widths;
}

export interface Layout {
  /** The room for the columns themselves: the row's width without its padding and the gaps between the columns. */
  available: number;
  /** The shown columns, left to right. */
  keys: WidthKey[];
  dragged: DraggedWidths;
  /** The window is wide enough for full dates. */
  wide: boolean;
}

/** Whether any shown column has a dragged width: if not, the automatic layout stays as it is. */
export function hasDragged({ keys, dragged }: Pick<Layout, "keys" | "dragged">): boolean {
  return keys.some((k) => dragged[k] !== undefined);
}

/**
 * The column widths when some are dragged, as in a file manager: a dragged column keeps its width, the others
 * keep their automatic one, and Name and Path, unless dragged, share what is left (4 to 5). When the columns do
 * not fit (the window shrank), every column shrinks in proportion.
 */
export function fittedWidths({ available, keys, dragged, wide }: Layout): number[] {
  const room = Math.max(0, available);
  const auto = automaticWidths(room, keys, wide);
  const fixed = keys.map((k, i) => (k === "name" || k === "path" ? dragged[k] : (dragged[k] ?? auto[i]!)));
  const flex = room - fixed.reduce<number>((sum, w) => sum + (w ?? 0), 0);
  const nameDragged = dragged.name;
  const pathDragged = dragged.path;
  let name: number;
  let path: number;
  if (nameDragged === undefined && pathDragged === undefined) {
    if (flex >= MIN_NAME + MIN_PATH) {
      name = Math.min(Math.max(MIN_NAME, (flex * 4) / 9), flex - MIN_PATH);
      path = flex - name;
    } else {
      name = MIN_NAME;
      path = MIN_PATH;
    }
  } else if (pathDragged === undefined) {
    name = nameDragged!;
    path = Math.max(flex, MIN_PATH);
  } else if (nameDragged === undefined) {
    path = pathDragged;
    name = Math.max(flex, MIN_NAME);
  } else {
    name = nameDragged;
    path = pathDragged;
  }
  const widths = keys.map((k, i) => (k === "name" ? name : k === "path" ? path : fixed[i]!));
  const total = widths.reduce((sum, w) => sum + w, 0);
  if (total <= room || total <= 0) return widths;
  const k = room / total;
  return widths.map((w) => w * k);
}

/**
 * The width a drag of `key` to `wanted` pixels gives it: at least its minimum, and no wider than leaves the other
 * columns their room (Name and Path, unless dragged, their minimums).
 */
export function draggedWidth({ available, keys, dragged, wide, key, wanted }: Layout & { key: WidthKey; wanted: number }): number {
  const min = minWidth(key);
  const auto = automaticWidths(Math.max(0, available), keys, wide);
  let others = 0;
  keys.forEach((k, i) => {
    if (k === key) return;
    others += dragged[k] ?? (k === "name" || k === "path" ? minWidth(k) : auto[i]!);
  });
  const max = Math.max(available - others, min);
  return Math.min(Math.max(wanted, min), max);
}

/** The stored widths that can be used: finite positive numbers under the name of a column. */
export function cleanWidths(raw: unknown): DraggedWidths {
  const out: DraggedWidths = {};
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return out;
  for (const key of KEYS) {
    const w = (raw as Record<string, unknown>)[key];
    if (typeof w === "number" && Number.isFinite(w) && w > 0) out[key] = w;
  }
  return out;
}
