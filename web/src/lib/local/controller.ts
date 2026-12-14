import type { LocalClient, ClientState } from "./client";
import { LocalError } from "./client";
import type { SearchLocallyStore } from "./enabled";
import type { StoreKey } from "./opfs";
import type { ChannelMessage } from "./service";
import type { ModelCommand, ModelEvent, Order } from "../types";

type Sent = (event: ModelEvent) => void;

/** `StorageProblem` of the model. */
export type StorageProblem = "Refused" | "Evicted" | "Damaged" | "Unavailable";

/** The storage problem a restore answer that is not "restored" stands for. */
const PROBLEM_OF = { evicted: "Evicted", damaged: "Damaged", "newer-build": "Unavailable" } as const;

/** What the page tells the controller about itself. */
export interface LocalDeps {
  client: Pick<LocalClient, "sync" | "restore" | "discard" | "wipe" | "stored" | "search" | "start" | "state" | "close" | "onBusy">;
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
  /** The Export size of a Database in bytes, null when the Server cannot say. Unset: the confirmation is marked failed. */
  exportSize?: (database: string) => Promise<number | null>;
  /** The Export sizes the Databases list gives, by name, from one request (the Settings list; never builds an Export). Unset: unknown. */
  exportSizes?: () => Promise<Map<string, number>>;
  /** `navigator.storage.estimate()`: what the origin uses and may use. Unset: the browser cannot say. */
  estimate?: () => Promise<{ usage?: number; quota?: number }>;
  /** What the browser keeps of the toggles (`PersistSearchLocally`). Unset: nothing is kept. */
  enabled?: Pick<SearchLocallyStore, "load" | "apply" | "clear">;
  /** Hears the other tabs' deletions (the BroadcastChannel the Workers use); returns what stops listening. */
  onWipe?: (listener: (message: ChannelMessage) => void) => () => void;
  /** Who the Server says is signed in now (null: the Guest); rejects when it cannot say. Unset: nothing is deleted on the list's word. */
  currentUser?: () => Promise<string | null>;
  /** How long a restore may take before the row stops showing "loading" (default 2 minutes; a late answer still applies). */
  restoreTimeoutMs?: number;
  /** How long the check of who is signed in may take before nothing is deleted (default 5 s). */
  currentUserTimeoutMs?: number;
  /** How long the confirmation waits for the stored bytes before it shows the size alone (default 3 s). */
  storedTimeoutMs?: number;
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
/** A load takes 12 to 13 s at 10 million Entries, and may wait behind another tab sync. */
export const RESTORE_TIMEOUT_MS = 120_000;
const RESTORE_TIMED_OUT = "restore-timed-out";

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
  /** Deletions of a Database's data that have not ended, and the number of the latest storage estimate asked for. */
  private discards = new Set<Promise<void>>();
  private estimateRun = 0;
  private closed = false;
  /** Sign-out began: whatever is still running or arrives is dropped. */
  private ended = false;
  /** The Databases the model says are searched locally, last time it said. */
  private modelSet: string[] = [];
  private stopListening: (() => void) | null = null;
  private stopBusy: (() => void) | null = null;
  private createdAt: number;
  /** Databases whose restore is running. */
  private restoring = new Set<string>();
  /** Databases another tab's sign-out took while they were being restored: nothing about them is written back. */
  private dropped = new Set<string>();
  /** Databases the model turned on or off since the start: a late restore answer no longer applies to them. */
  private touched = new Set<string>();
  /** What stops each running time limit. */
  private timers = new Set<() => void>();

  constructor(private deps: LocalDeps) {
    this.createdAt = deps.now();
    this.stopListening =
      deps.onWipe?.((m) => {
        if (m.server === deps.key.server && m.user === deps.key.user && m.database === undefined) this.otherTabSignedOut(m.removedAt);
      }) ?? null;
    // The model searches the other Sources on the Server while the Worker is busy with one.
    this.stopBusy =
      deps.client.onBusy((database, busy) => {
        if (this.closed || this.ended) return;
        this.deps.send(busy ? { LocalEngineBusy: { source: database } } : { LocalEngineFree: { source: database } });
      });
  }

