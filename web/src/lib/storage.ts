import type { SavedSearch, ViewSettings } from "./types";

/** The subset of `Storage` the app uses. */
export interface KeyValueStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export const HISTORY_LIMIT = 100;

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** A stored entry the model can take: a name, a Query text and view settings that are an object (if any). */
export function isSavedSearch(value: unknown): value is SavedSearch {
  return (
    isObject(value) &&
    typeof value.name === "string" &&
    value.name.trim() !== "" &&
    typeof value.query === "string" &&
    (value.view_settings === undefined || isObject(value.view_settings)) &&
    (value.store === undefined || value.store === "Local")
  );
}

/** Browser-local state, namespaced by the base path so two Servers on one origin do not mix. */
export class LocalState {
  constructor(
    private store: KeyValueStore,
    private namespace: string,
  ) {}

  private key(name: string): string {
    return `locate64:${this.namespace}:${name}`;
  }

  private read<T>(name: string): T | null {
    try {
      const text = this.store.getItem(this.key(name));
      return text === null ? null : (JSON.parse(text) as T);
    } catch {
      return null;
    }
  }

  private write(name: string, value: unknown): void {
    try {
      this.store.setItem(this.key(name), JSON.stringify(value));
    } catch {
      // storage full or blocked: the setting is not remembered
    }
  }

  /** The stored view settings of a Database, in the wire shape; the model sanitises them. */
  viewSettings(database: string): ViewSettings | null {
    const stored = this.read<unknown>(`view:${database}`);
    return isObject(stored) ? (stored as unknown as ViewSettings) : null;
  }

  saveViewSettings(database: string, settings: ViewSettings): void {
    this.write(`view:${database}`, settings);
  }

  history(): string[] {
    const list = this.read<unknown>("history");
    return Array.isArray(list) ? list.filter((q): q is string => typeof q === "string") : [];
  }

  /** The Query becomes the most recent entry: an equal one is removed, at most HISTORY_LIMIT are kept. */
  appendHistory(query: string): void {
    const list = this.history().filter((q) => q !== query);
    list.push(query);
    this.write("history", list.slice(-HISTORY_LIMIT));
  }

  /** The stored local Saved searches that are well formed, and how many entries were not. */
  localSavedSearches(): { searches: SavedSearch[]; skipped: number } {
    const list = this.read<unknown>("saved-searches");
    if (!Array.isArray(list)) return { searches: [], skipped: 0 };
    const searches = list.filter(isSavedSearch);
    return { searches, skipped: list.length - searches.length };
  }

  /** Stores a local Saved search, replacing the one of the same name. */
  saveLocalSearch(search: SavedSearch): void {
    const list = this.localSavedSearches().searches.filter((s) => s.name !== search.name);
    list.push({ ...search, store: "Local", id: null });
    this.write("saved-searches", list);
  }

  language(): "en" | "de" | null {
    const code = this.read<string>("language");
    return code === "en" || code === "de" ? code : null;
  }

  saveLanguage(code: "en" | "de"): void {
    this.write("language", code);
  }
}
