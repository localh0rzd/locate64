import type { LocalClient, ClientState } from "./client";
import { LocalError } from "./client";
import type { StoreKey } from "./opfs";
import type { ModelCommand, ModelEvent, Order } from "../types";

type Sent = (event: ModelEvent) => void;

/** `StorageProblem` of the model. */
export type StorageProblem = "Refused" | "Evicted" | "Unavailable";

/** What the page tells the controller about itself. */
export interface LocalDeps {
  client: Pick<LocalClient, "sync" | "restore" | "discard" | "wipe" | "stored" | "search" | "start" | "state" | "close">;
  /** Deletes the User's OPFS data without the Worker (it never started, or is gone). */
  wipeDirect(key: StoreKey): Promise<void>;
  /** Deletes one Database's OPFS data without the Worker (it failed to do it). */
  discardDirect(key: StoreKey, database: string): Promise<void>;
  key: StoreKey;
  base: string;
  send: Sent;
  /** Milliseconds since the Unix epoch. */
  now: () => number;
  timeZone: string | null;
  /** `navigator.storage.persist()`: whether the browser will keep the data. Unset: the browser cannot say. */
  persist?: () => Promise<boolean>;
  /** Whether to keep the folded-name Chunks a Database has (default: yes, as the native client does). */
  foldedNames?: (database: string) => boolean;
  /** How long sign-out, and a direct deletion from the page, wait for it before giving up. */
  wipeTimeoutMs?: number;
  setTimeout?: (fn: () => void, ms: number) => unknown;
  clearTimeout?: (handle: unknown) => void;
}

interface Active {
  controller: AbortController;
}

export const WIPE_TIMEOUT_MS = 5_000;

/**
 * Carries out the model's sync and local-search commands through the Worker
 * and answers with the model's events. Whether to sync (metered, confirmation,
 * Guest) is the model's decision. What this adds is the translation of what
 * the Worker reports into the model's vocabulary: a full disk or a state from
 * a newer build is a storage warning, a withdrawn Database is an index that is
 * gone, a sync another tab cancelled is a failed one. After sign-out began
 * (`wipe`), it does nothing any more.
 */
export class LocalSearch {
  private syncs = new Map<string, Active>();
  private searches = new Map<string, Active>();
  private persisted: Promise<boolean> | null = null;
  private closed = false;
  /** Sign-out began: whatever is still running or arrives is dropped. */
  private ended = false;

  constructor(private deps: LocalDeps) {}

  /** Executes a command if it is a sync or local-search one; false for any other. */
  handle(command: ModelCommand): boolean {
    const ours =
      "SyncSource" in command || "SyncNow" in command || "CancelSync" in command || "DiscardSyncedIndex" in command || "RunLocalSearch" in command;
    if (ours && this.ended) return true;
    if ("SyncSource" in command) void this.sync(command.SyncSource.source);
    else if ("SyncNow" in command) void this.sync(command.SyncNow.source);
    else if ("CancelSync" in command) this.cancelSync(command.CancelSync.source);
    else if ("DiscardSyncedIndex" in command) void this.discard(command.DiscardSyncedIndex.source);
    else if ("RunLocalSearch" in command) void this.search(command.RunLocalSearch);
    else return false;
    return true;
  }

  private storage(source: string, problem: StorageProblem | null): void {
    this.deps.send({ SourceStorageChanged: { source, problem } });
  }

  /** Asks the browser once to keep the data; a refusal is a warning on every Database that has some. */
  private async keepData(sources: () => string[]): Promise<void> {
    if (!this.deps.persist) return;
    this.persisted ??= this.deps.persist().catch(() => false);
    const kept = await this.persisted;
    if (this.closed) return;
    for (const source of sources()) this.storage(source, kept ? null : "Refused");
  }

  private unavailable(source: string, error: unknown): boolean {
    if (error instanceof LocalError && error.kind === "unavailable") {
      this.storage(source, "Unavailable");
      return true;
    }
    return false;
  }

