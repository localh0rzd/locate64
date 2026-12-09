/** Calls `set` with whether the media query matches now and whenever that changes; the returned function stops it. */
export function watchMedia(query: string, set: (matches: boolean) => void): () => void {
  const list = window.matchMedia?.(query);
  if (!list) return () => {};
  set(list.matches);
  const changed = () => set(list.matches);
  list.addEventListener?.("change", changed);
  return () => list.removeEventListener?.("change", changed);
}

/** Below this width (CSS pixels) the toolbar has no view-mode segments: the View menu has them. The same 560px is the `@media` breakpoint in app.css that hides the pane buttons' labels: keep the two together. */
export const NARROW_TOOLBAR_QUERY = "(max-width: 559.98px)";
/** Below 1024px (portrait tablets and narrower) the sidebar and the Preview start closed. */
export const SMALL_SCREEN_QUERY = "(max-width: 1023.98px)";
