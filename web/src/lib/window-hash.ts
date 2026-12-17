/** The Window state in the address: the two models' parts joined, and written in place once the window is quiet. */

/** The two models' non-empty `window_state` parts, joined with `&`. */
export function joinFragments(...parts: string[]): string {
  return parts.filter((p) => p !== "").join("&");
}

function stripHash(hash: string): string {
  return hash.replace(/^#/, "");
}

/** The hash a page loaded on `route` hands to the models (without `#`); only the search window and Settings routes have a Window state. */
export function restorableFragment(route: string, hash: string): string {
  if (route !== "" && route !== "settings") return "";
  return stripHash(hash);
}

export interface HashEnv {
  location: { pathname: string; search: string; hash: string };
  history: { state: unknown; replaceState(state: unknown, title: string, url: string): void };
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

/** Writes the fragment to `location.hash` with `replaceState` (never a new history entry) when it differs, once no update came for `delay` ms. */
export class HashWriter {
  private timer: unknown = null;
  private wanted: string | null = null;

  constructor(
    private env: HashEnv,
    private delay = 300,
  ) {}

  update(fragment: string): void {
    // the same fragment again (a stream of views) must not push the write back
    if (fragment === this.wanted && this.timer !== null) return;
    this.drop();
    this.wanted = fragment;
    if (fragment === this.current()) return;
    this.timer = this.env.setTimeout(() => this.flush(), this.delay);
  }

  /** Writes the latest fragment now, if it differs. */
  flush(): void {
    const fragment = this.wanted;
    this.drop();
    if (fragment === null || fragment === this.current()) return;
    const { pathname, search } = this.env.location;
    this.env.history.replaceState(this.env.history.state, "", pathname + search + (fragment ? "#" + fragment : ""));
  }

  /** Forgets what is pending (the window is gone). */
  cancel(): void {
    this.drop();
    this.wanted = null;
  }

  private drop(): void {
    if (this.timer !== null) this.env.clearTimeout(this.timer);
    this.timer = null;
  }

  private current(): string {
    return stripHash(this.env.location.hash);
  }
}
