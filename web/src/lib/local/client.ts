import type { StoreKey } from "./opfs";
import type { ResultOf, WorkerMessage, WorkerRequest } from "./protocol";
import type { SearchRequest, SyncRequest } from "./service";

/** The part of a `Worker` the client uses. */
export interface WorkerLike {
  postMessage(message: WorkerRequest): void;
  terminate(): void;
  onmessage: ((event: { data: WorkerMessage }) => void) | null;
  onerror: ((event: unknown) => void) | null;
  onmessageerror?: ((event: unknown) => void) | null;
}

/** Why local search cannot work in this browser (or right now). */
export type Unavailable = "no-worker" | "no-opfs" | "opfs-refused" | "wasm-failed" | "start-failed" | "start-timeout" | "crashed";

export type ClientState = { state: "starting" } | { state: "ready" } | { state: "unavailable"; reason: Unavailable };

/** A request failed in the Worker (`kind` is the engine's), or the Worker is not there. */
export class LocalError extends Error {
  constructor(
    readonly kind: string,
    readonly detail: { id: string; args?: unknown } | null = null,
  ) {
    super(kind);
  }
}

interface Pending {
  resolve(value: unknown): void;
  reject(error: LocalError): void;
  progress?: (percent: number) => void;
}

export interface ClientOptions {
  /** How long the Worker has to say it is ready before the client calls it unavailable. */
  startTimeoutMs?: number;
  setTimeout?: (fn: () => void, ms: number) => unknown;
  clearTimeout?: (handle: unknown) => void;
}

export const START_TIMEOUT_MS = 20_000;

/**
 * The page's end of the Worker: typed requests, progress, cancellation and a
 * clear `unavailable` state. A Worker that fails to start, is refused OPFS, or
 * dies makes every pending and later request fail at once with a `LocalError`,
 * never hang.
 */
export class LocalClient {
  private worker: WorkerLike | null = null;
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private current: ClientState = { state: "starting" };
  private listeners = new Set<(state: ClientState) => void>();
  private timer: unknown = null;
  private opts: Required<ClientOptions>;
  private readyWaiters: (() => void)[] = [];
  private busyListeners = new Set<(database: string, busy: boolean) => void>();
  /** The Sources the Worker has said it is busy with and not yet free of. */
  private busyWith: string[] = [];

  constructor(
    private create: () => WorkerLike,
    options: ClientOptions = {},
  ) {
    this.opts = {
      startTimeoutMs: options.startTimeoutMs ?? START_TIMEOUT_MS,
      setTimeout: options.setTimeout ?? ((fn, ms) => setTimeout(fn, ms)),
      clearTimeout: options.clearTimeout ?? ((h) => clearTimeout(h as number)),
    };
  }

  get state(): ClientState {
    return this.current;
  }

