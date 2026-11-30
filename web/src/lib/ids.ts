import type { Row, SavedSearch, SavedSearchKey } from "./types";

/** The identity of a Hit as the model wants it back: its Source and Published path. */
export function hitKey(row: Pick<Row, "source" | "hit">): { source: string; published_path: string } {
  return { source: row.source, published_path: row.hit.path };
}

export function sameHit(row: Pick<Row, "source" | "hit">, key: { source: string; published_path: string } | null): boolean {
  return key !== null && key.source === row.source && key.published_path === row.hit.path;
}

/** The identity of a Saved search as the model wants it back. */
export function savedKey(s: Pick<SavedSearch, "store" | "name" | "id">): SavedSearchKey {
  return { store: s.store, name: s.name, id: s.id };
}

export function sameSaved(a: SavedSearchKey | null, s: Pick<SavedSearch, "name" | "id">): boolean {
  return a !== null && a.name === s.name && a.id === s.id;
}
