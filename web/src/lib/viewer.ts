import type { Row, ViewState } from "./types";

/** What the Viewer shows a Hit as: a picture or a video, full size, in a dialog over the window. */
export type ViewerKind = "image" | "video";

// The Server's preview kinds by extension (`by_extension` in locate64-core/src/content.rs): keep the two lists together.
const IMAGE = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico", "avif", "svg"]);
const VIDEO = new Set(["mp4", "m4v", "webm", "mkv", "avi", "mov"]);

/** How the Viewer shows the Hit, or `null` when it has nothing to show (a folder, another kind of file, a Hit whose content the viewer may not see). */
export function viewerKind(row: Pick<Row, "hit" | "content_allowed">): ViewerKind | null {
  if (row.hit.type !== "file" || !row.content_allowed) return null;
  const dot = row.hit.name.lastIndexOf(".");
  if (dot <= 0) return null;
  const ext = row.hit.name.slice(dot + 1).toLowerCase();
  return IMAGE.has(ext) ? "image" : VIDEO.has(ext) ? "video" : null;
}

/** The focused Hit's row, when it is among the rows the view holds. */
export function focusedRow(view: Pick<ViewState, "rows" | "rows_start" | "focused_row">): Row | null {
  if (view.focused_row === null) return null;
  return view.rows[view.focused_row - view.rows_start] ?? null;
}

/**
 * The next Hit the Viewer can show, from the focused one in the direction of `step`: a row the view holds,
 * `"beyond"` when there is none among them but there are rows past the ones the view holds, or `null` at the end.
 */
export function neighbour(view: Pick<ViewState, "rows" | "rows_start" | "row_count" | "focused_row">, step: 1 | -1): Row | "beyond" | null {
  if (view.focused_row === null) return null;
  for (let i = view.focused_row - view.rows_start + step; i >= 0 && i < view.rows.length; i += step) {
    const row = view.rows[i]!;
    if (viewerKind(row)) return row;
  }
  const more = step > 0 ? view.rows_start + view.rows.length < view.row_count : view.rows_start > 0;
  return more ? "beyond" : null;
}
