import type { KeyValueStore } from "../storage";
import type { StoreKey } from "./opfs";

/**
 * Which Databases the browser expected to find a Synced index of at the next visit (the model's `PersistSearchLocally`).
 * One entry per Server origin and User, as the Synced index is, so it never says anything about another User's data;
 * sign-out removes it with the data. The key holds the pair as JSON, so no name can run into another.
 */
export class SearchLocallyStore {
  constructor(
    private store: KeyValueStore,
    private key: StoreKey,
  ) {}

  private name(): string {
    return `locate64:search-locally:${JSON.stringify([this.key.server, this.key.user])}`;
  }

  load(): string[] {
    try {
      const text = this.store.getItem(this.name());
      const list: unknown = text === null ? null : JSON.parse(text);
      return Array.isArray(list) ? list.filter((s): s is string => typeof s === "string") : [];
    } catch {
      return [];
    }
  }

  /**
   * Adds and removes Databases from what the entry holds now (not from what this tab last saw), so that another tab's
   * toggles are not undone; the entry is removed when nothing is left. A Database in neither list is never touched.
   */
  apply(added: string[], removed: string[]): void {
    if (added.length === 0 && removed.length === 0) return;
    try {
      const gone = new Set(removed);
      const now = [...new Set([...this.load(), ...added])].filter((id) => !gone.has(id));
      if (now.length === 0) this.store.removeItem(this.name());
      else this.store.setItem(this.name(), JSON.stringify(now));
    } catch {
      // storage full or blocked: the next visit has nothing to expect
    }
  }

  clear(): void {
    try {
      this.store.removeItem(this.name());
    } catch {
      // blocked storage: nothing was kept
    }
  }
}