  /**
   * Another tab signed this User out: its deletion took the data and the kept toggles. This tab goes on (the same User may
   * sign in again), but what it searched locally is gone, so the model moves it to the Server, and nothing is written back.
   * A message about a deletion from before this controller existed (a late one) is not about its data.
   */
  private otherTabSignedOut(removedAt: number | undefined): void {
    if (this.closed || this.ended) return;
    if (removedAt !== undefined && removedAt < this.createdAt) return;
    for (const id of this.restoring) this.dropped.add(id);
    // One at a time: the model answers each event with what it keeps now, and that must not list the ones still to come as new.
    for (const source of [...this.modelSet]) {
      this.modelSet = this.modelSet.filter((id) => id !== source);
      this.deps.send({ LastSyncedChanged: { source, age_secs: null } });
    }
  }

  /** Executes a command if it is a sync or local-search one (nothing after sign-out began); false for any other. */
  handle(command: ModelCommand): boolean {
    const run = this.runnable(command);
    if (!run) return false;
    if (!this.ended) run();
    return true;
  }

  private runnable(command: ModelCommand): (() => void) | null {
    if ("LookUpExportSize" in command) return () => void this.lookUp(command.LookUpExportSize.source);
    if ("EstimateStorage" in command) return () => void this.estimateStorage(command.EstimateStorage.sources);
    if ("PersistSearchLocally" in command) return () => this.persist(command.PersistSearchLocally.sources);
    if ("SyncSource" in command) return () => void this.sync(command.SyncSource.source);
    if ("SyncNow" in command) return () => void this.sync(command.SyncNow.source);
    if ("CancelSync" in command) return () => this.cancelSync(command.CancelSync.source);
    if ("DiscardSyncedIndex" in command) return () => this.track(this.discard(command.DiscardSyncedIndex.source));
    if ("RunLocalSearch" in command) return () => void this.search(command.RunLocalSearch);
    return null;
  }

  /** The confirmation's question: how big the Export is, and how much of it this browser already holds. */
  private async lookUp(source: string): Promise<void> {
    const bytes = await this.deps.exportSize?.(source).catch(() => null);
    if (this.ended || this.closed) return;
    if (bytes === null || bytes === undefined) return void this.deps.send({ ExportSizeFailed: { source } });
    // Only a size the Server gave starts the Worker (the stored bytes are read through it). A Worker busy with another
    // Database must not hold the question back: without an answer in time the size is shown alone.
    const stored = await this.within(this.storedBytes(source), this.deps.storedTimeoutMs ?? 3_000);
    if (this.ended || this.closed) return;
    this.deps.send({ ExportSizeReceived: { source, bytes, stored_bytes: stored !== null && stored > 0 ? stored : null } });
  }

