import { apiUrl } from "./base";
import type { ServerApi } from "./server-api";
import init, { ErrorListModel } from "./wasm/locate64_wasm.js";

/** One row of the model's visible list (the core's `ErrorRow`). */
export interface ErrorRow {
  id: number;
  depth: number;
  kind: "Group" | "Folder" | "Path";
  label: string;
  path: string;
  message: string;
  count: number;
  open: boolean;
}

/** `gone`: the Server has no list (any more); `failed`: it could not be asked. */
export type FetchedErrorList = { bytes: Uint8Array } | { problem: "gone" | "failed" | "signed-out" };

/** The stored Error list file of a Database, as the Server has it. */
export async function fetchErrorList(api: Pick<ServerApi, "fetch" | "base">, database: string, signal: AbortSignal): Promise<FetchedErrorList> {
  try {
    const response = await api.fetch(apiUrl(api.base, `api/v1/admin/databases/${encodeURIComponent(database)}/errors`), { credentials: "same-origin", signal });
    if (response.status === 401) return { problem: "signed-out" };
    if (response.status === 404) return { problem: "gone" };
    if (!response.ok) return { problem: "failed" };
    return { bytes: new Uint8Array(await response.arrayBuffer()) };
  } catch {
    return { problem: "failed" };
  }
}

/**
 * The core's model of the list; throws on bytes it cannot read. `null`, and no
 * model made, when `signal` was aborted while the module loaded. `free()` it
 * when done.
 */
export async function createErrorListModel(bytes: () => Uint8Array, signal: AbortSignal): Promise<ErrorListModel | null> {
  await init();
  return signal.aborted ? null : new ErrorListModel(bytes());
}

/** Rows drawn above and below those on screen. */
const OVERSCAN = 8;

/**
 * The height the scroll spacer may have. Browsers cut a higher element off:
 * Firefox at about 17 million px, Chromium at about 33 million device px, which
 * is fewer px the denser or more zoomed the screen.
 */
function maxScrollHeight(): number {
  return Math.min(15_000_000, 30_000_000 / (globalThis.devicePixelRatio || 1));
}

export interface Scroll {
  rows: number;
  rowH: number;
  viewportH: number;
  maxHeight?: number;
}

/**
 * The scroll spacer's height, and how many px of the list one px of scrolling
 * moves: 1 unless the list is higher than the spacer may be.
 */
function scale({ rows, rowH, viewportH, maxHeight = maxScrollHeight() }: Scroll): { height: number; ratio: number } {
  const full = rows * rowH;
  if (full <= maxHeight) return { height: full, ratio: 1 };
  return { height: maxHeight, ratio: (full - viewportH) / (maxHeight - viewportH) };
}

const furthest = ({ rows, rowH, viewportH }: Scroll) => Math.max(0, rows * rowH - viewportH);

/** How far down the list, in the px of all its rows, a scroll position is. */
export function offsetAt(scrollTop: number, at: Scroll): number {
  return Math.min(scrollTop * scale(at).ratio, furthest(at));
}

/** The scroll position for an offset into the list (as far as the list allows). */
export function scrollTopAt(offset: number, at: Scroll): number {
  return Math.min(offset, furthest(at)) / scale(at).ratio;
}

/** The rows `[first, last)` to draw at a scroll position, and where in the spacer the first one goes. */
export function rowWindow(at: Scroll & { scrollTop: number }): { height: number; first: number; last: number; top: number } {
  const offset = offsetAt(at.scrollTop, at);
  const first = Math.max(0, Math.floor(offset / at.rowH) - OVERSCAN);
  const last = Math.min(at.rows, Math.ceil((offset + at.viewportH) / at.rowH) + OVERSCAN);
  return { height: scale(at).height, first, last, top: first * at.rowH - offset + at.scrollTop };
}

/** The scroll position that puts row `index` at the top. */
export function scrollTopOf(index: number, at: Scroll): number {
  return scrollTopAt(index * at.rowH, at);
}

/** Right-to-left letters: Hebrew, Arabic and their neighbours. */
const RIGHT_TO_LEFT = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc\u{10800}-\u{10fff}\u{1e800}-\u{1efff}]/u;

/**
 * A path in two parts, so that a long one can be cut in the middle: its end
 * (the last name, or that name's end) stays. One with right-to-left characters
 * stays whole, as two boxes would put its parts in the wrong order.
 */
export function splitPath(path: string): [string, string] {
  if (RIGHT_TO_LEFT.test(path)) return [path, ""];
  let at = Math.max(0, path.length - 20, path.lastIndexOf("/"), path.lastIndexOf("\\"));
  // not between the halves of a surrogate pair
  const code = path.charCodeAt(at);
  if (code >= 0xdc00 && code <= 0xdfff) at--;
  return [path.slice(0, at), path.slice(at)];
}
