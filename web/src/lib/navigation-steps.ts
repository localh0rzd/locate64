/** Steps through the Navigation history: the search-window model says how deep the window is, this pushes, goes back or updates. */
import { samePrincipal, type Principal } from "./principal";

/** What the web app records in each entry's `history.state`. */
export interface EntryState {
  /** The model's `navigation_depth` when the entry was left or last updated. */
  depth: number;
  /** Whose window the entry belongs to; `null`: not known. */
  principal: Principal | null;
  /** The depth of the entry below, when this window pushed this one from it (Back goes there); `null`: not known. */
  below: number | null;
}

export function entryOf(state: unknown): EntryState | null {
  if (typeof state !== "object" || state === null) return null;
  const s = state as Record<string, unknown>;
  if (typeof s.depth !== "number") return null;
  return { depth: s.depth, principal: principalOf(state), below: typeof s.below === "number" ? s.below : null };
}

/** The principal an entry records, if any (also on an entry without a depth). */
export function principalOf(state: unknown): Principal | null {
  if (typeof state !== "object" || state === null) return null;
  const p = (state as Record<string, unknown>).principal as Partial<Principal> | undefined;
  if (typeof p?.viewer !== "string") return null;
  return { viewer: p.viewer, username: typeof p.username === "string" ? p.username : null };
}

/**
 * Whether an entry's Window state may be shown to `who` (`null`: signed out). Another principal's entry never is; signed out, no
 * entry with a hash is; an entry that records no principal (an OIDC return, a typed address) is.
 */
export function entryRestorable(state: unknown, hash: string, who: Principal | null): boolean {
  if (who === null) return hash.replace(/^#/, "") === "";
  const recorded = principalOf(state);
  return recorded === null || samePrincipal(recorded, who);
}

export interface StepEnv {
  location: { pathname: string; search: string; hash: string };
  history: {
    state: unknown;
    pushState(state: unknown, title: string, url: string): void;
    replaceState(state: unknown, title: string, url: string): void;
    back(): void;
  };
}

export type StepResult = "pushed" | "back" | "updated" | "same";

export class NavigationSteps {
  private ownBack = false;

  constructor(private env: StepEnv) {}

  /**
   * The window is `depth` deep now. Deeper: `beforePush` (the pending hash write goes out, so the entry left keeps its state), then a
   * new entry with `fragment`. Shallower: back one entry when the one below has that depth, else the current entry is updated.
   */
  step(depth: number, fragment: string, who: Principal, beforePush: () => void): StepResult {
    // the entry gone back to is not reached yet: the views before its `popstate` still show the depth that is being left
    if (this.ownBack) return "same";
    const current = entryOf(this.env.history.state);
    if (current === null) {
      this.record(depth, who, null);
      return "updated";
    }
    if (depth === current.depth) return "same";
    if (depth > current.depth) {
      beforePush();
      const { pathname, search } = this.env.location;
      this.env.history.pushState({ depth, principal: who, below: current.depth }, "", pathname + search + (fragment ? "#" + fragment : ""));
      return "pushed";
    }
    if (current.below === depth) {
      this.ownBack = true;
      this.env.history.back();
      return "back";
    }
    this.record(depth, who, current.below);
    return "updated";
  }

  /** The window is `depth` deep and the current entry shows it (after a load or a Back): the entry records that, the address stays. */
  adopt(depth: number, who: Principal): void {
    const current = entryOf(this.env.history.state);
    if (current !== null && current.depth === depth && samePrincipal(current.principal, who)) return;
    this.record(depth, who, current?.below ?? null);
  }

  /** Whether the `popstate` that just arrived is the one of this object's own `back()`. */
  takeOwnBack(): boolean {
    const own = this.ownBack;
    this.ownBack = false;
    return own;
  }

  private record(depth: number, who: Principal, below: number | null): void {
    const { pathname, search, hash } = this.env.location;
    const kept = typeof this.env.history.state === "object" && this.env.history.state !== null ? this.env.history.state : {};
    this.env.history.replaceState({ ...kept, depth, principal: who, below }, "", pathname + search + hash);
  }
}