  /**
   * The Settings list's figures: the browser's estimate, each Database's Export size and, for those searched locally or
   * syncing (the Worker already runs for them), the bytes stored. A figure that cannot be had is null.
   */
  private async estimateStorage(sources: string[], again = false): Promise<void> {
    const run = ++this.estimateRun;
    const stale = () => this.ended || this.closed || run !== this.estimateRun;
    const number = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : null);
    const wait = this.deps.storedTimeoutMs ?? 3_000;
    // A deletion still running has not freed its bytes: the browser's estimate would be stale. Nothing is read before this
    // ends (or times out), so an ask that was superseded meanwhile reads nothing.
    const settled = await this.within(Promise.allSettled([...this.discards]), wait);
    if (stale()) return;
    const estimate = (async () => {
      try {
        return (await this.deps.estimate?.()) ?? {};
      } catch {
        return {};
      }
    })();
    // One read of the list, bounded so that the quota does not wait on the network, in parallel with the stored bytes.
    const sizes = this.within(this.deps.exportSizes?.() ?? Promise.resolve(new Map<string, number>()), wait);
    const stored = Promise.all(
      sources.map(async (source) => {
        const searched = this.modelSet.includes(source) || this.syncs.has(source);
        return searched ? number(await this.within(this.storedBytes(source), wait)) : null;
      }),
    );
    const [browser, list, bytes] = await Promise.all([estimate, sizes, stored]);
    if (stale()) return;
    const known = list ?? new Map<string, number>();
    this.deps.send({
      StorageEstimated: {
        usage: number(browser.usage),
        quota: number(browser.quota),
        databases: sources.map((source, i) => ({ source, export_size: number(known.get(source)), stored_bytes: bytes[i] ?? null })),
      },
    });
    // The deletion was still running: the usage above may be stale, so once it has ended the figures are read once more.
    if (settled === null && !again) {
      void Promise.allSettled([...this.discards]).then(() => {
        if (!stale()) return this.estimateStorage(sources, true);
      });
    }
  }

  /**
   * What the model says is searched locally, for the next visit: only the difference to what it said before is applied to
   * the browser's entry (which another tab may have changed), and nothing is written once the page is gone or signed out.
   */
  private persist(sources: string[]): void {
    const added = sources.filter((id) => !this.modelSet.includes(id));
    const removed = this.modelSet.filter((id) => !sources.includes(id));
    this.modelSet = sources;
    for (const id of [...added, ...removed]) this.touched.add(id);
    this.keep(added, removed);
  }

  private keep(added: string[], removed: string[]): void {
    if (this.closed || this.ended) return;
    this.deps.enabled?.apply(added, removed);
  }

  /** The work's result, or null when it takes longer than `ms`. */
  private async within<T>(work: Promise<T>, ms: number): Promise<T | null> {
    try {
      return await this.limited(work, ms, "slow");
    } catch {
      return null;
    }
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
          // locate64 deleted a stored copy on the way: it is gone for the next visit too.
          if (outcome.lost) {
            this.storage(source, PROBLEM_OF[outcome.lost]);
            this.keep([], [source]);
          }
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

  private track(work: Promise<void>): void {
    this.discards.add(work);
    void work.finally(() => this.discards.delete(work)).catch(() => {});
  }

  /** "Search locally" was turned off: stop any sync and delete the Database's Chunks. */
  async discard(source: string): Promise<void> {
    this.touched.add(source);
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
    // Whatever the model's set says, this Database is no longer one the browser should expect.
    this.modelSet = this.modelSet.filter((id) => id !== source);
    this.keep([], [source]);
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
        // One that was removed on purpose (here or in another tab) is not this tab's to remove from what is kept: another tab may
        // have turned it on again since. One that vanished is.
        if (e.kind === "index-removed") this.modelSet = this.modelSet.filter((id) => id !== source);
        this.deps.send({ LastSyncedChanged: { source, age_secs: null } });
        empty();
        // Deleted on purpose (a discard or a withdrawal, here or in another tab) is no storage problem; a vanished one is.
        if (e.kind === "no-index") this.storage(source, "Evicted");
        return;
      }
      // The engine cannot search (it crashed, or has no storage): the model searches this Source on the Server until the
      // next sync, and the toggle stays kept. The empty answer belongs to a Query it has already given up on.
      this.deps.send({ LocalSearchUnavailable: { source } });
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
    for (const { id, expected } of databases) if (expected) this.deps.send({ SearchLocallyRestoring: { source: id } });
    await Promise.all(databases.map(({ id, expected }) => this.restoreOne(id, expected, kept)));
    if (kept.length > 0) await this.keepData(() => kept);
  }

  private async restoreOne(id: string, expected: boolean, kept: string[]): Promise<void> {
    this.restoring.add(id);
    const answer = this.deps.client.restore({ key: this.deps.key, base: this.deps.base, database: id });
    let late = false;
    let result: Awaited<typeof answer> | undefined;
    let failure: unknown;
    try {
      result = await this.limited(answer, this.deps.restoreTimeoutMs ?? RESTORE_TIMEOUT_MS, RESTORE_TIMED_OUT);
    } catch (e) {
      if (e instanceof Error && e.message === RESTORE_TIMED_OUT) late = true;
      else failure = e;
    }
    this.restoring.delete(id);
    if (late) {
      // The Worker has not answered (it may wait behind another tab sync): the row stops loading and the id stays kept.
      if (expected && !this.closed && !this.dropped.has(id)) this.deps.send({ SearchLocallyRestoreEnded: { source: id } });
      void answer.then(
        (outcome) => {
          // A person who has turned the toggle on or off since has decided; what the Worker found no longer applies.
          if (this.closed || this.ended || this.dropped.has(id) || this.touched.has(id)) return;
          if (outcome.status === "evicted" || outcome.status === "damaged") {
            // Already deleted: the next visit must not expect it, and says what happened to it.
            this.storage(id, PROBLEM_OF[outcome.status]);
            this.keep([], [id]);
            return;
          }
          if (outcome.status !== "restored") return;
          this.restored(id, outcome.lastSynced);
          void this.keepData(() => [id]);
        },
        () => {},
      );
      return;
    }
    if (this.closed) return;
    // Only a definite answer drops the Database from what is kept: its data is not there, or was deleted on purpose.
    // A Worker that fails, or data of a newer build, may be fine on the next visit.
    let forget = false;
    let restored = false;
    const dropped = this.dropped.has(id);
    if (!dropped) {
      if (failure !== undefined) {
        if (expected) this.storage(id, "Unavailable");
      } else if (result?.status === "restored") {
        restored = true;
        this.restored(id, result.lastSynced);
        kept.push(id);
      } else if (result?.status === "cancelled") {
        // Another tab deleted the data while this one loaded it: not restored, and nothing the browser took away.
        forget = true;
        this.deps.send({ LastSyncedChanged: { source: id, age_secs: null } });
      } else if (expected) {
        forget = result?.status !== "newer-build";
        this.storage(id, (result && PROBLEM_OF[result.status as keyof typeof PROBLEM_OF]) || "Evicted");
      }
    }
    if (!restored) {
      if (expected) this.deps.send({ SearchLocallyRestoreEnded: { source: id } });
      if (forget && !dropped) this.keep([], [id]);
    }
  }

  private restored(id: string, lastSynced: number): void {
    this.deps.send({ SearchLocallyRestored: { source: id, age_secs: this.ageOf(lastSynced) } });
    this.storage(id, null);
  }

  /**
   * At start-up: loads the Synced indexes the browser was expected to keep (what it was told to keep last time), each
   * expected to be there. With none kept it does nothing, so a page that never searched locally never starts the Worker.
   */
  async restoreKept(databases?: string[]): Promise<void> {
    const kept = this.deps.enabled?.load() ?? [];
    if (kept.length === 0 || this.ended || this.closed) return;
    // `databases` is the list the Server gave for this User at start-up. One that is kept but no longer in it (deleted, or
    // the User lost access) has its data deleted and is forgotten. Without the list nothing is judged.
    const unlisted = databases ? kept.filter((id) => !databases.includes(id)) : [];
    let left = kept;
    if (unlisted.length > 0) {
      // Not verified (another principal, no answer): those stay kept and are not restored, since the list says nothing of them.
      left = kept.filter((id) => !unlisted.includes(id));
      if ((await this.sameUser()) && !this.closed && !this.ended) {
        for (const id of unlisted) {
          this.keep([], [id]);
          this.track(this.deps.client.discard({ key: this.deps.key, database: id }).catch(() => this.deps.discardDirect(this.deps.key, id)).then(() => {}, () => {}));
        }
      }
    }
    if (left.length > 0) await this.restore(left.map((id) => ({ id, expected: true })));
  }

  /**
   * The start-up asks `/user`, then `/databases`, so the list sits between two answers about who is signed in; before
   * anything is deleted on its word the Server is asked once more. Any failure, no answer in time, or another principal:
   * delete nothing.
   */
  private async sameUser(): Promise<boolean> {
    try {
      const ask = this.deps.currentUser?.();
      if (!ask) return false;
      return (await this.limited(ask, this.deps.currentUserTimeoutMs ?? WIPE_TIMEOUT_MS, "user-timeout")) === this.deps.key.user;
    } catch {
      return false;
    }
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
    // The record of the toggles goes first and for certain: it must not outlive the User's session whatever happens to the files.
    this.deps.enabled?.clear();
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

  private bounded<T>(work: Promise<T>): Promise<T> {
    return this.limited(work, this.deps.wipeTimeoutMs ?? WIPE_TIMEOUT_MS, "wipe-timeout");
  }

  private async limited<T>(work: Promise<T>, ms: number, reason: string): Promise<T> {
    const setT = this.deps.setTimeout ?? ((fn, ms) => setTimeout(fn, ms));
    const clearT = this.deps.clearTimeout ?? ((h) => clearTimeout(h as number));
    let timer: unknown;
    const limit = new Promise<never>((_, reject) => {
      timer = setT(() => reject(new Error(reason)), ms);
    });
    const stop = () => clearT(timer);
    this.timers.add(stop);
    try {
      return await Promise.race([work, limit]);
    } finally {
      this.timers.delete(stop);
      stop();
    }
  }

  close(): void {
    this.closed = true;
    this.stopListening?.();
    this.stopBusy?.();
    for (const stop of [...this.timers]) stop();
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