  /** Called when the state changes (ready, unavailable). */
  onState(listener: (state: ClientState) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  /**
   * Called when the Worker starts (`true`) or ends (`false`) loading or assembling the Synced index of a Database: it
   * answers nothing else meanwhile. A new listener is told at once of each Database already busy. A Worker that dies
   * reports free for each Database it was busy with.
   */
  onBusy(listener: (database: string, busy: boolean) => void): () => void {
    for (const database of this.busyWith) listener(database, true);
    this.busyListeners.add(listener);
    return () => this.busyListeners.delete(listener);
  }

  private reportBusy(database: string, busy: boolean): void {
    if (busy) this.busyWith.push(database);
    else {
      const at = this.busyWith.indexOf(database);
      if (at < 0) return;
      this.busyWith.splice(at, 1);
    }
    for (const listener of this.busyListeners) listener(database, busy);
  }

  /** Starts the Worker (once). Resolves with the state it settles in. */
  start(): Promise<ClientState> {
    if (!this.worker && this.current.state === "starting") {
      try {
        const worker = this.create();
        this.worker = worker;
        worker.onmessage = (e) => this.receive(e.data);
        worker.onerror = () => this.fail("start-failed");
        worker.onmessageerror = () => this.fail("crashed");
        this.timer = this.opts.setTimeout(() => this.fail("start-timeout"), this.opts.startTimeoutMs);
      } catch {
        this.fail("no-worker");
      }
    }
    return new Promise((resolve) => {
      if (this.current.state !== "starting") resolve(this.current);
      else this.readyWaiters.push(() => resolve(this.current));
    });
  }

  private set(state: ClientState): void {
    this.current = state;
    if (this.timer !== null) this.opts.clearTimeout(this.timer);
    this.timer = null;
    for (const listener of this.listeners) listener(state);
    for (const wake of this.readyWaiters.splice(0)) wake();
  }

  private fail(reason: Unavailable): void {
    if (this.current.state === "unavailable") return;
    const wasReady = this.current.state === "ready";
    this.worker?.terminate();
    this.worker = null;
    this.set({ state: "unavailable", reason: wasReady ? "crashed" : reason });
    for (const database of [...this.busyWith]) this.reportBusy(database, false);
    for (const [id, p] of [...this.pending]) {
      this.pending.delete(id);
      p.reject(new LocalError("unavailable"));
    }
  }

  private receive(m: WorkerMessage): void {
    if ("id" in m) {
      const p = this.pending.get(m.id);
      if (!p) return; // a late answer of something cancelled
      if (m.type === "progress") p.progress?.(m.percent);
      else {
        this.pending.delete(m.id);
        if (m.type === "result") p.resolve(m.value);
        else p.reject(new LocalError(m.kind, m.message));
      }
    } else if (m.type === "busy" || m.type === "free") this.reportBusy(m.database, m.type === "busy");
    else if (m.type === "ready" && this.current.state === "starting") this.set({ state: "ready" });
    else if (m.type === "unavailable") this.fail(m.reason as Unavailable);
  }

  private async call<K extends keyof ResultOf>(
    build: (id: number) => WorkerRequest,
    options: { progress?: (percent: number) => void; signal?: AbortSignal; cancelled?: ResultOf[K] } = {},
  ): Promise<ResultOf[K]> {
    const state = await this.start();
    if (state.state !== "ready" || !this.worker) throw new LocalError("unavailable");
    const id = this.nextId++;
    return new Promise<ResultOf[K]>((resolve, reject) => {
      const signal = options.signal;
      const onAbort = () => {
        if (!this.pending.delete(id)) return;
        this.worker?.postMessage({ id: this.nextId++, op: "cancel", target: id });
        if (options.cancelled !== undefined) resolve(options.cancelled);
        else reject(new LocalError("cancelled"));
      };
      if (signal?.aborted) return reject(new LocalError("cancelled"));
      this.pending.set(id, {
        resolve: (v) => {
          signal?.removeEventListener("abort", onAbort);
          resolve(v as ResultOf[K]);
        },
        reject: (e) => {
          signal?.removeEventListener("abort", onAbort);
          reject(e);
        },
        ...(options.progress ? { progress: options.progress } : {}),
      });
      signal?.addEventListener("abort", onAbort, { once: true });
      this.worker!.postMessage(build(id));
    });
  }

  /** Syncs a Database; `signal` abort cancels it (the answer is then `{status: "cancelled"}`). */
  sync(request: SyncRequest, onProgress: (percent: number) => void, signal?: AbortSignal): Promise<ResultOf["sync"]> {
    return this.call<"sync">((id) => ({ id, op: "sync", request }), { progress: onProgress, ...(signal ? { signal } : {}), cancelled: { status: "cancelled" } });
  }

  restore(request: { key: StoreKey; base: string; database: string }): Promise<ResultOf["restore"]> {
    return this.call<"restore">((id) => ({ id, op: "restore", request }));
  }

  discard(request: { key: StoreKey; database: string }): Promise<null> {
    return this.call<"discard">((id) => ({ id, op: "discard", request }));
  }

  /** Deletes all of a User's data on a Server. */
  wipe(key: StoreKey): Promise<null> {
    return this.call<"wipe">((id) => ({ id, op: "wipe", key }));
  }

  stored(request: { key: StoreKey; database: string }): Promise<number> {
    return this.call<"stored">((id) => ({ id, op: "stored", request }));
  }

  /** `signal` abort drops the answer: the promise rejects with kind `cancelled` and a late result is ignored. */
  search(request: SearchRequest, signal?: AbortSignal): Promise<ResultOf["search"]> {
    return this.call<"search">((id) => ({ id, op: "search", request }), signal ? { signal } : {});
  }

  /** Ends the Worker. Pending requests fail. */
  close(): void {
    this.fail("crashed");
  }
}
