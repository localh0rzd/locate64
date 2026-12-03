/**
 * Mutual exclusion between tabs (Web Locks), so two tabs never open the same
 * OPFS file for writing, and a sign-out wipe never runs under a sync.
 * `shared` holders may overlap each other; an `exclusive` one is alone.
 */
export interface Locks {
  request<T>(name: string, mode: "shared" | "exclusive", signal: AbortSignal | undefined, work: () => Promise<T>): Promise<T>;
}

export interface LockManagerLike {
  request(
    name: string,
    options: { mode: "shared" | "exclusive"; signal?: AbortSignal },
    callback: () => Promise<unknown>,
  ): Promise<unknown>;
}

/** Web Locks: shared by every tab and Worker of the origin. A waiting request rejects when `signal` aborts. */
export function webLocks(manager: LockManagerLike): Locks {
  return {
    request: (name, mode, signal, work) =>
      manager.request(name, signal ? { mode, signal } : { mode }, work) as Promise<Awaited<ReturnType<typeof work>>>,
  };
}

interface Entry {
  readers: number;
  writer: boolean;
  waiters: { mode: "shared" | "exclusive"; go: () => void }[];
}

/**
 * The same rules inside one Worker, for browsers without Web Locks. Tabs do not
 * see each other then: two tabs syncing one Database can collide on the files
 * (the second to open a file fails and its sync reports an error).
 */
export function processLocks(): Locks {
  const entries = new Map<string, Entry>();
  const pump = (entry: Entry) => {
    while (entry.waiters.length > 0) {
      const next = entry.waiters[0]!;
      if (entry.writer || (next.mode === "exclusive" && entry.readers > 0)) return;
      entry.waiters.shift();
      if (next.mode === "exclusive") entry.writer = true;
      else entry.readers++;
      next.go();
    }
  };
  return {
    request(name, mode, signal, work) {
      let entry = entries.get(name);
      if (!entry) entries.set(name, (entry = { readers: 0, writer: false, waiters: [] }));
      const held = entry;
      return new Promise((resolve, reject) => {
        const go = () => {
          if (signal) signal.removeEventListener("abort", onAbort);
          work().then(resolve, reject).finally(() => {
            if (mode === "exclusive") held.writer = false;
            else held.readers--;
            pump(held);
            if (!held.writer && held.readers === 0 && held.waiters.length === 0) entries.delete(name);
          });
        };
        const waiter = { mode, go };
        const onAbort = () => {
          const at = held.waiters.indexOf(waiter);
          if (at >= 0) {
            held.waiters.splice(at, 1);
            reject(new DOMException("aborted", "AbortError"));
            pump(held);
          }
        };
        if (signal?.aborted) return reject(new DOMException("aborted", "AbortError"));
        signal?.addEventListener("abort", onAbort, { once: true });
        held.waiters.push(waiter);
        pump(held);
      });
    },
  };
}
