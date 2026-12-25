/**
 * The web app's side of the Navigation history: the search-window model says how deep the window is, this pushes, goes back or
 * updates. Everything the app reads or writes in `history.state` goes through here.
 */
import { samePrincipal, type Principal } from "./principal";

/** What the web app records in each entry's `history.state`. */
export interface EntryState {
  /** The model's `navigation_depth` when the entry was left or last updated. */
  depth: number;
  /** Whose window the entry belongs to; `null`: not known. */
  principal: Principal | null;
  /** The depth of the entry below, when this window pushed this one from it (Back goes there); `null`: not known. */
  below: number | null;
  /** The Settings dialog's entry, pushed over the search window's (closing it goes back one). */
  settingsOverSearch?: boolean;
}

function asRecord(state: unknown): Record<string, unknown> | null {
  return typeof state === "object" && state !== null ? (state as Record<string, unknown>) : null;
}

export function entryOf(state: unknown): EntryState | null {
  const s = asRecord(state);
  if (s === null || typeof s.depth !== "number") return null;
  return { depth: s.depth, principal: principalOf(state), below: typeof s.below === "number" ? s.below : null, settingsOverSearch: s.settingsOverSearch === true };
}

/** The principal an entry records, if any (also on an entry without a depth). */
export function principalOf(state: unknown): Principal | null {
  const p = asRecord(asRecord(state)?.principal);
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

export interface NavigationEnv {
  location: { pathname: string; search: string; hash: string };
  history: {
    state: unknown;
    pushState(state: unknown, title: string, url: string | URL): void;
    replaceState(state: unknown, title: string, url: string | URL): void;
    back(): void;
    forward(): void;
  };
}

export type StepResult = "pushed" | "back" | "updated" | "same";

export class NavigationHistory {
  private ownBack = false;
  // The open Settings dialog's entry was pushed over the search window: it lies ahead of the entry Back reaches, else behind.
  private overSearch = false;
  private returning = false;

  constructor(private env: NavigationEnv) {}

  /**
   * The window is `depth` deep now. Deeper: `beforeLeave` (the pending hash write goes out, so the entry left keeps its state), then a
   * new entry with `fragment`. Shallower: `beforeLeave`, then back one entry when the one below has that depth, else the current entry
   * is updated.
   */
  step(depth: number, fragment: string, who: Principal, beforeLeave: () => void): StepResult {
    // the entry gone back to is not reached yet: the views before its `popstate` still show the depth that is being left
    if (this.ownBack || this.returning) return "same";
    const current = entryOf(this.env.history.state);
    if (current === null) {
      this.record(depth, who, null);
      return "updated";
    }
    if (depth === current.depth) return "same";
    if (depth > current.depth) {
      beforeLeave();
      const { pathname, search } = this.env.location;
      this.env.history.pushState({ depth, principal: who, below: current.depth }, "", pathname + search + (fragment ? "#" + fragment : ""));
      return "pushed";
    }
    if (current.below === depth) {
      this.goBack(beforeLeave);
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

  /**
   * Goes back one entry: `beforeLeave` first (the pending hash write goes out), and the `popstate` that follows is the app's own, not
   * the User's (`takeOwnBack`): the entry reached shows the window already.
   */
  goBack(beforeLeave: () => void = () => {}): void {
    beforeLeave();
    this.ownBack = true;
    this.env.history.back();
  }

  /** Whether the `popstate` that just arrived is the one of an own `back()` (or `leaveSettings`). */
  takeOwnBack(): boolean {
    const own = this.ownBack;
    this.ownBack = false;
    return own;
  }

  /** The current entry is the open Settings dialog's: which way leads back to it is remembered. */
  rememberSettingsEntry(): void {
    this.overSearch = this.isSettingsOverSearch();
  }

  /**
   * One step towards the open dialog's entry, which a Back or Forward left (a `popstate` cannot be refused). Never a push: Chrome's
   * Back skips an entry added without a user gesture, and would leave the web app.
   */
  returnToSettings(): void {
    this.returning = true;
    if (this.overSearch) this.env.history.forward();
    else this.env.history.back();
  }

  /** A step back to the dialog's entry is under way. */
  get returningToSettings(): boolean {
    return this.returning;
  }

  /** The dialog's entry is reached, or there is no window left to return to. */
  endReturn(): void {
    this.returning = false;
  }

  /** The dialog closed while its entry was being returned to: from there to the search window's again, as an own step (`takeOwnBack`). */
  leaveSettings(): void {
    this.ownBack = true;
    if (this.overSearch) this.env.history.back();
    else this.env.history.forward();
  }

  /** Whether the current entry shows `who` its Window state (see `entryRestorable`; `null`: signed out). */
  restorableFor(who: Principal | null): boolean {
    return entryRestorable(this.env.history.state, this.env.location.hash, who);
  }

  /** Whether the current entry records a principal (a window of this web UI wrote it). */
  recordsPrincipal(): boolean {
    return principalOf(this.env.history.state) !== null;
  }

  /** The current entry is the Settings dialog's, pushed over the search window. */
  isSettingsOverSearch(): boolean {
    return asRecord(this.env.history.state)?.settingsOverSearch === true;
  }

  /** The Settings dialog's entry: the search window's, marked, with `url` (the hash included). */
  pushSettings(url: string): void {
    this.overSearch = true;
    this.env.history.pushState({ ...(asRecord(this.env.history.state) ?? {}), settingsOverSearch: true }, "", url);
  }

  /** A new entry that records nothing. */
  pushPlain(url: string | URL): void {
    this.env.history.pushState({}, "", url);
  }

  /** The current entry is replaced by one that records nothing (the address cleaned, a followed link, a sign-out). */
  replacePlain(url: string | URL): void {
    this.env.history.replaceState({}, "", url);
  }

  /** The address changes in place; the entry keeps what it records. */
  replaceUrl(url: string | URL): void {
    this.env.history.replaceState(this.env.history.state, "", url);
  }

  private record(depth: number, who: Principal, below: number | null): void {
    const { pathname, search, hash } = this.env.location;
    this.env.history.replaceState({ ...(asRecord(this.env.history.state) ?? {}), depth, principal: who, below }, "", pathname + search + hash);
  }
}