  /** Starts a sync of a Database (the model decided it should run). */
  async sync(source: string): Promise<void> {
    if (this.ended) return;
    this.syncs.get(source)?.controller.abort();
    const controller = new AbortController();
    this.syncs.set(source, { controller });
    const { key, base } = this.deps;
    try {
      const outcome = await this.deps.client.sync(
        { key, base, database: source, foldedNames: this.deps.foldedNames?.(source) ?? true },
        (percent) => {
          if (!controller.signal.aborted) this.deps.send({ SyncProgressChanged: { source, percent } });
        },
        controller.signal,
      );
      if (controller.signal.aborted || this.closed) return;
      switch (outcome.status) {
        case "synced":
        case "up-to-date":
          this.deps.send({ SyncFinished: { source } });
          this.deps.send({ LastSyncedChanged: { source, age_secs: this.ageOf(outcome.lastSynced) } });
          this.storage(source, null);
          void this.keepData(() => [source]);
          break;
        case "cancelled":
          // This controller did not abort it (that returned above): another tab's wipe or discard did, and the model waits for an end.
          this.deps.send({ SyncFailed: { source } });
          break;
        case "failed":
          // The Server withdrew the Database: its index was deleted, so there is no last-synced age any more.
          if (outcome.kind === "access-withdrawn") this.deps.send({ LastSyncedChanged: { source, age_secs: null } });
          this.deps.send({ SyncFailed: { source } });
          if (outcome.kind === "quota" || outcome.kind === "newer-build") this.storage(source, "Unavailable");
          break;
      }
    } catch (e) {
      if (controller.signal.aborted || this.closed) return;
      this.deps.send({ SyncFailed: { source } });
      this.unavailable(source, e);
    } finally {
      if (this.syncs.get(source)?.controller === controller) this.syncs.delete(source);
    }
  }

  private ageOf(lastSynced: number): number {
    return Math.max(0, Math.floor(this.deps.now() / 1000) - lastSynced);
  }

  /** The model abandoned a sync: nothing it reports is wanted any more. */
  cancelSync(source: string): void {
    this.syncs.get(source)?.controller.abort();
    this.syncs.delete(source);
  }

  /** "Search locally" was turned off: stop any sync and delete the Database's Chunks. */
  async discard(source: string): Promise<void> {
    this.cancelSync(source);
    this.searches.get(source)?.controller.abort();
    this.searches.delete(source);
    let failed = false;
    try {
      await this.deps.client.discard({ key: this.deps.key, database: source });
    } catch {
      // The Worker could not do it (it crashed, or the engine trapped): delete from the page.
      try {
        await this.bounded(this.deps.discardDirect(this.deps.key, source));
      } catch {
        failed = true;
      }
    }
    if (!this.closed) this.storage(source, failed ? "Unavailable" : null);
  }

  /** Searches a Database's Synced index; a newer search of the Source drops this one's answer. */
  async search(command: SearchCommand): Promise<void> {
    if (this.ended) return;
    const source = command.source;
    this.searches.get(source)?.controller.abort();
    const controller = new AbortController();
    this.searches.set(source, { controller });
    const started = this.deps.now();
    const empty = () => this.deps.send({ LocalHitsReceived: { generation: command.generation, source, hits: [], capped: false } });
    try {
      const answer = await this.deps.client.search(
        {
          key: this.deps.key,
          database: source,
          query: command.query,
          order: command.order,
          now: Math.floor(this.deps.now() / 1000),
          zone: this.deps.timeZone,
        },
        controller.signal,
      );
      if (controller.signal.aborted || this.closed) return;
      this.deps.send({ LocalHitsReceived: { generation: command.generation, source, hits: answer.hits, capped: answer.capped } });
      this.deps.send({ SearchTimed: { generation: command.generation, source, elapsed_ms: Math.max(0, this.deps.now() - started) } });
    } catch (e) {
      if (controller.signal.aborted || this.closed) return;
      if (e instanceof LocalError && (e.kind === "no-index" || e.kind === "index-removed")) {
        // The index is gone: the model must search this Source on the Server from now on. That comes first, so the empty answer
        // below belongs to a Query the model has already given up on instead of being shown as its result.
        this.deps.send({ LastSyncedChanged: { source, age_secs: null } });
        empty();
        // Deleted on purpose (a discard or a withdrawal, here or in another tab) is no storage problem; a vanished one is.
        if (e.kind === "no-index") this.storage(source, "Evicted");
        return;
      }
      // The model waits for an answer: an empty one, with the reason as a Source-health warning.
      empty();
      this.unavailable(source, e);
    } finally {
      if (this.searches.get(source)?.controller === controller) this.searches.delete(source);
    }
  }

