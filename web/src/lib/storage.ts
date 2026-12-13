import { cleanWidths, type DraggedWidths } from "./column-widths";
import type { Language, RemapRuleText, SavedSearch, StoredPreferences, ViewSettings, Viewer } from "./types";

/** The subset of `Storage` the app uses. */
export interface KeyValueStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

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

/**
 * Browser-local state, namespaced by the base path so two Servers on one origin do not mix.
 * The History and the local Saved searches belong to who is looking: the Guest's are kept
 * under their own keys, a signed-in User's under the keys they always had. Theme, language,
 * view settings, Remap rules and the dragged Details column widths are one set for both.
 */
export class LocalState {
  constructor(
    private store: KeyValueStore,
    private namespace: string,
    private viewer: Viewer = "user",
  ) {}

  /** The same storage, as seen by `viewer`. */
  as(viewer: Viewer): LocalState {
    return new LocalState(this.store, this.namespace, viewer);
  }

  private personal(name: string): string {
    return this.viewer === "guest" ? `guest:${name}` : name;
  }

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

  /** The widths the Details columns were dragged to (the host's own presentation, not the model's). */
  columnWidths(): DraggedWidths {
    return cleanWidths(this.read<unknown>("column-widths"));
  }

  saveColumnWidths(widths: DraggedWidths): void {
    this.write("column-widths", widths);
  }

  history(): string[] {
    const list = this.read<unknown>(this.personal("history"));
    return Array.isArray(list) ? list.filter((q): q is string => typeof q === "string") : [];
  }

  /** The whole History, most recent first, as the model says (it owns the limit). */
  saveHistory(entries: string[]): void {
    this.write(this.personal("history"), entries);
  }

  /** "Clear History" of Settings. */
  clearHistory(): void {
    this.remove(this.personal("history"));
  }

  /** What Settings keeps in the browser: defaults where nothing (valid) is stored. The language is the one the page reads at boot. */
  preferences(): StoredPreferences {
    const stored = this.read<unknown>("preferences");
    const o = isObject(stored) ? stored : {};
    const limit = o.history_limit;
    return {
      theme: o.theme === "Light" || o.theme === "Dark" ? o.theme : "System",
      language: this.language(),
      history_limit: typeof limit === "number" && Number.isInteger(limit) && limit >= 0 ? limit : null,
    };
  }

  savePreferences(preferences: StoredPreferences): void {
    this.write("preferences", { theme: preferences.theme, history_limit: preferences.history_limit });
    if (preferences.language) this.saveLanguage(preferences.language);
    else this.remove("language");
  }

  /** The Remap rules the browser keeps for a Server (the web app's own). */
  remapRules(server: string): RemapRuleText[] {
    const list = this.read<unknown>(`remap:${server}`);
    if (!Array.isArray(list)) return [];
    return list.filter(
      (r): r is RemapRuleText => isObject(r) && typeof r.from === "string" && typeof r.to === "string",
    ).map((r) => ({ from: r.from, to: r.to }));
  }

  saveRemapRules(server: string, rules: RemapRuleText[]): void {
    this.write(`remap:${server}`, rules);
  }

  /** The stored local Saved searches that are well formed, and how many entries were not. */
  localSavedSearches(): { searches: SavedSearch[]; skipped: number } {
    const list = this.read<unknown>(this.personal("saved-searches"));
    if (!Array.isArray(list)) return { searches: [], skipped: 0 };
    const searches = list.filter(isSavedSearch);
    return { searches, skipped: list.length - searches.length };
  }

  /** Stores a local Saved search, replacing the one of the same name. */
  saveLocalSearch(search: SavedSearch): void {
    const list = this.localSavedSearches().searches.filter((s) => s.name !== search.name);
    list.push({ ...search, store: "Local", id: null });
    this.write(this.personal("saved-searches"), list);
  }

  private remove(name: string): void {
    try {
      this.store.removeItem(this.key(name));
    } catch {
      // blocked storage: nothing to remove
    }
  }

  language(): Language | null {
    const code = this.read<string>("language");
    return code === "en" || code === "de" ? code : null;
  }

  saveLanguage(code: Language): void {
    this.write("language", code);
  }
}