  /**
   * At start-up: loads the Synced indexes the browser still holds. `expected`
   * is true for a Database the User had turned "search locally" on for: its
   * data missing then means the browser removed it.
   */
  async restore(databases: { id: string; expected: boolean }[]): Promise<void> {
    const kept: string[] = [];
    await Promise.all(
      databases.map(async ({ id, expected }) => {
        try {
          const outcome = await this.deps.client.restore({ key: this.deps.key, base: this.deps.base, database: id });
          if (this.closed) return;
          if (outcome.status === "restored") {
            this.deps.send({ SearchLocallyRestored: { source: id, age_secs: this.ageOf(outcome.lastSynced) } });
            this.storage(id, null);
            kept.push(id);
          } else if (outcome.status === "cancelled") {
            // Another tab deleted the data while this one loaded it: not restored, and nothing the browser took away.
            this.deps.send({ LastSyncedChanged: { source: id, age_secs: null } });
          } else if (expected) {
            this.storage(id, outcome.status === "newer-build" ? "Unavailable" : "Evicted");
          }
        } catch (e) {
          if (expected && !this.closed) this.unavailable(id, e);
        }
      }),
    );
    if (kept.length > 0) await this.keepData(() => kept);
  }

  /** How many bytes of a Database the browser already stores (for the confirmation after re-enabling). */
  async storedBytes(source: string): Promise<number | null> {
    try {
      return await this.deps.client.stored({ key: this.deps.key, database: source });
    } catch {
      return null;
    }
  }

  /**
   * Sign-out: deletes everything this User stored. Bounded: when the Worker does
   * not answer in time it is ended and the files are deleted from the page; when
   * that does not finish either, it gives up and says so by rejecting.
   */
  async wipe(): Promise<void> {
    this.ended = true;
    for (const a of this.syncs.values()) a.controller.abort();
    for (const a of this.searches.values()) a.controller.abort();
    this.syncs.clear();
    this.searches.clear();
    const { key, client } = this.deps;
    const state: ClientState = client.state;
    if (state.state === "ready") {
      try {
        await this.bounded(client.wipe(key));
        return;
      } catch {
        // A Worker that is stuck or failing is no use any more; it may be holding the very handles that block the deletion.
        client.close();
      }
    }
    await this.bounded(this.deps.wipeDirect(key));
  }

  private async bounded<T>(work: Promise<T>): Promise<T> {
    const setT = this.deps.setTimeout ?? ((fn, ms) => setTimeout(fn, ms));
    const clearT = this.deps.clearTimeout ?? ((h) => clearTimeout(h as number));
    let timer: unknown;
    const limit = new Promise<never>((_, reject) => {
      timer = setT(() => reject(new Error("wipe-timeout")), this.deps.wipeTimeoutMs ?? WIPE_TIMEOUT_MS);
    });
    try {
      return await Promise.race([work, limit]);
    } finally {
      clearT(timer);
    }
  }

  close(): void {
    this.closed = true;
    for (const a of this.syncs.values()) a.controller.abort();
    for (const a of this.searches.values()) a.controller.abort();
  }
}

interface SearchCommand {
  generation: number;
  source: string;
  query: string;
  order: Order;
}
